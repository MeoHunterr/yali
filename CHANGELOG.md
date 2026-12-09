# Changelog

All notable changes to `yali` are documented in this file.

## [0.3.4] - 2026-12-08

### Added
- Windows x86_64 distribution: static-CRT portable executable (`+crt-static`, GUI subsystem, `CREATE_NO_WINDOW`), per-user NSIS installer (`Yali-Setup-0.3.4-x86_64.exe`), deterministic `yali.ico`, and `.gguf` file association / CLI open support (`yali [MODEL.gguf]`).
- 6-category Settings Studio with live filter, idle model TTL eviction, and safety guardrails.
- Multi-family Hugging Face GGUF discovery with category fan-out, anti-spam ranking, and fresh rotation.
- In-place conversation tree branching, model attribution badges, studio code blocks, pre-load configurator, hover actions, VRAM pill, and context presets.

### Fixed
- Resolved v0.3.4 release audit findings: balanced PDF nested dictionary parsing, `LlamaLaunchSpec` parity across startup/chat/API (`cpu_threads`, `vision_enabled`), clipboard image size/dimension checks (including WebP `VP8`/`VP8L` and JPEG SOF), safe Windows download rename, PID reuse guards, and stricter CLI argument validation.
- Hardened automated `workspace_hygiene_gate` checks for `pub(crate)` functions, complexity allow attributes, and Windows portable/NSIS invariants.

## [0.3.3] - 2026-12-06

### Added
- Automated workspace hygiene gates (`workspace_hygiene_gate`) enforcing file/function size limits, view I/O isolation, pinned CI SHAs, version parity, and `RULES.md` sync.

### Fixed
- Resolved v0.3.2 audit findings across backend, storage, hub, and UI crates, plus Unix-only test gating on Windows CI.

## [0.3.2] - 2026-12-06

### Added
- VRAM Saver KV-cache quantization (`Q8_0`/`Q4_0` with automatic Flash Attention), PDF text extraction + BM25 RAG retrieval, and Model Server quick-start dev kit.
- Clipboard image paste, file drag-and-drop, quant hero card, local folder scan, and chat turn actions.

## [0.3.1] - 2026-12-06

### Added
- `.deb` and `.rpm` Linux release packaging alongside AppImage and tarball releases.
- `GPL-3.0-only` licensing and Contributor License Agreement (CLA).

### Fixed
- Pinned all GitHub Actions workflows to 40-character commit SHAs and hardened release supply-chain checks.

## [0.3.0] - 2026-12-06

### Added
- Renamed project to `yali` (*Yet Another LLM Inference*).
- Top-bar segmented Studio layout (`Chat`, `Model Search`, `Library`, `Model Server`) with Dark & Light themes.
- Smart model lifecycle (`Thinking` / `Vision` toggles, warm lease reuse, zero-orphan `llama-server` reaping), Vietnamese-aware FTS5 search, resumable Hugging Face downloads, and KDE/Wayland desktop integration.

## [0.2.0] - 2026-12-05

### Added
- Initial 6-crate pure Rust workspace (`yali-core`, `yali-hardware`, `yali-storage`, `yali-hub`, `yali-backend`, `yali-ui`) with native `iced 0.14` + `wgpu` rendering, 1-click `llama-server` installer, local OpenAI-compatible API server, and Linux AppImage packaging.
