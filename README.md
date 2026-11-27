# mat-rs

Lightweight Rust companion CLI for [`pierridotite/mobile-agent-testers`](https://github.com/pierridotite/mobile-agent-testers).

Replaces the fragmented local Python + Bash + OpenSSL + Node 22/pnpm toolchain with a single static Rust binary covering:

1. **Persona & Matrix engine (`personas`, `matrix`)** — parses & validates `personas.json` and emits GitHub Actions / local matrix JSON (drop-in replacement for `scripts/matrix.py`).
2. **Pure-Rust Artifact Decryptor & Safe Extractor (`decrypt`)** — RSA-OAEP (SHA-1 OpenSSL default + SHA-256 fallback) + OpenSSL `Salted__` PBKDF2-HMAC-SHA256 AES-256-CBC decryption + safe `.tar.gz` extraction rejecting `..` path traversal, absolute paths, symlinks, and hardlinks.
3. **Results Summarizer (`summarize`)** — aggregates `findings.json` across personas into Markdown or JSON reports (drop-in replacement for `scripts/summarize.py`).
4. **Native ECR Trace Builder & Maestro Compiler (`trace`, `compile`)** — parses `actions.tsv` + Android `uiautomator` XML trees into `trace.json` + `trace.params.json` (`ecr.trace/0`) and compiles directly to deterministic Maestro `.flow.yaml` without Node 22 or `pnpm`.
5. **Local Dashboard Server (`serve`)** — lightweight `tiny_http` server bound strictly to `127.0.0.1` by default, serving `dashboard/` static assets and `/api/run`, `/api/screen`, `/api/notes`, `/api/trace` (never exposing `trace.params.json`).

## Usage

```bash
# List and validate personas
mat personas -f /path/to/mobile-agent-testers/personas.json

# Build GitHub Actions matrix JSON
mat matrix -f personas.json -p android -r anna,malik --github-output

# Decrypt and safely extract an encrypted persona artifact
mat decrypt --key-bin anna.key.bin --tgz-enc anna.tgz.enc --private-key ~/.mobile-agent-testers/key.pem -o runs/123/anna

# Summarize a collected run (Markdown or JSON)
mat summarize runs/123 --personas personas.json --format markdown

# Build ECR trace.json + trace.params.json from actions.tsv + uiautomator XML
mat trace runs/123/anna --persona anna --app-id com.example.app --personas personas.json

# Validate & compile ECR trace.json directly to Maestro .flow.yaml (zero Node/pnpm)
mat compile runs/123/anna/trace.json -o runs/123/anna/anna.flow.yaml

# Serve the local dashboard strictly on 127.0.0.1
mat serve runs/123 --dashboard-dir /path/to/mobile-agent-testers/dashboard --port 8765
```

## Development

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```
