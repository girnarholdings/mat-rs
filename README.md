<div align="center">

<img src="assets/favicon.svg" alt="mat-rs logo" width="88" height="88" />

# mat-rs

**Fast, single-binary Rust companion CLI for [`mobile-agent-testers`](https://github.com/pierridotite/mobile-agent-testers)**

[![CI](https://github.com/girnarholdings/mat-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/girnarholdings/mat-rs/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-orange?logo=rust)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

</div>

---

`mat-rs` replaces the fragmented local **Python + Bash + OpenSSL CLI + Node 22 + pnpm** toolchain around [`pierridotite/mobile-agent-testers`](https://github.com/pierridotite/mobile-agent-testers) with a single **3.3 MB** stripped Rust binary:

- **Zero runtime dependencies** — pure-Rust RSA-OAEP + OpenSSL `Salted__` AES-256-CBC decryption, safe `.tar.gz` extraction, and native ECR-to-Maestro compilation.
- **Hardened by default** — rejects tar path traversal (`..`), absolute paths, symlinks, and hardlinks; binds the local dashboard strictly to `127.0.0.1`; never exposes `trace.params.json`.
- **Drop-in CI & local compatibility** — replaces `scripts/matrix.py`, `scripts/summarize.py`, `scripts/collect.sh` decryption, and the Node/pnpm ECR compiler.

## Pipeline Overview

```mermaid
flowchart LR
    subgraph CI["GitHub Actions / Persona Runs"]
        P["personas.json"] -->|mat-rs matrix| M["GHA Matrix JSON"]
        E["*.key.bin + *.tgz.enc"]
    end

    subgraph Local["mat-rs Single Binary"]
        E -->|mat-rs decrypt| D["Safe Extracted Run Dir"]
        D -->|mat-rs summarize| R["Markdown / JSON Report"]
        D -->|mat-rs serve| U["127.0.0.1 Dashboard"]
        D --> A["actions.tsv + uiautomator XML"]
        A -->|mat-rs trace| T["trace.json + trace.params.json"]
        T -->|mat-rs compile| Y["Maestro .flow.yaml"]
    end
```

## CLI Command Summary

| Command | Purpose | Replaces |
| --- | --- | --- |
| `mat-rs personas` | Validate and list personas from `personas.json` (table or JSON) | Ad-hoc JSON inspection |
| `mat-rs matrix` | Build GitHub Actions / local persona execution matrix JSON | `scripts/matrix.py` |
| `mat-rs decrypt` | Pure-Rust RSA-OAEP + AES-256-CBC decryptor & hardened `.tar.gz` extractor | `openssl` + `tar` in `collect.sh` |
| `mat-rs summarize` | Aggregate `findings.json` across personas into Markdown or JSON | `scripts/summarize.py` |
| `mat-rs trace` | Build `ecr.trace/0` `trace.json` + `trace.params.json` from `actions.tsv` & XML | Node/TS trace builder |
| `mat-rs compile` | Validate `trace.json` and compile directly to Maestro `.flow.yaml` | Node 22 + `pnpm` ECR compiler |
| `mat-rs serve` | Loopback (`127.0.0.1`) dashboard UI & CSRF-protected review API | Local HTTP/Node dev server |

See [docs/CLI.md](docs/CLI.md) for the complete flag-by-flag reference.

## Installation & Build

Requires Rust (2024 edition / `rustc 1.85+`):

```bash
git clone https://github.com/girnarholdings/mat-rs.git
cd mat-rs

# Optimized release build (LTO + stripped symbols, ~3.3 MB binary)
cargo build --release
./target/release/mat-rs --help

# Or install directly into ~/.cargo/bin
cargo install --path .

# Optional size-optimized build (opt-level = "z")
cargo build --profile release-small
```

## Quickstart

```bash
# 1. List and validate personas
mat-rs personas -f /path/to/mobile-agent-testers/personas.json

# 2. Build GitHub Actions matrix JSON
mat-rs matrix -f personas.json -p android -r anna,malik --github-output

# 3. Decrypt and safely extract an encrypted persona artifact
mat-rs decrypt \
  --key-bin runs/123/enc/anna.key.bin \
  --tgz-enc runs/123/enc/anna.tgz.enc \
  --private-key ~/.mobile-agent-testers/key.pem \
  -o runs/123/anna

# 4. Summarize a collected run (Markdown or JSON)
mat-rs summarize runs/123 --personas personas.json --format markdown

# 5. Build ECR trace.json + trace.params.json from actions.tsv + uiautomator XML
mat-rs trace runs/123/anna \
  --persona anna \
  --app-id com.example.app \
  --personas personas.json

# 6. Validate & compile ECR trace.json directly to Maestro .flow.yaml (zero Node/pnpm)
mat-rs compile runs/123/anna/trace.json -o runs/123/anna/anna.flow.yaml

# 7. Serve the local dashboard strictly on 127.0.0.1
mat-rs serve runs/123 \
  --dashboard-dir /path/to/mobile-agent-testers/dashboard \
  --port 8765
```

## Documentation

- [CLI Reference (`docs/CLI.md`)](docs/CLI.md) — Complete flag-by-flag reference and HTTP endpoint documentation.
- [Architecture (`docs/ARCHITECTURE.md`)](docs/ARCHITECTURE.md) — OpenSSL RSA-OAEP + AES-256-CBC interop, hardened tar extraction, native ECR-to-Maestro compiler, and dashboard security model.
- [Alternatives & Comparison (`docs/ALTERNATIVES.md`)](docs/ALTERNATIVES.md) — How `mat-rs` compares with `mobile-agent-testers`, Maestro, Mobile MCP, Mobilerun, and Momentic.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

## License

[MIT](LICENSE)
