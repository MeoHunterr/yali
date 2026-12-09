# ARCHITECTURE.md

## 1. Non-Negotiable System Invariants
- **Pure Rust Native:** GPU-accelerated native GUI with measured Linux Wayland/Vulkan footprint of ~31–48 MiB idle private heap (`RssAnon`), ~200–255 MiB total `VmRSS` including shared GPU Vulkan ICD & Wayland swapchain mappings, `0 MB` model VRAM and `0` `llama-server` processes at cold idle, instant cold start, and zero WebView/JS runtime.
- **Strict Unidirectional Dependencies:** Prevents circular coupling, isolates UI rendering at 120Hz from blocking I/O, and keeps incremental `cargo check` fast past 100k LOC.

## 2. Cargo Workspace Layout
~~~text
/
├── Cargo.toml              # Workspace root & centralized dependency versions
├── AGENTS.md               # Mandatory engineering & verification rules for AI agents
├── ARCHITECTURE.md         # System boundaries, data flow, and crate contracts
└── crates/
    ├── core/               # Pure domain types, events, commands, and Trait contracts (NO I/O)
    ├── backend/            # Inference implementations (llama-server subprocess, Ollama, OpenAI HTTP, local API server)
    ├── storage/            # SQLite persistence (chat history, settings, model registry, downloads)
    ├── hardware/           # System RAM / GPU VRAM probing & GGUF layer offload calculator
    ├── hub/                # Hugging Face GGUF discovery, quant fit inspector, & resumable downloader
    └── ui/                 # Pure Rust GUI presentation & application entrypoint
~~~

## 3. Crate Dependency Rules
- `core` -> depends on **zero** internal crates and performs **zero** I/O.
- `backend` -> depends ONLY on `core`.
- `storage` -> depends ONLY on `core`.
- `hardware` -> depends ONLY on `core`.
- `hub` -> depends ONLY on `core` and `hardware`.
- `ui` (and top-level app coordinator) -> wires `core`, `backend`, `storage`, `hardware`, and `hub` together via bounded async channels.
- Importing `ui` from any lower crate or importing `storage` inside `backend` or `hub` is strictly forbidden.

## 4. Runtime & Data Flow Contract
1. **Render Thread (`crates/ui/src/views/` & state reducers):** Captures user input, mutates purely visual state, and sends `AppCommand` messages over a non-blocking channel. Never awaits network, disk, or FFI calls on the UI thread.
2. **Coordinator / Async Runtime (`crates/ui/src/coordinator*`):** Receives `AppCommand`, queries `storage`, orchestrates `hub` discovery/downloads, and invokes `InferenceProvider` implementations in `backend`.
3. **Streaming Backpressure:** `backend` emits `StreamEvent` (`TokenDelta`, `UsageStats`, `Completed`, `Failed`) and `hub` emits throttled (~8 Hz) download progress via bounded channels back to `ui` for incremental rendering without frame drops.

## 5. Testing Strategy
- `core`, `hardware`: Pure deterministic unit tests (zero mocks needed).
- `backend`: Mock HTTP/SSE streams and mock subprocess launchers against `core` traits; never require downloading real multi-GB GGUF weights in standard `cargo test`.
- `hub`: Deterministic local `TcpListener` mock HTTP servers testing HF API JSON/README parsing, Range `206` resumable `.part` downloads, and SHA-256/GGUF verification.
- `storage`: Use isolated in-memory SQLite (`:memory:`) per test case.
