# Architecture

`mat-rs` is a single-binary, pure-Rust companion for [`pierridotite/mobile-agent-testers`](https://github.com/pierridotite/mobile-agent-testers). It eliminates local runtime dependencies on Python, OpenSSL CLI binaries, Node 22, and `pnpm` by implementing the full post-run decryption, summarization, ECR trace compilation, and local review dashboard stack natively.

## Module Layout

| Module | Responsibility |
| --- | --- |
| `src/main.rs` | Clap CLI definition and subcommand dispatch (`personas`, `matrix`, `decrypt`, `summarize`, `trace`, `compile`, `serve`). |
| `src/personas.rs` | `personas.json` schema validation (platform, device, locale, network, color filters) and GitHub Actions matrix generation. |
| `src/crypto.rs` | OpenSSL-compatible RSA-OAEP + AES-256-CBC decryption and hardened `.tar.gz` extraction. |
| `src/summarize.rs` | Run directory traversal, issue deduplication/severity ranking, score averaging, and Markdown/JSON report rendering. |
| `src/ecr.rs` | `actions.tsv` + Android `uiautomator` XML parser, parameter redaction (`trace.params.json`), `ecr.trace/0` validator, and Maestro YAML compiler. |
| `src/server.rs` | `tiny_http` loopback server, embedded SVG favicon, CSRF-gated review endpoints, and secret isolation. |

---

## 1. OpenSSL-Compatible Hybrid Cryptography (`src/crypto.rs`)

Upstream `mobile-agent-testers` encrypts CI artifacts using `scripts/encrypt_results.sh`:

1. Generates a random symmetric passphrase.
2. Encrypts the `.tar.gz` archive using `openssl enc -aes-256-cbc -pbkdf2 -salt`.
3. Wraps the passphrase with the user's RSA public key via `openssl pkeyutl -encrypt -pkeyopt rsa_padding_mode:oaep`.

`mat-rs decrypt` implements exact wire-level interoperability in pure Rust:

- **RSA-OAEP unwrapping**: Supports both PKCS#8 and PKCS#1 private key PEMs (`rsa` crate). Because OpenSSL's `pkeyutl -pkeyopt rsa_padding_mode:oaep` defaults to **SHA-1** when `-pkeyopt rsa_oaep_md` is omitted, `--oaep-md auto` attempts SHA-1 first and falls back to SHA-256.
- **OpenSSL `Salted__` AES-256-CBC**:
  - Verifies the 8-byte `Salted__` magic header followed by the 8-byte random salt.
  - Derives 48 bytes (32-byte AES-256 key + 16-byte IV) via **PBKDF2-HMAC-SHA256** with **10,000 iterations** (OpenSSL's `-pbkdf2` default).
  - Decrypts the ciphertext with AES-256-CBC and PKCS#7 unpadding (`aes`, `cbc`, `pbkdf2`, `hmac`, `sha2`).

---

## 2. Hardened Tar Extraction (`src/crypto.rs`)

Because decrypted artifacts originate from CI runners executing untrusted app/LLM sessions, `safe_extract_tar_gz` enforces strict extraction invariants before touching the filesystem:

- **Path canonicalization**: Every entry path is inspected component-by-component. Any `Component::ParentDir` (`..`), `Component::RootDir` (`/`), `Component::Prefix`, or empty path aborts extraction immediately.
- **Link & device rejection**: `EntryType::Symlink`, `EntryType::Link` (hardlinks), FIFOs, and block/char device entries are unconditionally refused. Only `Regular`, `Continuous`, and `Directory` entries are accepted.

---

## 3. Native ECR-to-Maestro Compiler (`src/ecr.rs`)

Upstream relies on a Node 22 + `pnpm` workspace to validate `ecr.trace/0` traces and emit Maestro flows. `mat-rs` compiles directly in Rust:

1. **Trace construction (`mat-rs trace`)**:
   - Parses `actions.tsv` step logs alongside Android `uiautomator` XML dumps (`quick-xml`).
   - Resolves coordinates and ADB input commands to semantic UI selectors (`resource-id`, `content-desc`, `text`, or normalized bounds fallback).
   - Separates sensitive text inputs (emails, passwords, tokens) into `trace.params.json` while keeping parameterized placeholders in `trace.json`.
2. **Validation & compilation (`mat-rs compile`)**:
   - Validates `ecr.trace/0` structural and semantic invariants.
   - Emits deterministic Maestro `.flow.yaml` (`appId`, `launchApp`, `tapOn`, `inputText`, `swipe`, `pressKey`, `assertVisible`, etc.) via `serde_yaml_ng`.

---

## 4. Local Dashboard Server Security (`src/server.rs`)

`mat-rs serve` replaces local ad-hoc HTTP scripts with a locked-down `tiny_http` server:

- **Loopback by default**: Binds strictly to `127.0.0.1` unless explicitly overridden with `--host`.
- **Zero secret exposure**: `/api/run` reads only `trace.json`, `findings.json`, `trace.notes.json`, and screenshot filenames. It **never** reads or serves `trace.params.json`.
- **Strict screenshot allowlist**: `/api/screen` validates filenames against `^(\d{1,4})\.(png|svg)$` and resolves personas only against the discovered directory map—preventing directory traversal.
- **CSRF protection on mutations**: `POST /api/notes` and `POST /api/trace` require both `X-Dashboard: 1` and `Content-Type: application/json`, returning `403 Forbidden` otherwise.
- **Immutable exploration history**: `POST /api/trace` verifies that step IDs and actions match the original `trace.explored.json` snapshot (creating it on first edit), permitting reviewers to refine assertions/checks without altering recorded exploration steps.
- **Security headers**: Every response includes `Cache-Control: no-store` and `X-Content-Type-Options: nosniff`.
- **Embedded favicon**: `assets/favicon.svg` is compiled into the binary via `include_str!` and served on `/favicon.svg` and `/favicon.ico`.
