# yali — Yet Another LLM Inference

[![CI](https://github.com/MeoHunterr/yali/actions/workflows/ci.yml/badge.svg)](https://github.com/MeoHunterr/yali/actions/workflows/ci.yml)
[![Release](https://github.com/MeoHunterr/yali/actions/workflows/release.yml/badge.svg)](https://github.com/MeoHunterr/yali/actions/workflows/release.yml)
[![Rust 2024](https://img.shields.io/badge/rust-2024_edition-orange.svg)](Cargo.toml)
[![License: GPL-3.0-only](https://img.shields.io/badge/license-GPL--3.0--only-blue.svg)](LICENSE)

**Pure Rust, native, GPU-rendered Local AI Studio.**  
`~31–48 MiB` private heap (`0 MB` idle model VRAM) · `< 90 ms` cold DB/core init · **`12.5 MiB` Linux AppImage** (`~28.6 MiB` stripped ELF) · **Zero Electron · Zero Tauri · Zero WebView** · Rendered directly on Vulkan / DX12 / Metal via `iced 0.14` + `wgpu`.

*Your RAM and VRAM belong to model weights and KV caches—not a bundled Chromium browser burning 600 MB of memory to draw chat bubbles.*

![yali — Native GPU-Rendered Local AI Studio](docs/screenshots/yali-chat-dark.png)

---

## How yali Compares

| Studio | UI Runtime | Idle Memory | Cold Start | Package Size | License |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`yali`** | **Pure Rust (`iced` + `wgpu`)** | **`~31–48 MiB` heap** (`~200–255 MiB` incl. GPU driver) | **`< 90 ms` core** (`0` idle `llama-server`) | **`12.5 MiB` AppImage** (`~28.6 MiB` binary) | **`GPL-3.0-only`** |
| **LM Studio** | Electron (Chromium + Node.js) | ~450–800 MB | ~2–4 s | ~400–600 MB | Proprietary |
| **Jan** | Electron / WebView | ~350–700 MB | ~2–4 s | ~250–450 MB | AGPL-3.0 |
| **AnythingLLM** | Electron + Node backend | ~500–900 MB | ~3–5 s | ~450–700 MB | MIT |

---

## Highlights

- **Native 120 Hz Dark & Light Studio** — Top-bar workspace (`Chat`, `Model Search`, `Library`, `Model Server`) rendered directly on GPU.
- **1-Click `llama.cpp` Runtime** — Downloads and SHA-256-verifies official `llama-server` releases automatically.
- **Smart Hugging Face GGUF Hub** — Hardware-aware recommendations, verified badges, GQA + `mmproj` VRAM fit check, and resumable downloads.
- **Live Streaming, `Thinking` & `Vision` Toggles** — Token-by-token streaming with live `tok/s`, collapsible `<think>` blocks, and VRAM-saving Vision toggle.
- **Zero-Idle & Zero-Orphan VRAM** — Cold-starts with `0 MB` model VRAM (`auto_load` off by default) and auto-reaps `llama-server` on exit/crash.
- **Local OpenAI-Compatible Server** — Drop-in `/v1/chat/completions` & `/v1/models` endpoint with optional Bearer auth and CORS control.
- **Instant Offline History** — Local SQLite storage with full Unicode & Vietnamese-aware FTS5 search and `.md`/`.json` export.

---

## Installation

Download prebuilt packages and `SHA256SUMS` from [GitHub Releases (`v0.3.4`)](https://github.com/MeoHunterr/yali/releases/tag/v0.3.4):

| Platform | Install / Run |
| :--- | :--- |
| **Universal Linux (`AppImage`)** | `chmod +x Yali-x86_64.AppImage && ./Yali-x86_64.AppImage` |
| **Debian / Ubuntu (`.deb`)** | `sudo apt install ./yali_0.3.4_amd64.deb` |
| **Fedora / RHEL / openSUSE (`.rpm`)** | `sudo dnf install ./yali-0.3.4-1.x86_64.rpm` |
| **Windows Installer (Recommended)** | Run `Yali-Setup-0.3.4-x86_64.exe` (per-user, no Admin, shortcuts & Uninstall) |
| **Windows Portable (Zero-Install)** | Run `yali-portable-0.3.4-x86_64.exe` directly (or extract `yali-windows-x86_64.zip`) |

> **Platform support:** Prebuilt CI releases and automated verification currently cover **Linux (`x86_64`)** and **Windows (`x86_64`)**. **macOS (Metal)** is experimental and currently build-from-source only.

### Build from Source

Requires **Rust 1.88+** (2024 Edition) plus Linux `lld` + Wayland/X11/Vulkan dev headers or Windows MSVC Build Tools:

```bash
# Debian / Ubuntu build dependencies (lld is required by .cargo/config.toml)
sudo apt-get install -y lld pkg-config libwayland-dev libxkbcommon-dev \
  libx11-dev libxcursor-dev libxi-dev libxrandr-dev libvulkan-dev

# Fedora / RHEL build dependencies
sudo dnf install -y lld pkgconf-pkg-config wayland-devel libxkbcommon-devel \
  libX11-devel libXcursor-devel libXi-devel libXrandr-devel vulkan-loader-devel
```

```bash
git clone https://github.com/MeoHunterr/yali.git && cd yali

# Fast local release build
cargo build --release -p yali

# LTO distribution build (stripped)
cargo build --profile dist -p yali
```

---

## Architecture

6-crate Rust workspace with strict presentation/I/O isolation (see [ARCHITECTURE.md](ARCHITECTURE.md)):

- **`yali-core`** — Pure domain types, commands, events, and trait contracts (zero I/O).
- **`yali-hardware`** — RAM/VRAM probing, GGUF v2/v3 header parser, and layer-offload planner.
- **`yali-storage`** — Off-thread SQLite (`WAL` + Vietnamese-aware FTS5) persistence.
- **`yali-hub`** — Hugging Face GGUF discovery, quant fit inspector, and resumable downloader.
- **`yali-backend`** — SSE client, `llama-server` supervisor, 1-click installer, and OpenAI-compatible server.
- **`yali-ui`** — Pure `iced 0.14` + `wgpu` views and off-render async coordinator.

---

## License & Security

`yali` is licensed under the [GNU General Public License v3.0 only (`GPL-3.0-only`)](LICENSE). See [CHANGELOG.md](CHANGELOG.md) for release history and [SECURITY.md](SECURITY.md) for vulnerability reporting.

All pull requests require acceptance of the short [Contributor License Agreement (CLA)](CONTRIBUTING.md#contributor-license-agreement-cla) in [CONTRIBUTING.md](CONTRIBUTING.md).
