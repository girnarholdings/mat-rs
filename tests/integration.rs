use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::thread;

use flate2::Compression;
use flate2::write::GzEncoder;
use rsa::pkcs8::EncodePrivateKey;
use rsa::{PrivateKey, PublicKey};
use serde_json::json;
use tar::{Builder, EntryType, Header};
use tempfile::tempdir;

use mat_rs::crypto::{
    OaepDigest, decrypt_and_extract_artifact, openssl_aes256_cbc_decrypt,
    openssl_aes256_cbc_encrypt, rsa_oaep_decrypt, rsa_oaep_encrypt, safe_extract_tar_gz,
};
use mat_rs::ecr::{EcrTrace, build_trace, compile_to_maestro, validate_trace};
use mat_rs::personas::{Platform, build_matrix, load_personas};
use mat_rs::server::{ServerConfig, serve_loop, start_server};
use mat_rs::summarize::{render_markdown, summarize_run};

const UPSTREAM_PERSONAS: &str = "/home/kt/projects/mobile-agent-testers/personas.json";
const UPSTREAM_TRACE: &str =
    "/home/kt/projects/mobile-agent-testers/traces/demo-app/malik/tiny-todo-first-task.trace.json";

#[test]
fn parses_real_upstream_personas_and_builds_matrices() {
    let path = Path::new(UPSTREAM_PERSONAS);
    if !path.exists() {
        eprintln!("skipping: local upstream fixture {UPSTREAM_PERSONAS} not present");
        return;
    }
    let personas = load_personas(path).expect("should parse upstream personas.json");
    assert_eq!(personas.len(), 24);

    let android_all = build_matrix(&personas, &Platform::Android, "all").unwrap();
    assert_eq!(android_all.len(), 10);
    let ios_all = build_matrix(&personas, &Platform::Ios, "all").unwrap();
    assert_eq!(ios_all.len(), 10);
    let web_all = build_matrix(&personas, &Platform::Web, "all").unwrap();
    assert_eq!(web_all.len(), 4);

    let none = build_matrix(&personas, &Platform::Android, "none").unwrap();
    assert!(none.is_empty());

    let subset = build_matrix(&personas, &Platform::Android, "anna,malik").unwrap();
    assert_eq!(subset.len(), 2);
    assert_eq!(subset[0]["persona"], "anna");
    assert_eq!(subset[0]["font_scale"], "1.3");
    assert_eq!(subset[1]["persona"], "malik");
    assert_eq!(subset[1]["theme"], "dark");

    // Wrong platform rejected
    assert!(build_matrix(&personas, &Platform::Android, "clara").is_err());
    // Unknown persona rejected
    assert!(build_matrix(&personas, &Platform::Ios, "nonexistent").is_err());
}

