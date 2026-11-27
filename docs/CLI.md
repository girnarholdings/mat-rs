# CLI Reference

Complete flag-by-flag reference for `mat-rs`.

```bash
mat-rs <COMMAND> [OPTIONS]
```

Global options:
- `-h, --help` — Print help information for `mat-rs` or any subcommand.
- `-V, --version` — Print the installed `mat-rs` version.

---

## `mat-rs personas`

Validate and list persona definitions from `personas.json`.

```bash
mat-rs personas [OPTIONS]
```

| Flag | Default | Description |
| --- | --- | --- |
| `-f, --file <FILE>` | `personas.json` | Path to `personas.json`. |
| `-p, --platform <PLATFORM>` | *(all)* | Optional platform filter (`android`, `ios`, or `web`). |
| `--json` | `false` | Emit validated personas as pretty-printed JSON instead of an aligned text table. |

**Examples**

```bash
# List all Android personas in table format
mat-rs personas -f personas.json -p android

# Emit validated personas as JSON
mat-rs personas -f personas.json --json
```

---

## `mat-rs matrix`

Build a GitHub Actions or local persona execution matrix JSON (drop-in replacement for `scripts/matrix.py`).

```bash
mat-rs matrix [OPTIONS]
```

| Flag | Default | Description |
| --- | --- | --- |
| `-f, --file <FILE>` | `personas.json` | Path to `personas.json`. |
| `-p, --platform <PLATFORM>` | `android` | Target platform (`android`, `ios`, or `web`). |
| `-r, --personas <LIST>` | `all` | Comma-separated persona IDs (e.g., `anna,malik`), `all`, or `none`. |
| `--github-output` | `false` | Emit single-line GitHub Actions output format (`<platform>=<json>`). |

**Examples**

```bash
# Emit GitHub Actions output line for two Android personas
mat-rs matrix -f personas.json -p android -r anna,malik --github-output

# Pretty-print all iOS personas as JSON
mat-rs matrix -f personas.json -p ios -r all
```

---

## `mat-rs decrypt`

Decrypt a hybrid-encrypted artifact pair (`<name>.key.bin` + `<name>.tgz.enc`) produced by `mobile-agent-testers` CI and safely extract its `.tar.gz` contents.

```bash
mat-rs decrypt --key-bin <FILE> --tgz-enc <FILE> --private-key <PEM> -o <DIR> [OPTIONS]
```

| Flag | Default | Description |
| --- | --- | --- |
| `--key-bin <FILE>` | *(required)* | Path to the RSA-OAEP wrapped AES passphrase (`<name>.key.bin`). |
| `--tgz-enc <FILE>` | *(required)* | Path to the OpenSSL AES-256-CBC encrypted archive (`<name>.tgz.enc`). |
| `--private-key <PEM>` | *(required)* | Path to the RSA private key in PKCS#8 or PKCS#1 PEM format. |
| `-o, --out <DIR>` | *(required)* | Output directory for safe extraction (created if missing). |
| `--oaep-md <DIGEST>` | `auto` | RSA-OAEP hash digest: `auto` (tries SHA-1 first matching OpenSSL defaults, then SHA-256), `sha1`, or `sha256`. |

**Security guarantees**
- Rejects archive members containing `..` parent traversal or absolute paths.
- Rejects symlinks, hardlinks, FIFOs, and device nodes.

**Example**

```bash
mat-rs decrypt \
  --key-bin runs/123/enc/anna.key.bin \
  --tgz-enc runs/123/enc/anna.tgz.enc \
  --private-key ~/.mobile-agent-testers/key.pem \
  -o runs/123/anna
```

---

## `mat-rs summarize`

Aggregate `findings.json` across all persona directories in a collected run into a Markdown report or structured JSON (drop-in replacement for `scripts/summarize.py`).

```bash
mat-rs summarize <RUN_DIR> [OPTIONS]
```

| Argument / Flag | Default | Description |
| --- | --- | --- |
| `<RUN_DIR>` | *(required)* | Collected run directory (e.g., `runs/123`). |
| `-p, --personas <FILE>` | *(none)* | Optional path to `personas.json` to enrich output with device metadata. |
| `-f, --format <FORMAT>` | `markdown` | Output format: `markdown` or `json`. |
| `--no-credit` | `false` | Omit the trailing `mobile-agent-testers` credit line in Markdown output. |

