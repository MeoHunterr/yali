# ARCHITECTURE.md

## 1. Non-Negotiable System Invariants
- **Pure Rust Native:** GPU-accelerated native GUI, <30MB idle RAM, instant cold start, zero WebView/JS runtime.
- **Strict Unidirectional Dependencies:** Prevents circular coupling, isolates UI rendering at 120Hz from blocking I/O, and keeps incremental `cargo check` fast past 100k LOC.

## 2. Cargo Workspace Layout
~~~text
/
├── Cargo.toml              # Workspace root & centralized dependency versions
├── AGENTS.md               # Mandatory engineering & verification rules for AI agents
├── ARCHITECTURE.md         # System boundaries, data flow, and crate contracts
└── crates/
    ├── core/               # Pure domain types, events, commands, and Trait contracts (NO I/O)
    ├── backend/            # Inference implementations (llama.cpp FFI, Ollama, OpenAI HTTP)
    ├── storage/            # SQLite persistence (chat history, settings, model registry)
    ├── hardware/           # System RAM / GPU VRAM probing & GGUF layer offload calculator
    └── ui/                 # Pure Rust GUI presentation & application entrypoint
~~~

## 3. Crate Dependency Rules
- `core` -> depends on **zero** internal crates and performs **zero** I/O.
- `backend` -> depends ONLY on `core`.
- `storage` -> depends ONLY on `core`.
- `hardware` -> depends ONLY on `core`.
- `ui` (and top-level app coordinator) -> wires `core`, `backend`, `storage`, and `hardware` together via bounded async channels.
- Importing `ui` from any lower crate or importing `storage` inside `backend` is strictly forbidden.

## 4. Runtime & Data Flow Contract
1. **Render Thread (`crates/ui`):** Captures user input, mutates purely visual state, and sends `AppCommand` messages over a non-blocking channel. Never awaits network, disk, or FFI calls on the UI thread.
2. **Coordinator / Async Runtime:** Receives `AppCommand`, queries `storage`, and invokes `InferenceProvider` implementations in `backend`.
3. **Streaming Backpressure:** `backend` emits `StreamEvent` (`TokenDelta`, `UsageStats`, `Completed`, `Failed`) via bounded channels back to `ui` for incremental rendering without frame drops.

## 5. Testing Strategy
- `core`, `hardware`: Pure deterministic unit tests (zero mocks needed).
- `backend`: Mock HTTP/SSE streams and mock FFI boundaries against `core` traits; never require downloading real multi-GB GGUF weights in standard `cargo test`.
- `storage`: Use isolated in-memory SQLite (`:memory:`) per test case.