#[test]
fn crypto_roundtrip_rsa_oaep_and_openssl_aes256_cbc() {
    let mut rng = rand::rng();
    let priv_key = PrivateKey::new(&mut rng, 2048).expect("keygen");
    let pub_key = PublicKey::from(&priv_key);

    let passphrase = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    // SHA-1 (OpenSSL default)
    let wrapped_sha1 = rsa_oaep_encrypt(&pub_key, passphrase, OaepDigest::Sha1).unwrap();
    let unwrapped_sha1 = rsa_oaep_decrypt(&priv_key, &wrapped_sha1, OaepDigest::Auto).unwrap();
    assert_eq!(unwrapped_sha1, passphrase);

    // SHA-256 fallback in Auto mode
    let wrapped_sha256 = rsa_oaep_encrypt(&pub_key, passphrase, OaepDigest::Sha256).unwrap();
    let unwrapped_sha256 = rsa_oaep_decrypt(&priv_key, &wrapped_sha256, OaepDigest::Auto).unwrap();
    assert_eq!(unwrapped_sha256, passphrase);

    // Build a legitimate tar.gz archive in memory
    let mut tar_gz_buf = Vec::new();
    {
        let enc = GzEncoder::new(&mut tar_gz_buf, Compression::default());
        let mut tar = Builder::new(enc);
        let payload = b"{\"score\": 8, \"issues\": []}";
        let mut header = Header::new_gnu();
        header.set_size(payload.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, "results/anna/findings.json", &payload[..])
            .unwrap();
        tar.finish().unwrap();
    }

    let enc_tgz = openssl_aes256_cbc_encrypt(&tar_gz_buf, passphrase).unwrap();
    assert_eq!(&enc_tgz[..8], b"Salted__");
    let dec_tgz = openssl_aes256_cbc_decrypt(&enc_tgz, passphrase).unwrap();
    assert_eq!(dec_tgz, tar_gz_buf);

    // Full end-to-end file-based decrypt_and_extract_artifact
    let tmp = tempdir().unwrap();
    let priv_pem_path = tmp.path().join("priv.pem");
    let key_bin_path = tmp.path().join("anna.key.bin");
    let tgz_enc_path = tmp.path().join("anna.tgz.enc");
    let out_dir = tmp.path().join("extracted");

    let pem = priv_key.to_pkcs8_pem(rsa::pkcs8::LineEnding::LF).unwrap();
    fs::write(&priv_pem_path, pem.as_bytes()).unwrap();
    fs::write(&key_bin_path, &wrapped_sha1).unwrap();
    fs::write(&tgz_enc_path, &enc_tgz).unwrap();

    let extracted = decrypt_and_extract_artifact(
        &key_bin_path,
        &tgz_enc_path,
        &priv_pem_path,
        &out_dir,
        OaepDigest::Auto,
    )
    .unwrap();
    assert_eq!(extracted.len(), 1);
    let content = fs::read_to_string(out_dir.join("results/anna/findings.json")).unwrap();
    assert!(content.contains("\"score\": 8"));
}

#[test]
fn safe_extract_rejects_path_traversal_and_symlinks() {
    // 1. Path traversal `../escape.txt`
    let mut traversal_tgz = Vec::new();
    {
        let enc = GzEncoder::new(&mut traversal_tgz, Compression::default());
        let mut tar = Builder::new(enc);
        let data = b"pwned";
        let mut header = Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        // Write raw path bytes to bypass tar Builder's own safety check and simulate malicious archive
        let path_bytes = b"results/../../escape.txt";
        header.as_gnu_mut().unwrap().name[..path_bytes.len()].copy_from_slice(path_bytes);
        header.set_cksum();
        tar.append(&header, &data[..]).unwrap();
        tar.finish().unwrap();
    }
    let tmp = tempdir().unwrap();
    let err = safe_extract_tar_gz(&traversal_tgz[..], tmp.path()).unwrap_err();
    assert!(
        err.to_string().contains("escaping"),
        "unexpected error: {err}"
    );

    // 2. Symlink entry
    let mut symlink_tgz = Vec::new();
    {
        let enc = GzEncoder::new(&mut symlink_tgz, Compression::default());
        let mut tar = Builder::new(enc);
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_link_name("/etc/passwd").unwrap();
        header.set_cksum();
        tar.append_data(&mut header, "results/evil_link", &[][..])
            .unwrap();
        tar.finish().unwrap();
    }
    let err2 = safe_extract_tar_gz(&symlink_tgz[..], tmp.path()).unwrap_err();
    assert!(
        err2.to_string().contains("symlink"),
        "unexpected error: {err2}"
    );
}

