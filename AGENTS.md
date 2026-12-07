# AGENTS.md

Pure Rust, native, GPU-rendered Local AI Studio. Zero Electron, zero Tauri, zero WebView.

## 0. Mandatory Anti-Regression Rule (Read Before Any Edit)
- **ALWAYS read `RULES.md` before modifying any code.** Every invariant in `RULES.md` is non-negotiable.
- Whenever a new systemic bug class is fixed and live-verified, codify the concise `NEVER X -> ALWAYS Y` invariant in BOTH `RULES.md` and `.agent/rules/anti-regression.md` in lockstep.

## 0.5. Rule & Prompt Authoring Discipline (Context-Budget Law)
1. **Hard File Budget:** `RULES.md` (mirrored identically to `.agent/rules/anti-regression.md`) MUST stay `<= 110` lines total.
2. **Telegraphic Density (`<= 30` words per bullet):** Every rule MUST follow `- **<Tag>:** NEVER <anti-pattern> -> ALWAYS <exact technical invariant>.` Strip historical post-mortems, filler prose, and redundant explanations.
3. **Merge, Never Blindly Append:** Fold new invariants into existing domain bullets instead of appending multi-sentence paragraphs.
4. **Terse Task/Sub-Agent Prompting:** Write plans, sub-agent delegations, and rule updates as imperative, token-dense checklists (`target file` + `hard constraint` + `verification command`) with zero conversational padding.

## 1. Verification Commands (Run Verbatim Before Completing Any Task)
1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`

All three commands MUST pass with zero errors and zero warnings before declaring work done.

## 1.5. New Feature Anti-Decay Checklist (Mandatory Pre-Ship Gates)
Every new feature or refactor MUST satisfy all 5 gates before commit:
1. **Gate 1 (Cumulative Resource Accounting):** Debit failed/rejected/skipped stream or loop attempts against total byte & item budgets (`[SEC-DECOMPRESS-BUDGET]`).
2. **Gate 2 (Contract Reality Check):** Every UI button, CLI flag (`--help`/`--version` headless-safe, logs to `stderr`), or generated code snippet MUST only advertise routes/flags verified against the live server/binary.
3. **Gate 3 (Shared Engine Spec Parity):** Any new `LlamaLaunchSpec` knob MUST be shared identically across Startup Warm-Load, Chat UI, AND `LocalApiServer` so one surface never restarts another's warm model.
4. **Gate 4 (Shell/Delimiter Token Boundaries):** Single-quote and strip `$`/`` ` `` in shell snippets; enforce exact token boundaries on format parsers (`/Fl` + PDF delimiter, SQLite `bm25()` exact column count including `UNINDEXED`).
5. **Gate 5 (Automated Hygiene Gate):** `cargo clippy` (`clippy.toml`: `<=60` lines, `<=6` args) + `workspace_hygiene_gate` enforce `<=400` lines/file, `<=60` lines/prod fn, `<=6` fn args, `0` non-core `///`, view I/O isolation, pinned CI SHAs, version parity, and `RULES.md` sync automatically.

## 2. Zero-Noise Comment Policy (Strictly Enforced)
- **NO "What" Comments:** Never write comments that restate what the code, types, or function names already express (e.g., `// parse JSON`, `// increment counter`, `// send event to UI`). Make the code self-documenting through clear naming and Rust types.
- **NO Conversational or Changelog Comments:** Never write `// Added error handling`, `// Fixed bug`, `// Changed from X to Y`, `// TODO`, or leave commented-out dead code. Git history tracks changes, not comments.
- **Comment ONLY the Non-Obvious "Why":** Inline comments are allowed ONLY for:
  1. OS, GPU driver, or `llama.cpp` bug workarounds (include issue link/ID).
  2. Concurrency, lock ordering, or subtle async cancellation invariants.
  3. Non-trivial math, quantization, or VRAM estimation formulas.
  4. Mandatory `// SAFETY:` justifications above any `unsafe` block.
- **Doc Comments (`///`):** Add concise `///` docs ONLY on public traits and non-obvious public APIs in `crates/core`. Omit redundant doc comments on self-explanatory structs, enum variants, and getters.

## 3. Code & Safety Constraints
- **File & Function Limits:** Max **400 lines** per `.rs` file; max **60 lines** per function. Split modules proactively before crossing limits.
- **No Trivial Wrappers:** Do not create single-use 1–2 line helper functions; inline them.
- **Zero Panics in Production:** `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, and `unimplemented!()` are forbidden outside `#[cfg(test)]`. Propagate errors with `?` using `thiserror` in library crates and `anyhow` in the binary entrypoint.
- **Async Hygiene:** Never block the async executor (`std::thread::sleep`, heavy file I/O, or CPU/FFI inference calls inside `async fn`). Offload blocking/FFI work to dedicated worker threads or `spawn_blocking`. Do not mark purely synchronous functions `async`.
- **Dependency Lock:** Never add new crates or enable heavy Cargo features without explicit user approval.

## 4. Architecture & Multi-Agent Discipline
- Read `ARCHITECTURE.md` before creating modules or crossing crate boundaries.
- **UI Isolation:** `crates/ui/src/views/` and pure UI state reducers are strictly presentation-only (zero HTTP, SQLite, filesystem, or inference calls). Async orchestration lives exclusively in `crates/ui/src/coordinator*` off the render path.
- **Contract Lock:** Never change public traits or shared types in `crates/core` without proposing the diff and getting explicit approval first.
- **Worktree Scope:** When working in a parallel `git worktree`, touch ONLY files inside your assigned crate/module. Do not reformat or refactor unrelated files.
- **Communication:** Be terse and direct. Skip preambles and summaries of obvious diffs.

## 5. Autonomous Git & Delivery Protocol (Mandatory)
Immediately after all 3 verification commands (`cargo fmt`, `cargo clippy`, `cargo test`) pass with zero warnings, handle Git automatically without waiting for manual user commands:
1. Run `git status` and `git diff` to ensure zero build artifacts, `.gguf`, `.db`, secrets, or out-of-scope crate edits are included.
2. Stage changes and create a concise Conventional Commit (`feat(<crate>): ...`, `fix(<crate>): ...`, `chore: ...`). Do NOT add `Co-Authored-By` spam or conversational trailers.
3. Automatically push the active branch to `origin` (`git push -u origin HEAD`).

- Never force-push `main`.
- Never commit directly to `main` from a feature worktree.
- NEVER enable `git config extensions.worktreeConfig` (breaks IDE worktree integration).
