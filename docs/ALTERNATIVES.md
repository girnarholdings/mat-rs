# Alternatives & Comparison

How `mat-rs` fits into the mobile testing ecosystem and how it compares to upstream `mobile-agent-testers` and other mobile automation tools.

## Comparison Matrix

| Tool | Primary Role | Runtime Requirements | Determinism | Artifact Crypto & Review UI | Best Used For |
| --- | --- | --- | --- | --- | --- |
| **`mat-rs`** | Companion CLI for `mobile-agent-testers` | Single static binary (zero runtime deps) | Deterministic (`trace` -> Maestro YAML) | Built-in pure-Rust RSA/AES decryptor + loopback dashboard | Fast local decryption, summarization, ECR-to-Maestro compilation, and dashboard review |
| **[`mobile-agent-testers`](https://github.com/pierridotite/mobile-agent-testers)** | Full AI persona exploratory testing framework (CI workflows, agent harness, personas) | Python 3, Bash, OpenSSL CLI, Node 22, `pnpm`, GitHub Actions | Exploratory LLM runs + ECR compilation | Shell scripts (`openssl` CLI) + Python scripts + Node ECR | Running the cloud/CI AI persona test matrix and collecting encrypted artifacts |
| **[Maestro](https://maestro.mobile.dev/)** | Deterministic mobile UI test runner | JVM / Maestro CLI | Fully deterministic YAML flows | None (test execution engine) | Running compiled `.flow.yaml` regression suites in CI or locally |
| **[Mobile MCP](https://github.com/mobile-next/mobile-mcp)** | MCP server exposing mobile device controls to AI agents | Node.js + ADB / WDA | Non-deterministic (live agent tool calls) | None | Interactive, ad-hoc agent control of a phone/emulator from an IDE or LLM client |
| **[Mobilerun](https://mobilerun.ai/)** | Managed cloud infrastructure for mobile AI agents | Cloud API / SDK | Exploratory agent runs | Managed cloud dashboard | Hosted cloud device farms for AI-driven mobile automation without self-hosting emulators |
| **[Momentic](https://momentic.ai/)** | Commercial AI-assisted end-to-end testing platform | SaaS / CLI | Hybrid (AI locators + assertions) | Managed SaaS dashboard | Turnkey commercial E2E testing with hosted maintenance and visual dashboards |

---

## When to Use `mat-rs`

- **Use `mat-rs` alongside `mobile-agent-testers`**: Keep `mobile-agent-testers` for your GitHub Actions persona runners and `personas.json` definitions, and use `mat-rs` locally (and in CI summary/matrix steps) so developers do not need Python virtualenvs, OpenSSL CLI quirks, or Node 22 + `pnpm` installed just to decrypt runs, compile Maestro flows, or inspect the dashboard.
- **Pair `mat-rs compile` with Maestro**: Let AI personas explore your app in `mobile-agent-testers`, compile the recorded `actions.tsv` + XML into a deterministic `.flow.yaml` via `mat-rs trace` + `mat-rs compile`, and run that flow cheaply in CI with `maestro test`.
- **When you need live interactive device driving**: Use Mobile MCP or Mobilerun—`mat-rs` intentionally focuses on offline/local artifact processing, compilation, and review rather than driving live devices over ADB/WDA.