#[test]
fn ecr_actions_xml_to_trace_and_maestro_yaml() {
    let tmp = tempdir().unwrap();
    let xml_path = tmp.path().join("01.xml");
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.example.tinytodo" bounds="[0,0][1080,2400]">
    <node index="0" text="Name" resource-id="com.example.tinytodo:id/name_input" class="android.widget.EditText" package="com.example.tinytodo" clickable="true" bounds="[100,400][980,520]" />
    <node index="1" text="Continue" resource-id="com.example.tinytodo:id/continue_btn" class="android.widget.Button" package="com.example.tinytodo" clickable="true" bounds="[100,700][980,820]" />
  </node>
</hierarchy>"#;
    fs::write(&xml_path, xml).unwrap();

    let log_lines = vec![
        format!("0\tscreen\t{}\t1080\t2400", xml_path.display()),
        "1\tadb\tshell\tinput\ttap\t500\t460".to_string(),
        "2\ttype\tAnna".to_string(),
        "3\tkeyboard\tshown".to_string(),
        "4\tadb\tshell\tinput\tkeyevent\tKEYCODE_BACK".to_string(),
        "5\tadb\tshell\tinput\ttap\t500\t760".to_string(),
        "6\tadb\tshell\tinput\tswipe\t500\t1600\t500\t600\t400".to_string(),
    ];
    let persona = json!({
        "id": "anna",
        "locale": "en-GB",
        "profile": "Retired teacher",
        "goal": "Sign up",
        "device": { "name": "Nexus 5", "font_scale": 1.3, "theme": "light" }
    });

    let built = build_trace(
        &log_lines,
        &persona,
        "com.example.tinytodo",
        "2026-11-27T12:00:00Z",
        Some("claude-sonnet-4-6"),
    );
    assert!(built.skipped.is_empty());
    assert_eq!(
        built.params_values.get("TEXT_1").map(String::as_str),
        Some("Anna")
    );
    // launchApp + tapOn(Name) + eraseText + inputText + hideKeyboard + tapOn(Continue) + swipe
    assert_eq!(built.trace.steps.len(), 7);
    assert_eq!(built.trace.steps[1].action["kind"], "tapOn");
    assert_eq!(built.trace.steps[1].action["target"]["text"], "Name");
    assert_eq!(built.trace.steps[1].action["at"], "97%,90%");
    assert_eq!(built.trace.steps[4].action["kind"], "hideKeyboard");
    assert_eq!(built.trace.steps[6].action["kind"], "swipe");
    assert_eq!(built.trace.steps[6].action["direction"], "UP");

    validate_trace(&built.trace).unwrap();
    let yaml = compile_to_maestro(&built.trace).unwrap();
    assert!(yaml.starts_with("appId: com.example.tinytodo\n---\n"));
    assert!(yaml.contains("launchApp:"));
    assert!(yaml.contains("clearState: true"));
    assert!(yaml.contains("text: Name"));
    assert!(yaml.contains("inputText: ${TEXT_1}"));
    assert!(yaml.contains("hideKeyboard"));
    assert!(yaml.contains("text: Continue"));
    assert!(yaml.contains("swipe:"));
}

#[test]
fn compiles_real_upstream_ecr_trace_to_maestro() {
    if !Path::new(UPSTREAM_TRACE).exists() {
        eprintln!("skipping: local upstream fixture {UPSTREAM_TRACE} not present");
        return;
    }
    let raw = fs::read_to_string(UPSTREAM_TRACE).expect("read upstream trace");
    let trace: EcrTrace = serde_json::from_str(&raw).expect("parse upstream trace");
    validate_trace(&trace).expect("upstream trace should be valid");

    let yaml = compile_to_maestro(&trace).expect("compile to Maestro YAML");
    assert!(yaml.starts_with("appId: com.example.tinytodo\n---\n"));
    assert!(yaml.contains("assertVisible:"));
    assert!(yaml.contains("text: Create your account"));
    assert!(yaml.contains("assertNotVisible:"));
    assert!(yaml.contains("text: Something went wrong"));
    assert!(yaml.contains("inputText: ${NAME}"));
    assert!(yaml.contains("inputText: ${EMAIL}"));
    assert!(yaml.contains("inputText: ${PASSWORD}"));
    assert!(yaml.contains("inputText: Buy milk"));
    assert!(yaml.contains("hideKeyboard"));
}

