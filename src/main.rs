use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::Utc;
use clap::{Parser, Subcommand};
use serde_json::{Value, json};

use mat_rs::crypto::{OaepDigest, decrypt_and_extract_artifact};
use mat_rs::ecr::{EcrTrace, build_trace, compile_to_maestro, validate_trace};
use mat_rs::personas::{Platform, build_matrix, load_personas};
use mat_rs::server::{ServerConfig, serve_loop, start_server};
use mat_rs::summarize::{render_markdown, summarize_run};

#[derive(Parser)]
#[command(
    name = "mat-rs",
    version,
    about = "Fast single-binary Rust companion CLI for mobile-agent-testers"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Validate and list personas from personas.json
    Personas {
        /// Path to personas.json
        #[arg(short, long, default_value = "personas.json")]
        file: PathBuf,
        /// Optional platform filter (android | ios | web)
        #[arg(short, long)]
        platform: Option<String>,
        /// Output as JSON instead of table
        #[arg(long)]
        json: bool,
    },
    /// Build a GitHub Actions / local persona matrix JSON (replaces scripts/matrix.py)
    Matrix {
        /// Path to personas.json
        #[arg(short, long, default_value = "personas.json")]
        file: PathBuf,
        /// Target platform (android | ios | web)
        #[arg(short, long, default_value = "android")]
        platform: String,
        /// Comma-separated persona IDs, "all", or "none"
        #[arg(short = 'r', long, default_value = "all")]
        personas: String,
        /// Emit GitHub Actions output format (<platform>=<json>)
        #[arg(long)]
        github_output: bool,
    },
    /// Decrypt and safely extract an encrypted artifact pair (.key.bin + .tgz.enc)
    Decrypt {
        /// Path to RSA-OAEP wrapped AES key (<name>.key.bin)
        #[arg(long)]
        key_bin: PathBuf,
        /// Path to OpenSSL AES-256-CBC encrypted archive (<name>.tgz.enc)
        #[arg(long)]
        tgz_enc: PathBuf,
        /// Path to RSA private key PEM
        #[arg(long)]
        private_key: PathBuf,
        /// Output directory for safe extraction
        #[arg(short, long)]
        out: PathBuf,
        /// OAEP digest (auto | sha1 | sha256; default: auto, tries SHA-1 first matching OpenSSL)
        #[arg(long, default_value = "auto")]
        oaep_md: String,
    },
    /// Aggregate findings from a collected run into Markdown or JSON (replaces scripts/summarize.py)
    Summarize {
        /// Collected run directory (e.g., runs/<run_id>)
        run_dir: PathBuf,
        /// Optional path to personas.json for device metadata
        #[arg(short, long)]
        personas: Option<PathBuf>,
        /// Output format: markdown or json
        #[arg(short, long, default_value = "markdown")]
        format: String,
        /// Omit trailing mobile-agent-testers credit line
        #[arg(long)]
        no_credit: bool,
    },
    /// Build ECR trace.json + trace.params.json from actions.tsv + uiautomator XML trees
    Trace {
        /// Results directory of one persona
        results_dir: PathBuf,
        /// Persona ID
        #[arg(long)]
        persona: String,
        /// Android application package ID
        #[arg(long)]
        app_id: String,
        /// Path to personas.json
        #[arg(long, default_value = "personas.json")]
        personas: PathBuf,
        /// Optional custom path to actions.tsv
        #[arg(long)]
        log: Option<PathBuf>,
        /// Optional ISO-8601 timestamp override
        #[arg(long)]
        now: Option<String>,
        /// Optional model name for provenance
        #[arg(long)]
        model: Option<String>,
    },
    /// Validate and compile an ECR trace.json directly to a Maestro .flow.yaml (no Node/pnpm)
    Compile {
        /// Input ECR trace.json file
        trace: PathBuf,
        /// Output Maestro .flow.yaml path (prints to stdout if omitted)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Only validate the trace without emitting YAML
        #[arg(long)]
        validate_only: bool,
    },
    /// Serve the local dashboard UI and run API (bound strictly to 127.0.0.1 by default)
    Serve {
        /// Collected run directory (e.g., runs/<run_id>)
        run_dir: PathBuf,
        /// Path to dashboard/ static directory (index.html, app.js, style.css)
        #[arg(long, default_value = "dashboard")]
        dashboard_dir: PathBuf,
        /// Bind host (default: 127.0.0.1)
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// Bind port (default: 8765)
        #[arg(short, long, default_value_t = 8765)]
        port: u16,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Personas {
            file,
            platform,
            json: as_json,
        } => {
            let mut personas = load_personas(&file)?;
            if let Some(pf) = platform {
                let target = Platform::parse(&pf)?;
                personas.retain(|p| p.platform == target);
            }
            if as_json {
                println!("{}", serde_json::to_string_pretty(&personas)?);
            } else {
                println!("{:<12} {:<8} {:<8} DEVICE", "ID", "PLATFORM", "LOCALE");
                for p in &personas {
                    let dev = p
                        .device
                        .name
                        .as_deref()
                        .or(p.device.simulator.as_deref())
                        .or(p.device.emulate.as_deref())
                        .unwrap_or("-");
                    println!(
                        "{:<12} {:<8} {:<8} {}",
                        p.id,
                        p.platform.as_str(),
                        p.locale.as_deref().unwrap_or("-"),
                        dev
                    );
                }
            }
        }
        Commands::Matrix {
            file,
            platform,
            personas,
            github_output,
        } => {
            let all = load_personas(&file)?;
            let pf = Platform::parse(&platform)?;
            let rows = build_matrix(&all, &pf, &personas)?;
            let serialized = serde_json::to_string(&rows)?;
            if github_output {
                println!("{}={serialized}", pf.as_str());
            } else {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            }
        }
        Commands::Decrypt {
            key_bin,
            tgz_enc,
            private_key,
            out,
            oaep_md,
        } => {
            let digest = OaepDigest::parse(&oaep_md)?;
            let files =
                decrypt_and_extract_artifact(&key_bin, &tgz_enc, &private_key, &out, digest)?;
            println!("Extracted {} files into {}", files.len(), out.display());
        }
        Commands::Summarize {
            run_dir,
            personas,
            format,
            no_credit,
        } => {
            let report = summarize_run(&run_dir)?;
            let persona_list = match personas {
                Some(p) => load_personas(&p).unwrap_or_default(),
                None => Vec::new(),
            };
            if format.eq_ignore_ascii_case("json") {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", render_markdown(&report, &persona_list, !no_credit));
            }
        }
        Commands::Trace {
            results_dir,
            persona,
            app_id,
            personas,
            log,
            now,
            model,
        } => {
            let log_path = log.unwrap_or_else(|| results_dir.join("actions.tsv"));
            let raw = fs::read_to_string(&log_path)
                .with_context(|| format!("failed to read {}", log_path.display()))?;
            let lines: Vec<String> = raw.lines().map(str::to_string).collect();

            let persona_val = fs::read_to_string(&personas)
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
                .and_then(|arr| {
                    arr.into_iter()
                        .find(|p| p.get("id").and_then(Value::as_str) == Some(persona.as_str()))
                })
                .unwrap_or_else(|| json!({ "id": persona }));

            let ts = now.unwrap_or_else(|| Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string());
            let built = build_trace(&lines, &persona_val, &app_id, &ts, model.as_deref());
            fs::create_dir_all(&results_dir)?;
            fs::write(
                results_dir.join("trace.json"),
                format!("{}\n", serde_json::to_string_pretty(&built.trace)?),
            )?;
            fs::write(
                results_dir.join("trace.params.json"),
                format!("{}\n", serde_json::to_string_pretty(&built.params_values)?),
            )?;
            println!(
                "trace: {} steps, {} params, {} skipped",
                built.trace.steps.len(),
                built.params_values.len(),
                built.skipped.len()
            );
        }
        Commands::Compile {
            trace,
            out,
            validate_only,
        } => {
            let raw = fs::read_to_string(&trace)
                .with_context(|| format!("failed to read {}", trace.display()))?;
            let parsed: EcrTrace = serde_json::from_str(&raw)
                .with_context(|| format!("failed to parse ECR trace {}", trace.display()))?;
            validate_trace(&parsed)?;
            if validate_only {
                println!("valid: {} ({} steps)", parsed.id, parsed.steps.len());
            } else {
                let yaml = compile_to_maestro(&parsed)?;
                if let Some(out_path) = out {
                    fs::write(&out_path, &yaml)?;
                    println!("wrote {}", out_path.display());
                } else {
                    print!("{yaml}");
                }
            }
        }
        Commands::Serve {
            run_dir,
            dashboard_dir,
            host,
            port,
        } => {
            let cfg = ServerConfig {
                host,
                port,
                run_dir,
                dashboard_dir,
            };
            let (addr, server) = start_server(&cfg)?;
            println!("mat-rs dashboard listening on http://{addr}/ (Ctrl+C to stop)");
            serve_loop(server, cfg)?;
        }
    }
    Ok(())
}
