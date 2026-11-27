use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use url::Url;

use crate::ecr::{EcrTrace, validate_trace};

const NOTES_SCHEMA: &str = "mobile-agent-testers.notes/0";
const FAVICON_SVG: &str = include_str!("../assets/favicon.svg");

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub run_dir: PathBuf,
    pub dashboard_dir: PathBuf,
}

impl ServerConfig {
    pub fn bind_addr(&self) -> Result<SocketAddr> {
        format!("{}:{}", self.host, self.port)
            .parse()
            .with_context(|| format!("invalid bind address {}:{}", self.host, self.port))
    }
}

struct DashboardState {
    run_dir: PathBuf,
    dashboard_dir: PathBuf,
    persona_dirs: BTreeMap<String, PathBuf>,
    screen_re: Regex,
}

impl DashboardState {
    fn new(run_dir: PathBuf, dashboard_dir: PathBuf) -> Result<Self> {
        let mut persona_dirs = BTreeMap::new();
        discover_persona_dirs(&run_dir, &mut persona_dirs);
        Ok(Self {
            run_dir,
            dashboard_dir,
            persona_dirs,
            screen_re: Regex::new(r"^(\d{1,4})\.(png|svg)$").expect("valid regex"),
        })
    }

    fn build_run_json(&self) -> Value {
        let mut personas = Vec::new();
        for (key, dir) in &self.persona_dirs {
            let trace = fs::read_to_string(dir.join("trace.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok());
            let findings = fs::read_to_string(dir.join("findings.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok());
            let notes = fs::read_to_string(dir.join("trace.notes.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok());

            let mut screens = serde_json::Map::new();
            if let Ok(entries) = fs::read_dir(dir) {
                let mut names: Vec<String> = entries
                    .filter_map(|e| e.ok())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| self.screen_re.is_match(n))
                    .collect();
                names.sort();
                for name in names {
                    let stem = name.split('.').next().unwrap_or(&name).to_string();
                    screens.insert(
                        stem,
                        json!({
                            "file": name,
                            "url": format!("/api/screen?persona={key}&name={name}")
                        }),
                    );
                }
            }

            // SECURITY: never read or expose trace.params.json!
            personas.push(json!({
                "key": key,
                "trace": trace,
                "findings": findings,
                "notes": notes,
                "screens": screens,
            }));
        }

        json!({
            "run": self.run_dir.file_name().and_then(|s| s.to_str()).unwrap_or("run"),
            "ecr": true,
            "personas": personas,
        })
    }
}

fn discover_persona_dirs(root: &Path, out: &mut BTreeMap<String, PathBuf>) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if dir.join("trace.json").is_file() || dir.join("findings.json").is_file() {
            let key = dir
                .strip_prefix(root)
                .ok()
                .and_then(|p| p.to_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.replace('\\', "/"))
                .unwrap_or_else(|| {
                    dir.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("persona")
                        .to_string()
                });
            out.insert(key, dir);
            continue;
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() && p.file_name().and_then(|n| n.to_str()) != Some("enc") {
                    stack.push(p);
                }
            }
        }
    }
}

fn json_response(status: u16, body: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    Response::from_data(bytes)
        .with_status_code(StatusCode(status))
        .with_header(Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
        .with_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap())
}

fn bytes_response(
    status: u16,
    bytes: Vec<u8>,
    content_type: &str,
) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(bytes)
        .with_status_code(StatusCode(status))
        .with_header(Header::from_bytes("Content-Type", content_type).unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
        .with_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap())
}

fn parse_query(url_path: &str) -> (String, BTreeMap<String, String>) {
    let full = format!("http://127.0.0.1{url_path}");
    match Url::parse(&full) {
        Ok(u) => {
            let path = u.path().to_string();
            let params = u
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            (path, params)
        }
        Err(_) => (url_path.to_string(), BTreeMap::new()),
    }
}

fn has_header(req: &Request, name: &str, expected_substr: &str) -> bool {
    req.headers().iter().any(|h| {
        h.field.as_str().as_str().eq_ignore_ascii_case(name)
            && h.value.as_str().contains(expected_substr)
    })
}

fn handle_request(mut req: Request, state: &Arc<Mutex<DashboardState>>) {
    let (path, query) = parse_query(req.url());
    match req.method() {
        Method::Get => {
            if path == "/favicon.svg" || path == "/favicon.ico" {
                let _ = req.respond(bytes_response(
                    200,
                    FAVICON_SVG.as_bytes().to_vec(),
                    "image/svg+xml; charset=utf-8",
                ));
                return;
            }
            let static_file = match path.as_str() {
                "/" => Some(("index.html", "text/html; charset=utf-8")),
                "/app.js" => Some(("app.js", "text/javascript; charset=utf-8")),
                "/style.css" => Some(("style.css", "text/css; charset=utf-8")),
                _ => None,
            };
            if let Some((fname, ctype)) = static_file {
                let guard = state.lock().unwrap();
                let target = guard.dashboard_dir.join(fname);
                drop(guard);
                match fs::read(&target) {
                    Ok(bytes) => {
                        let _ = req.respond(bytes_response(200, bytes, ctype));
                    }
                    Err(_) => {
                        let _ =
                            req.respond(json_response(404, &json!({"error": "asset not found"})));
                    }
                }
                return;
            }
            if path == "/api/run" {
                let guard = state.lock().unwrap();
                let body = guard.build_run_json();
                drop(guard);
                let _ = req.respond(json_response(200, &body));
                return;
            }
            if path == "/api/screen" {
                let persona = query.get("persona").map(String::as_str).unwrap_or("");
                let name = query.get("name").map(String::as_str).unwrap_or("");
                let guard = state.lock().unwrap();
                let valid = guard.screen_re.is_match(name);
                let folder = guard.persona_dirs.get(persona).cloned();
                drop(guard);
                if let Some(dir) = folder
                    && valid
                {
                    let img_path = dir.join(name);
                    if let Ok(bytes) = fs::read(&img_path) {
                        let ctype = if name.ends_with(".svg") {
                            "image/svg+xml; charset=utf-8"
                        } else {
                            "image/png"
                        };
                        let _ = req.respond(bytes_response(200, bytes, ctype));
                        return;
                    }
                }
                let _ = req.respond(json_response(404, &json!({"error": "no such screen"})));
                return;
            }
            let _ = req.respond(json_response(404, &json!({"error": "not found"})));
        }
        Method::Post => {
            if !has_header(&req, "X-Dashboard", "1")
                || !has_header(&req, "Content-Type", "application/json")
            {
                let _ = req.respond(json_response(403, &json!({"error": "refused"})));
                return;
            }
            let persona = query.get("persona").map(String::as_str).unwrap_or("");
            let mut buf = String::new();
            if req.as_reader().read_to_string(&mut buf).is_err() {
                let _ = req.respond(json_response(400, &json!({"error": "invalid body"})));
                return;
            }
            let Ok(mut body) = serde_json::from_str::<Value>(&buf) else {
                let _ = req.respond(json_response(400, &json!({"error": "not JSON"})));
                return;
            };
            let guard = state.lock().unwrap();
            let Some(folder) = guard.persona_dirs.get(persona).cloned() else {
                drop(guard);
                let _ = req.respond(json_response(404, &json!({"error": "no such persona"})));
                return;
            };

            if path == "/api/notes" {
                let valid_notes = body.is_object()
                    && body.get("screens").is_none_or(Value::is_object)
                    && body.get("steps").is_none_or(Value::is_object);
                if !valid_notes {
                    drop(guard);
                    let _ = req.respond(json_response(
                        400,
                        &json!({"error": "notes need a screens object"}),
                    ));
                    return;
                }
                if let Some(obj) = body.as_object_mut() {
                    obj.insert("schema".into(), json!(NOTES_SCHEMA));
                }
                let ok = fs::write(
                    folder.join("trace.notes.json"),
                    serde_json::to_string_pretty(&body).unwrap_or_default(),
                )
                .is_ok();
                drop(guard);
                if ok {
                    let _ = req.respond(json_response(200, &json!({"ok": true})));
                } else {
                    let _ = req.respond(json_response(500, &json!({"error": "write failed"})));
                }
                return;
            }

            if path == "/api/trace" {
                let Ok(trace) = serde_json::from_value::<EcrTrace>(body.clone()) else {
                    drop(guard);
                    let _ = req.respond(json_response(
                        422,
                        &json!({"ok": false, "problems": ["invalid trace schema"]}),
                    ));
                    return;
                };
                if let Err(e) = validate_trace(&trace) {
                    drop(guard);
                    let _ = req.respond(json_response(
                        422,
                        &json!({"ok": false, "problems": [e.to_string()]}),
                    ));
                    return;
                }
                let explored = folder.join("trace.explored.json");
                let before_path = if explored.exists() {
                    explored.clone()
                } else {
                    folder.join("trace.json")
                };
                if let Ok(before_raw) = fs::read_to_string(&before_path)
                    && let Ok(before_trace) = serde_json::from_str::<EcrTrace>(&before_raw)
                {
                    let same_steps = before_trace.steps.len() == trace.steps.len()
                        && before_trace
                            .steps
                            .iter()
                            .zip(&trace.steps)
                            .all(|(a, b)| a.id == b.id && a.action == b.action);
                    if !same_steps {
                        drop(guard);
                        let _ = req.respond(json_response(
                            422,
                            &json!({"ok": false, "problems": ["only checks can change: the steps must stay as explored"]}),
                        ));
                        return;
                    }
                }
                if !explored.exists() && folder.join("trace.json").exists() {
                    let _ = fs::copy(folder.join("trace.json"), &explored);
                }
                let _ = fs::write(
                    folder.join("trace.json"),
                    serde_json::to_string_pretty(&trace).unwrap_or_default(),
                );
                drop(guard);
                let _ = req.respond(json_response(
                    200,
                    &json!({"ok": true, "checkedByEcr": true}),
                ));
                return;
            }

            drop(guard);
            let _ = req.respond(json_response(404, &json!({"error": "not found"})));
        }
        _ => {
            let _ = req.respond(json_response(405, &json!({"error": "method not allowed"})));
        }
    }
}

/// Starts the dashboard HTTP server and returns the bound address and server handle.
pub fn start_server(cfg: &ServerConfig) -> Result<(SocketAddr, Arc<Server>)> {
    if !cfg.run_dir.is_dir() {
        bail!("run directory does not exist: {}", cfg.run_dir.display());
    }
    let addr = cfg.bind_addr()?;
    let server = Server::http(addr)
        .map_err(|e| anyhow::anyhow!("failed to bind dashboard server on {addr}: {e}"))?;
    let actual_addr = server.server_addr().to_ip().unwrap_or(addr);
    Ok((actual_addr, Arc::new(server)))
}

/// Runs the request loop until the server is unblocked/shutdown.
pub fn serve_loop(server: Arc<Server>, cfg: ServerConfig) -> Result<()> {
    let state = Arc::new(Mutex::new(DashboardState::new(
        cfg.run_dir,
        cfg.dashboard_dir,
    )?));
    for req in server.incoming_requests() {
        handle_request(req, &state);
    }
    Ok(())
}
