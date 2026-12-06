# `yali` — Yet Another LLM Inference

[![CI](https://github.com/MeoHunterr/yali/actions/workflows/ci.yml/badge.svg)](https://github.com/MeoHunterr/yali/actions/workflows/ci.yml)
[![Release](https://github.com/MeoHunterr/yali/actions/workflows/release.yml/badge.svg)](https://github.com/MeoHunterr/yali/actions/workflows/release.yml)
[![License: GPL-3.0-only](https://img.shields.io/badge/license-GPL--3.0--only-blue.svg)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/rust-2024_edition-orange.svg)](Cargo.toml)

Pure Rust, native, GPU-rendered Local AI Studio built on `iced 0.14` and `wgpu`. Zero Electron, zero Tauri, zero WebView.

---

## Core Features

- **Native Dark/Light `iced 0.14` (`wgpu`) Studio:** Top-bar workspace navigation (`Chat`, `Model Search`, `Library`, `Model Server`, `Settings`), syntax-highlighted Markdown, keyboard shortcuts, and 120 Hz rendering isolated from all blocking I/O.
- **1-Click SHA-256-Verified `llama.cpp` Installer:** Downloads official GitHub release archives over an allowlisted HTTPS origin, verifies streaming SHA-256 digests before extraction, and installs `llama-server` atomically.
- **Hugging Face GGUF Search & Calibrated VRAM Fit:** Built-in Hub browser powered by `yali-hardware` GGUF v2/v3 header inspection, modeling exact GQA/MQA KV-cache growth, multi-shard GGUFs, and `mmproj` encoder overhead against primary GPU VRAM, with HTTP Range `206` resumable downloads and SHA-256 verification.
- **Real-Time Token Streaming with `Thinking` & `Vision` Toggles:** Coalesced SSE streaming with live decode `tok/s` telemetry, collapsible bounded `<think>` / `reasoning_content` panels, explicit thinking suppression, and decoupled local `mmproj` Vision image attachments.
- **Zero-Idle VRAM & Zero-Orphan Subprocess Lifecycle:** Cold-starts at `0 MB` model VRAM (`auto_load_last_model = false`) with `0` background `llama-server` processes; terminates supervised child processes cleanly on exit (`eject_model_on_exit = true`) via Linux `PR_SET_PDEATHSIG` and PID executable verification.
- **Vietnamese-Aware SQLite FTS5 Search:** Off-thread `WAL` SQLite persistence (`0700`/`0600` permissions) with normalized shadow columns (Unicode lowercasing, combining-mark stripping, `đ -> d`) and FTS5 prefix + `INSTR` fallback search across titles, system prompts, messages, and reasoning traces.
- **Hardened OpenAI-Compatible `Model Server`:** Local loopback HTTP server (`/v1/models`, `/v1/chat/completions`, `/health`) with pre-auth RFC 9112 header guards, constant-time Bearer token verification, CORS disabled by default, bounded connection concurrency, and strict upstream field allowlisting.

---

## Measured Footprint (Linux Wayland / Vulkan)

| Metric | Measured Value |
| :--- | :--- |
| Linux AppImage size | `~12 MiB` |
| Idle private heap (`RssAnon`) | `~31–48 MiB` |
| Idle total `VmRSS` (incl. Vulkan ICD + Wayland swapchain) | `~200–245 MiB` |
| Idle `llama-server` processes at cold start | `0` (`0 MB` model VRAM) |

---

## Installation

Prebuilt binaries and `SHA256SUMS` are published on [GitHub Releases](https://github.com/MeoHunterr/yali/releases/latest).

### Linux AppImage (Bazzite, SteamOS, Arch, Universal `x86_64`)

```bash
chmod +x Yali-x86_64.AppImage
./Yali-x86_64.AppImage
```

Host Vulkan, Wayland, and Mesa/NVIDIA libraries are never bundled inside the AppImage so `wgpu` uses your native graphics stack directly.

### Debian / Ubuntu / Linux Mint (`.deb`)

```bash
sudo apt install ./yali_<version>_amd64.deb
```

### Fedora / RHEL / openSUSE (`.rpm`)

```bash
# Fedora / RHEL
sudo dnf install ./yali-<version>-1.x86_64.rpm

# openSUSE
sudo zypper install ./yali-<version>-1.x86_64.rpm
```

### Linux Standalone Tarball (`.tar.gz`)

```bash
tar -xzf yali-linux-x86_64.tar.gz
./yali
```

### Windows (`x86_64` `.zip`)

Download `yali-windows-x86_64.zip`, extract, and launch `yali.exe`.

---

## Build from Source

### Prerequisites

- **Rust 1.85+** (2024 Edition)
- **Linux (`Wayland` / `X11` + `Vulkan`):**
  ```bash
  sudo apt-get install -y lld pkg-config libwayland-dev libxkbcommon-dev \
    libx11-dev libxcursor-dev libxi-dev libxrandr-dev libvulkan-dev
  ```
- **Windows:** MSVC Build Tools (`x86_64-pc-windows-msvc`).

### Compile & Run

```bash
git clone https://github.com/MeoHunterr/yali.git
cd yali

# Fast local release build (lto = false, codegen-units = 16)
cargo run --release -p yali

# Distribution build (thin LTO, codegen-units = 1, stripped)
cargo build --profile dist -p yali --locked
```

Database location defaults to `$XDG_DATA_HOME/yali/yali.db` (`~/.local/share/yali/yali.db` on Linux, `%LOCALAPPDATA%\yali\yali.db` on Windows) and can be overridden via `YALI_DB_PATH`.

### Verification Suite

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## Architecture

```text
crates/
├── core/       # Pure domain types, commands, events, and trait contracts (zero I/O)
├── hardware/   # RAM/VRAM probing, GGUF v2/v3 header parser, and layer-offload planner
├── hub/        # Hugging Face GGUF discovery, quant fit inspector, and resumable downloader
├── storage/    # Dedicated-thread SQLite (WAL + Vietnamese-aware FTS5) persistence
├── backend/    # Unified SSE client, llama-server supervisor, 1-click installer, and Model Server
└── ui/         # iced 0.14 + wgpu presentation views and off-render async coordinator
```

---

## License & Contributions

`yali` is licensed under the [GNU General Public License v3.0 only (`GPL-3.0-only`)](LICENSE).

All pull requests require acceptance of the short [Contributor License Agreement (CLA)](CONTRIBUTING.md#contributor-license-agreement-cla), certifying original work and granting maintainer `MeoHunterr` a perpetual, worldwide, non-exclusive, irrevocable, royalty-free license to use, modify, distribute, and relicense contributions under `GPL-3.0-only` or alternative terms.