#[test]
fn summarizer_aggregates_and_renders_markdown() {
    let tmp = tempdir().unwrap();
    let anna_dir = tmp.path().join("results-anna/results/anna");
    let malik_dir = tmp.path().join("results-malik/results/malik");
    fs::create_dir_all(&anna_dir).unwrap();
    fs::create_dir_all(&malik_dir).unwrap();

    fs::write(
        anna_dir.join("findings.json"),
        serde_json::to_string_pretty(&json!({
            "score": 6,
            "issues": [
                {"title": "Submit button clipped", "severity": "blocker", "screen": "Sign-up"},
                {"title": "Missing label", "severity": "minor", "screen": "Home"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        malik_dir.join("findings.json"),
        serde_json::to_string_pretty(&json!({
            "score": 8,
            "issues": [
                {"title": "submit button clipped", "severity": "major", "screen": "Sign-up"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    let report = summarize_run(tmp.path()).unwrap();
    assert_eq!(report.findings_count, 3);
    assert_eq!(report.personas_count, 2);
    assert!((report.average_score.unwrap() - 7.0).abs() < 1e-6);
    assert_eq!(report.grouped_issues.len(), 2);
    // Blocker wins over major when grouped
    assert_eq!(report.grouped_issues[0].severity, "blocker");
    assert_eq!(report.grouped_issues[0].personas, vec!["anna", "malik"]);

    let md = render_markdown(&report, &[], false);
    assert!(md.contains("3 reports from 2 personas, average score 7.0/10."));
    assert!(md.contains("| blocker | Submit button clipped | 2 (anna, malik) | Sign-up |"));
}

#[test]
fn dashboard_server_binds_loopback_and_protects_secrets() {
    let tmp = tempdir().unwrap();
    let run_dir = tmp.path().join("run");
    let dash_dir = tmp.path().join("dashboard");
    let anna_dir = run_dir.join("anna");
    fs::create_dir_all(&anna_dir).unwrap();
    fs::create_dir_all(&dash_dir).unwrap();

    fs::write(dash_dir.join("index.html"), "<html>ok</html>").unwrap();
    fs::write(anna_dir.join("findings.json"), r#"{"score":9,"issues":[]}"#).unwrap();
    fs::write(
        anna_dir.join("trace.params.json"),
        r#"{"PASSWORD":"SUPER_SECRET_DO_NOT_LEAK"}"#,
    )
    .unwrap();
    fs::write(anna_dir.join("01.png"), b"\x89PNG\r\n\x1a\nfake").unwrap();

    let cfg = ServerConfig {
        host: "127.0.0.1".into(),
        port: 0,
        run_dir,
        dashboard_dir: dash_dir,
    };
    let (addr, server) = start_server(&cfg).unwrap();
    assert!(addr.ip().is_loopback());

    let server_clone = server.clone();
    let handle = thread::spawn(move || {
        let _ = serve_loop(server_clone, cfg);
    });

    let http_get = |req_str: &str| -> String {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.write_all(req_str.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    };

    // GET /
    let root = http_get("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    assert!(root.contains("200 OK"));
    assert!(root.contains("<html>ok</html>"));

    // GET /favicon.svg and /favicon.ico
    let favicon_svg =
        http_get("GET /favicon.svg HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    assert!(favicon_svg.contains("200 OK"));
    assert!(favicon_svg.contains("image/svg+xml"));
    assert!(favicon_svg.contains("<svg"));

    let favicon_ico =
        http_get("GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    assert!(favicon_ico.contains("200 OK"));
    assert!(favicon_ico.contains("image/svg+xml"));

    // GET /api/run must NOT leak trace.params.json
    let api_run = http_get("GET /api/run HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    assert!(api_run.contains("200 OK"));
    assert!(api_run.contains("\"anna\""));
    assert!(!api_run.contains("SUPER_SECRET_DO_NOT_LEAK"));

    // POST /api/notes without X-Dashboard header must be 403
    let body = r#"{"screens":{},"steps":{}}"#;
    let csrf_fail = http_get(&format!(
        "POST /api/notes?persona=anna HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    ));
    assert!(csrf_fail.contains("403"));

    // POST /api/notes with X-Dashboard: 1 succeeds
    let csrf_ok = http_get(&format!(
        "POST /api/notes?persona=anna HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Dashboard: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    ));
    assert!(csrf_ok.contains("200 OK"));
    assert!(anna_dir.join("trace.notes.json").exists());

    server.unblock();
    let _ = handle.join();
}
