# `yali` — Yet Another Local Inference

[![CI](https://github.com/MeoHunterr/yali/actions/workflows/ci.yml/badge.svg)](https://github.com/MeoHunterr/yali/actions/workflows/ci.yml)
[![Release](https://github.com/MeoHunterr/yali/actions/workflows/release.yml/badge.svg)](https://github.com/MeoHunterr/yali/actions/workflows/release.yml)
[![Rust 2024](https://img.shields.io/badge/rust-2024_edition-orange.svg)](Cargo.toml)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue.svg)](LICENSE)

**Pure Rust, native, GPU-rendered Local AI Studio.**  
`< 30 MB` idle RAM · `< 80 ms` cold start · **24.4 MiB** stripped binary (`10.9 MiB` Linux AppImage) · **Zero Electron · Zero Tauri · Zero WebView** · Rendered directly on Vulkan / DX12 / Metal via `iced` + `wgpu`.

Your RAM and VRAM belong to model weights and KV caches—not a bundled Chromium browser burning 600 MB of memory to draw chat bubbles.

---

## How `yali` Compares

| Studio | UI Runtime | Idle RAM | Cold Start | Binary / Install Size | License |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`yali`** | **Pure Rust (`iced` + `wgpu`)** | **< 30 MB** | **< 80 ms** | **24.4 MiB binary (`10.9 MiB` AppImage)** | **GPL-3.0** |
| **LM Studio** | Electron (Chromium + Node.js) | ~450–800 MB | ~2–4 s | ~400–600 MB | Proprietary |
| **Jan** | Electron / WebView | ~350–700 MB | ~2–4 s | ~250–450 MB | AGPL-3.0 |
| **AnythingLLM** | Electron + Node backend | ~500–900 MB | ~3–5 s | ~450–700 MB | MIT |

---

## Technical Highlights

- **Hugging Face GGUF Hub & Resumable Downloader:** Built-in 3-pane Hub browser with per-quant hardware fit inspection, throttled download progress, HTTP Range `206` resumable `.part` transfers, and SHA-256 + GGUF header verification.
- **1-Click Engine Installer:** Automatically detects your platform and installs prebuilt `llama-server` binaries right from the UI—no manual compilation or `PATH` wrangling required.
- **Local OpenAI-Compatible API Server:** Built-in local HTTP server exposing `/v1/models` and `/v1/chat/completions` so IDEs, scripts, and CLI tools can talk directly to your active local model.
- **Direct GGUF Binary Header Inspection:** Bounded streaming parser reads GGUF v2/v3 headers directly from disk without `mmap`-ing multi-gigabyte tensor payloads—extracting architecture, block count, context length, quantization (`Q4_K_M`, `IQ4_XS`, `Q8_0`, `BF16`, …), and parameter counts in microseconds.
- **Automatic VRAM Layer-Offload Calculator:** Probes NVIDIA (`nvidia-smi`), Linux DRM `sysfs` (`amdgpu` / Intel discrete), and host RAM (`/proc/meminfo`, Win32 CIM, `vm_stat`). Reserves OS compositor + compute-buffer headroom and models SwiGLU/GQA FP16 KV-cache growth across context lengths to compute optimal `--n-gpu-layers` automatically, with live per-model slider overrides.
- **Single-Active-Model Lifecycle Supervisor:** Deterministic `llama-server` process manager serializes teardown, ephemeral `127.0.0.1` port allocation, bounded `stderr` ring-buffer draining, and `/health` readiness under an async lifecycle lock—preventing dual-model VRAM OOMs and guaranteeing zero leaked subprocesses on exit.
- **Native Wayland, X11 & Windows Studio:** GPU-accelerated native UI built on `iced 0.14` and `wgpu` with syntax-highlighted Markdown code blocks, one-click snippet copy, collapsible `reasoning_content` / `<think>` traces, conversation branching, prompt presets, context usage meter, multimodal attachments, keyboard-driven navigation (`Enter`, `Shift+Enter`, `Ctrl+N`, `Esc`), and `0%` CPU draw at idle.
- **Unified OpenAI / Ollama / Local SSE Engine:** Byte-level UTF-8 and split-`CRLF`-safe Server-Sent Events parser with bounded backpressure, delta coalescing, cooperative mid-token cancellation, and live decode `tok/s` telemetry (isolating token decode throughput from prompt-prefill TTFT).
- **Off-Thread SQLite + FTS5 Persistence:** Bundled SQLite running in `WAL` mode on a dedicated worker thread with FTS5 prefix indexing and substring fallback across titles, system prompts, messages, and reasoning chains.

---

## Architecture

`yali` enforces strict unidirectional crate boundaries so 120 Hz UI rendering is completely isolated from disk, network, and subprocess I/O:

```text
yali/
├── crates/
│   ├── core/       # Pure domain types, validated invariants, commands, events & traits (zero I/O)
│   ├── hardware/   # Host RAM / GPU VRAM probing & GGUF v2/v3 header + layer-offload planner
│   ├── hub/        # Hugging Face GGUF discovery, quant fit inspector & resumable downloader
│   ├── storage/    # Dedicated-thread SQLite (WAL + FTS5) persistence & schema migrations
│   ├── backend/    # Unified SSE client, llama-server supervisor, 1-click installer & OpenAI server
│   └── ui/         # Pure Rust iced + wgpu presentation views & async Coordinator runtime
```

1. **Presentation (`crates/ui/src/views`):** Pure state-to-widget projection with zero direct filesystem, SQLite, HTTP, or process calls.
2. **Async Coordinator (`crates/ui/src/coordinator*`):** Bridges UI commands (`AppCommand`), `StorageRepository`, `HardwareProbe`, `HubClient`, and `InferenceProvider` over bounded channels, coalescing high-frequency token deltas before frame presentation.
3. **Zero Panics in Production:** Workspace-wide Clippy lints (`unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`, `todo = "deny"`) enforce explicit error propagation across every crate.

---

## Download Prebuilt Releases

Prebuilt release packages and `SHA256SUMS.txt` are published automatically on [GitHub Releases](https://github.com/MeoHunterr/yali/releases/latest):

- **Linux (`x86_64` AppImage — GPU-safe for Bazzite, SteamOS, Fedora, Arch, Ubuntu):**
  ```bash
  chmod +x Yali-x86_64.AppImage
  ./Yali-x86_64.AppImage
  ```
  Host graphics libraries (`libvulkan`, `libwayland`, `libGL`, `libEGL`, Mesa/NVIDIA drivers) are intentionally never bundled inside the AppImage so `iced` / `wgpu` dynamically loads your system's native Vulkan/Wayland stack across immutable and standard Linux distros. A standalone `yali-linux-x86_64.tar.gz` tarball is also provided.
- **Windows (`x86_64`):**
  Download `yali-windows-x86_64.zip`, extract, and run `yali.exe`.

---

## Build from Source

### Prerequisites

- **Rust 1.85+** (Rust 2024 Edition)
- **Linux (`Wayland` / `X11` + `Vulkan`):**
  ```bash
  # Debian / Ubuntu
  sudo apt-get install -y pkg-config libwayland-dev libxkbcommon-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev libvulkan-dev
  ```
- **Windows:** MSVC Build Tools (`x86_64-pc-windows-msvc`), DX12 / Vulkan driver (ships standard on Windows 10/11).
- **Local GGUF Inference (optional):** Install `llama-server` with one click inside **Models & Settings**, place [`llama-server`](https://github.com/ggml-org/llama.cpp) on `PATH`, or point `yali` at an existing **Ollama** / **OpenAI-compatible** endpoint.

### Compile & Launch

```bash
git clone https://github.com/MeoHunterr/yali.git
cd yali
cargo run --release -p yali
```

To build a Linux AppImage locally (`dist/Yali-x86_64.AppImage` + `.sha256`):

```bash
./scripts/build-appimage.sh
```

By default, `yali` stores its SQLite database in `$XDG_DATA_HOME/yali/yali.db` (`~/.local/share/yali/yali.db` on Linux, `%LOCALAPPDATA%\yali\yali.db` on Windows). Override the path anytime with `YALI_DB_PATH=/path/to/custom.db`.

### Verification Suite

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## License

Licensed under the [GNU General Public License v3.0](LICENSE).
