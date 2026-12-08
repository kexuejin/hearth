# Hearth (火塘) — Cross-Platform Embedded Agent Core

Pure-Rust, Sans-IO embedded agent engine designed to run identically across **Tauri/Desktop**, **KMP (Android/JVM/iOS)**, **Swift**, and **Node.js**.

Built on the same multi-platform workspace conventions as [Luciola](https://github.com/kexuejin/luciola), evolving the event-sourced state machine from `firefly-agent`.

## Workspace Layout

- `crates/hearth-proto` — Zero-IO protocol vocabulary: `SessionEvent`, `NextAction`, `ToolSpec`, and canonical `ErrorCode`.
- `crates/hearth-core` — Zero-IO Sans-IO `AgentSession` state machine, incremental SSE codecs (OpenAI-compatible & Anthropic), approval gate, inbox (`steer` / `followup` / `ask_user`), Level-1/Level-2 skill disclosure, and snapshot persistence (`to_json` / `from_json`).
- `crates/hearth-runtime` — Tokio host runtime (`RuntimeDriver`, `ToolRouter`, `rmcp` stdio MCP client, and filesystem skill scanner with `.skill-lock.json` verification).
- `crates/hearth-cli` — Standalone CLI binary driving `hearth-runtime`.
- `bindings/hearth-uniffi` — Synchronous UniFFI (`=0.29.4`) bindings for Kotlin Multiplatform and Swift (zero `tokio` / zero `reqwest` / zero `rmcp` dependency).
- `bindings/hearth-kmp` — Flat `gobley-uniffi.toml` KMP module (Android / JVM / iOS) with `AgentController` and JNA JVM tests.
- `bindings/hearth-node` — Node.js N-API (`@hearth/core`) bindings backed by `hearth-runtime`.

## Quick Verification

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p hearth-node && node --test bindings/hearth-node/test.mjs
```
