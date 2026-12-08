# Hearth Architectural Invariants

1. **Zero-IO Core Boundary**: `hearth-proto` and `hearth-core` MUST NEVER depend on `tokio`, `reqwest`, `rustls`, `rusqlite`, filesystem APIs, or subprocesses. All I/O is expressed through `NextAction` and fed back by the host.
2. **Zero-Tokio Mobile FFI**: `bindings/hearth-uniffi` MUST remain synchronous and `tokio`-free so mobile binaries stay small (~1–2.5 MB per arch) and avoid cross-FFI async deadlocks.
3. **Flat Gobley Config**: `bindings/hearth-kmp/gobley-uniffi.toml` MUST keep top-level flat keys (never `[bindings.kotlin]`), matching Luciola's KMP convention.
4. **Structured Wire Errors**: Every host-actionable error MUST map to a stable `snake_case` `ErrorCode` listed in `ErrorCode::ALL`.
5. **Deterministic Replay**: Core state transitions and SSE parsing MUST remain 100% deterministic and testable offline without network access.