**Examples**

```bash
# Render Markdown summary for a PR comment
mat-rs summarize runs/123 --personas personas.json --format markdown

# Emit machine-readable JSON
mat-rs summarize runs/123 --format json
```

---

## `mat-rs trace`

Build an ECR trace (`trace.json`) and separated secrets/parameters file (`trace.params.json`) from `actions.tsv` and Android `uiautomator` XML hierarchy dumps (`ecr.trace/0` schema).

```bash
mat-rs trace <RESULTS_DIR> --persona <ID> --app-id <PACKAGE> [OPTIONS]
```

| Argument / Flag | Default | Description |
| --- | --- | --- |
| `<RESULTS_DIR>` | *(required)* | Results directory for a single persona (contains `actions.tsv` and XML dumps). |
| `--persona <ID>` | *(required)* | Persona ID to associate with the trace. |
| `--app-id <PACKAGE>` | *(required)* | Android application package ID (e.g., `com.example.app`). |
| `--personas <FILE>` | `personas.json` | Path to `personas.json` for persona metadata lookup. |
| `--log <FILE>` | `<RESULTS_DIR>/actions.tsv` | Custom path to `actions.tsv`. |
| `--now <ISO8601>` | *(current UTC)* | Optional ISO-8601 timestamp override for deterministic output. |
| `--model <NAME>` | *(none)* | Optional LLM model name recorded in trace provenance. |

**Example**

```bash
mat-rs trace runs/123/anna \
  --persona anna \
  --app-id com.example.app \
  --personas personas.json \
  --model gemini-2.5-pro
```

---

## `mat-rs compile`

Validate an ECR `trace.json` and compile it directly to a deterministic Maestro `.flow.yaml` without Node 22 or `pnpm`.

```bash
mat-rs compile <TRACE_JSON> [OPTIONS]
```

| Argument / Flag | Default | Description |
| --- | --- | --- |
| `<TRACE_JSON>` | *(required)* | Path to the input ECR `trace.json` file. |
| `-o, --out <FILE>` | *(stdout)* | Output path for the compiled Maestro `.flow.yaml`. Prints to stdout if omitted. |
| `--validate-only` | `false` | Validate the trace schema and invariants without emitting YAML. |

**Examples**

```bash
# Compile trace.json to a Maestro flow file
mat-rs compile runs/123/anna/trace.json -o runs/123/anna/anna.flow.yaml

# Validate only (non-zero exit code on schema/semantic errors)
mat-rs compile runs/123/anna/trace.json --validate-only
```

---

## `mat-rs serve`

Serve the local `mobile-agent-testers` dashboard UI and run review API on loopback (`127.0.0.1` by default).

```bash
mat-rs serve <RUN_DIR> [OPTIONS]
```

| Argument / Flag | Default | Description |
| --- | --- | --- |
| `<RUN_DIR>` | *(required)* | Collected run directory (e.g., `runs/123`). |
| `--dashboard-dir <DIR>` | `dashboard` | Path to the `dashboard/` static directory containing `index.html`, `app.js`, and `style.css`. |
| `--host <ADDR>` | `127.0.0.1` | Bind host address. Keep on loopback unless intentionally tunneling. |
| `-p, --port <PORT>` | `8765` | Bind TCP port (`0` selects an ephemeral OS-assigned port). |

**HTTP Endpoints**
- `GET /`, `/app.js`, `/style.css` — Static dashboard assets from `--dashboard-dir`.
- `GET /favicon.svg`, `/favicon.ico` — Embedded SVG favicon (`image/svg+xml`).
- `GET /api/run` — Aggregated run state (`trace.json`, `findings.json`, `trace.notes.json`, and screenshot URLs). Never reads or exposes `trace.params.json`.
- `GET /api/screen?persona=<key>&name=<file>` — Serves validated `NNNN.(png|svg)` screenshots only.
- `POST /api/notes?persona=<key>` — Saves reviewer notes to `trace.notes.json` (requires `X-Dashboard: 1` and `Content-Type: application/json`).
- `POST /api/trace?persona=<key>` — Validates and saves edited trace checks while preserving explored steps (requires `X-Dashboard: 1` and `Content-Type: application/json`).
