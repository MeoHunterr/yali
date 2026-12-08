# Anti-Regression Engineering Invariants

Read before any edit. Mirror verbatim to `.agent/rules/anti-regression.md`. Budget: `<= 110` lines, `<= 30` words/bullet.

## [SEC-HTTP] Local API, HTTP Clients, & SSE
- **Pre-Auth Split:** NEVER read body or send `100 Continue` before header validation -> ALWAYS run `read_http_headers` + framing/`Host`/`Origin`/Bearer/route/method/`Content-Type` guards before `read_http_body`.
- **RFC 9112 Framing:** NEVER accept duplicate `Content-Length`/`Transfer-Encoding`/`Content-Type`, bad TE, `CL`+`TE`, pre-`:` space, or bare CR/LF -> ALWAYS reject `400`/`415` via `header_values`.
- **O(N) Chunked Decode:** NEVER rescan offset `0` or retain consumed chunks -> ALWAYS cap lines `<=1024 B`, wire `<=MAX_BODY_BYTES+64 KiB`, scan incrementally, `drain(..)` immediately.
- **Localhost Defense:** NEVER default `enable_cors = true`, ignore `Host`/`Origin`, or allow non-JSON `/v1/chat/completions` -> ALWAYS default `false`, loopback `Host`/`Origin` (`403`), single `application/json` (`415`).
- **Auth & `/health`:** NEVER early-return compare Bearer tokens or set `ACAO: *` on `/health` with auth -> ALWAYS constant-time XOR 32-byte SHA-256 digests and omit `/health` CORS.
- **Socket Bounds:** NEVER spawn unbounded tasks, tight-loop `accept()`, omit timeouts, or drop `503` unread -> ALWAYS `Semaphore(64)`, `50 ms` backoff, `30 s` write timeout, `shutdown()`+drain `503`.
- **Proxy Allowlist:** NEVER forward raw JSON to `llama-server` -> ALWAYS allowlist OpenAI fields, strip `slot_id`/`grammar`/`n_predict`/`cache_prompt`, bound `max_tokens` (`1..=1_048_576`), `n` (`1..=8`), `response_format.type` (`text`/`json_object`/`json_schema`).
- **Stream & UTF-8 Bounds:** NEVER call unbounded `resp.bytes()`/`text()`, leave SSE `data_lines` uncapped, or byte-slice `&str` -> ALWAYS cap `8/2 MiB`, `16 KiB` err, `4 MiB` SSE, match `as_bytes()`/`strip_*`.

## [SEC-FS] Archives, Symlinks, & Paths
- **Staged Extraction:** NEVER extract into live dirs, overwrite via `File::create`, path-chmod, or unlink open Windows files -> ALWAYS unique `create_dir`, `create_new`+`O_NOFOLLOW`, handle-chmod, drop-then-unlink, atomic swap.
- **Symlink Containment:** NEVER validate archive symlinks lexically alone -> ALWAYS reject symlink parents (`symlink_metadata`), refuse overwrites (incl. Windows copy-links), resolve component-wise + `canonicalize` inside `canonicalize(dest_dir)`.
- **Archive Budgets:** NEVER run unbounded `GzDecoder`/`io::copy`/link-copy/`read_to_string` -> ALWAYS wrap `GzDecoder` in `BudgetedReader`, enforce `4 GiB` extract, `1.5 GiB` download, `512` entries, `4096 B` symlink (`.take(4097)`).
- **Path Sanitization:** NEVER join untrusted names or skip `.part` symlink checks -> ALWAYS reject `/`, `\`, `:`, `..`, `.`, control chars, trailing `.`/space, Windows reserved (`CON`..`LPT9`), check `symlink_metadata`+`O_NOFOLLOW`.

## [SEC-SUPPLY] Supply Chain & CI Hardening
- **Engine SHA-256:** NEVER fetch `llama-server` from arbitrary URLs or unverified archives -> ALWAYS `https://` GitHub allowlist (`github.com`, `api.github.com`, `objects`/`release-assets.githubusercontent.com`) across redirects + streamed SHA-256 match `digest`.
- **LFS Digest Prefix:** NEVER drop `"sha256:"`-prefixed 71-char HF LFS OIDs -> ALWAYS strip optional `"sha256:"` before 64-hex validation for deterministic GGUF SHA-256 checks.
- **Pinned Tools & Perms:** NEVER fetch floating tags (`continuous`) unverified or omit `permissions:` -> ALWAYS pin tags, `--proto '=https' --tlsv1.2` to `mktemp`, `sha256sum -c` pre-`chmod`/run, `permissions: contents: read`.
- **[CI-PINNED-SHAS]:** NEVER reference GitHub Actions via mutable tags (`@v4`, `@v2`, `@stable`) -> ALWAYS pin exact dereferenced 40-char commit SHA (`<owner>/<repo>@<40-char-sha> # <tag>`).
- **[WIN-PORTABLE-AND-NSIS]:** NEVER ship dynamic `VCRUNTIME140`, console-flashing Windows builds, or unverified installers -> ALWAYS enforce `+crt-static`, `windows_subsystem = "windows"`, `AttachConsole`, `CREATE_NO_WINDOW`, deterministic `yali.ico`, and single-compile portable+NSIS `makensis` outputs.

## [SEC-SECRET] Secrets, Permissions, & Isolation
- **Private Data Perms:** NEVER leave `yali.db`, `-wal`/`-shm`, runtime, or exports group/world-readable -> ALWAYS `0700` dirs (`O_DIRECTORY|O_NOFOLLOW` `fchmod`), `0600`+`O_NOFOLLOW` files pre/post open, `PRAGMA secure_delete = ON`, `.validate()`, safe filenames.
- **Engine Auth:** NEVER run `llama-server` unauthenticated, pass `LLAMA_API_KEY` on CLI, or probe `/health` first -> ALWAYS env CSPRNG key, probe `/props` wrong (`401`) then real (`200`)+`/health` (`200`).
- **Env Scrub & Logs:** NEVER inherit parent secrets, log stderr in `/tmp`, or trust `LD_LIBRARY_PATH` -> ALWAYS scrub `HF_TOKEN`/`OPENAI_API_KEY`/`ANTHROPIC_API_KEY`/`AWS_SECRET_ACCESS_KEY`/`GITHUB_TOKEN`/`SSH_AUTH_SOCK` (`LLAMA_API_KEY` on `--version`), `0600`+`create_new`+`O_NOFOLLOW` logs (`End(-8192)`), user-owned non-g/w-writable libs.
- **Scoped Creds & Debug:** NEVER leak keys across origins/non-loopback `http://`, derive `Debug` on secrets, or trust Hub `raw.author` -> ALWAYS exact origin+TLS scope, redacted `Debug`, `repo_id`-derived `author`/`is_verified`.
- **Input & Attachment Bounds:** NEVER allow control chars in `.desktop`/links or unbounded reads/PDF inflates -> ALWAYS reject `is_control`+escape, cap `MAX_CONTEXT_LENGTH` (`262_144`), `MAX_ATTACHMENTS_PER_TURN` (`8`), `O_NOFOLLOW`+`.take(limit+1)`+magic/PDF caps.
- **[SEC-DECOMPRESS-BUDGET]:** NEVER omit rejected/overflowed bytes or skipped streams from PDF budgets, or substring-match `/Fl` without delimiters -> ALWAYS debit every attempted byte/stream (`remaining+1`) and require PDF delimiters after `/Fl`/`/FlateDecode`.
- **[SNIPPET-CONTRACT-SHELL]:** NEVER emit unserved routes (`ANTHROPIC_BASE_URL`) or unquoted `$`/`` ` `` in shell snippets -> ALWAYS advertise live OpenAI endpoints only, strip `$`/`` ` ``, and POSIX single-quote shell values.
- **[CLI-STDERR-HEADLESS]:** NEVER init `iced`/Wayland before parsing `--help`/`--version` or log `tracing` to `stdout` -> ALWAYS handle `-h`/`-V`/bad flags (`exit 0`/`2`) pre-GUI and write logs to `stderr`.

## [PROC-LIFECYCLE] Subprocesses, VRAM, & Leases
- **Zero Orphan VRAM:** NEVER rely only on `Drop`/GUI close, un-enabled `notified()`, or `PDEATHSIG` on `spawn_blocking` -> ALWAYS pin+`.enable()` `notified()` pre-`ShutdownForExit`, reap unpromoted in `Drop`, `PR_SET_PDEATHSIG(SIGTERM)`+`getppid()` on Tokio worker (`eject_model_on_exit`).
- **Warm Lease & [PID-REUSE-GUARD]:** NEVER spawn duplicate engines or signal PIDs on UID alone -> ALWAYS `0600` `warm-engine.json` `(pid,port,spec,llama_api_key,expected_exe_name)`, verify `/proc/<pid>/cmdline` basename (`comm` fallback), clean stale leases/stderr, stop prior.
- **Leases & Eject:** NEVER kill live streams mid-flight, kill on `500 ms` blip, rebuild manager on remote edits, or outrace `shutdown()` -> ALWAYS `RwLock` leases+boot gate, `shutdown_pending`/`shutdown_epoch`/`BootTokenGuard`, shared `LlamaServerManager`.
- **Unified `ctx_size` & [ENGINE-SPEC-PARITY]:** NEVER mismatch `ctx_size` or `LlamaLaunchSpec` knobs (`flash_attention`/`kv_cache_quant`) across surfaces or leak wakers -> ALWAYS sync identical specs across Startup Warm-Load, Chat UI, and `LocalApiServer`, and reuse `None` wakers.

## [ASYNC-IO] Executor & Probe Hygiene
- **Non-Blocking I/O:** NEVER run sync `std::fs`, large base64, or unbounded `nvidia-smi` inside `async fn` -> ALWAYS `tokio::fs`/`spawn_blocking` and `3 s` timeout + bounded stdout + kill on `nvidia-smi`.

## [GGUF-MODALITY] Projectors, Non-Chat, & Vision
- **`mmproj` Discrimination:** NEVER register standalone `mmproj` (`general.type=="mmproj"`/`architecture=="clip"`) as chat or assume Vision -> ALWAYS reject standalone, inspect `clip.has_vision_encoder`/`has_audio_encoder`/`projector_type`, auto-pair matching stem (or sole) + `has_vision_encoder`.
- **Non-Chat & Gemma-3:** NEVER tag ASR/embed/rerank (`*-asr-*`/`whisper`/`*embed*`/`bge-*`/`*rerank*`) or `gemma-3-1b`/`270m` as Vision/Reasoning -> ALWAYS filter `pipeline_tag`/tags/repo/arch, exclude Hub browse, chat `"qwen3"` reasoning, Gemma-3 Vision `4b`/`12b`/`27b`/`gemma3:latest`.
- **Decoupled Vision:** NEVER force `supports_vision`/`is_vision_capable()` true from `mmproj_path.is_some()` or send images without Vision -> ALWAYS require `supports_vision && mmproj_path.is_some()` locally and reject images pre-dispatch.

## [VRAM-PLANNER] GGUF Integrity & Offload
- **Full Offload & GPU:** NEVER cap full-fit at `block_count` or sum dGPU+iGPU VRAM -> ALWAYS offload `block_count + 1` (`--n-gpu-layers 999` full fit) and budget against `primary_free_vram_bytes()`.
- **GQA KV & `mmproj`:** NEVER ignore KV dims, quantize V-cache without Flash Attention, or omit `mmproj`+`192 MiB` -> ALWAYS read GQA dims, scale `Q8_0`/`Q4_0` KV with auto `--flash-attn on`, add `mmproj_vram_overhead`.
- **GGUF Integrity & Shards:** NEVER accept truncated tensor tables or size multi-shard GGUFs from shard 1 -> ALWAYS validate aligned tensor offsets/sizes against file size and sum `*-NNNNN-of-MMMMM.gguf` shards.

## [WIRE-PARAMS] Sampling & Thinking Fidelity
- **Sampling & Ollama:** NEVER drop `min_p==0.0` or send Ollama `options` to `/v1/chat/completions` -> ALWAYS emit explicit `min_p` for `LlamaServerLocal` and target Ollama `/api/chat` (unless `/v1`) with full `options`.
- **Thinking Suppression:** NEVER emit `ReasoningDelta` from `reasoning_content`/`reasoning`/`thinking` or `<think>` when `thinking_enabled == false` -> ALWAYS gate native reasoning in `SseParser` on `self.thinking_enabled` alongside `ThinkTagSplitter`.

## [STORAGE] Upsert, Fallback, & Vietnamese Search
- **[SQLITE-UPSERT]:** NEVER use bare `INSERT INTO messages` in `append_message` -> ALWAYS `INSERT ... ON CONFLICT(id) DO UPDATE SET ... WHERE messages.conversation_id = excluded.conversation_id` for atomic FTS5 sync without hijacking.
- **[STORAGE-NO-SILENT-FALLBACK]:** NEVER silently fall back from `SqliteRepository::connect` to `open_in_memory()` -> ALWAYS `tracing::error!`, set `BootstrapSnapshot::storage_warning`, and show error Toast + persistent memory-only banner.
- **[SEARCH-VN-UNICODE] Shadow Cols:** NEVER rely on ASCII `LOWER()` for Vietnamese/Unicode -> ALWAYS normalize shadow cols (`title_search`/`system_prompt_search`/`content_search`/`reasoning_search`) + queries (Unicode lower, strip combining marks, `đ->d`), FTS5 `unicode61 remove_diacritics 2`.
- **[SEARCH-VN-UNICODE] Query Safety:** NEVER interpolate raw queries into FTS5 `MATCH` or omit `UNINDEXED` cols in `bm25()` -> ALWAYS quote alphanumeric `"{tok}"*`, pass `0.0` weight for `UNINDEXED` cols, and fall back to parameterized `INSTR`.
- **[TREE-BRANCHING]:** NEVER delete/truncate messages on Regenerate/Edit or render raw `messages` -> ALWAYS append siblings under `parent_id`, update `active_leaf_id`, render/export `active_branch()`, and backfill linear parents transactionally.

## [DOWNLOAD-STATE] Queue, ETag/416, & Hub Sync
- **Restart & Duplicates:** NEVER leave `Queued` unspawned on restart or allow duplicate `(repo_id, quant/filename)` -> ALWAYS set `Queued|Downloading|Verifying` to `Paused` in `restore_persisted`, reject duplicates in `HubState` + `DownloadManager::enqueue`.
- **ETag & `416`:** NEVER resume `.part` without `If-Range` on strong ETag or fail on `416` -> ALWAYS store ETag in `O_NOFOLLOW` `.part.etag`, send `If-Range`+`Range`, verify full-size `416`, else reset+retry once.
- **Hub Delete Sync:** NEVER retain `DownloadState::Completed` after `DeleteModel` -> ALWAYS clear matching completed downloads in UI, `DownloadManager`, and SQLite, and guard `"Use"` against installed models.

## [UI] Z-Order, Zero-Clone, & Shortcuts
- **[UI-ZORDER-STACK]:** NEVER crush chat with vertical drawers/toasts, omit `opaque`, or skip backdrop scroll -> ALWAYS Layer 0 `column![top_bar, main_pane]` in `stack!`, `opaque` overlays/`4s` toast, backdrop `.on_scroll`, `theme::studio_menu`, close downloads on Library.
- **[UI-ZERO-VIEW-CLONE]:** NEVER clone messages/code in `view()`, call `composer_content.text()` or sort Hub per frame -> ALWAYS pass IDs/indices (`CopyMessage`/`CopyCode`) and cache composer metrics and Hub groupings.
- **Streaming & `<think>`:** NEVER drop coalesced counts or re-highlight open fences per token -> ALWAYS coalesce `~14 ms` with `delta_count`, defer large open-fence parses, cap `<think>` `220px` `scrollable` auto-collapsing on answer.
- **[UI-SHORTCUT-SLIDER] Keys:** NEVER fire `Ctrl+<Key>` with `alt()` (`AltGr`), run chat shortcuts outside Chat, or keep focus behind overlays -> ALWAYS ignore `alt()`, scope `Ctrl+B/I/L/R` to Chat, unfocus overlays, `Esc` priority (switcher->downloads->confirm->edit->toast->stream).
- **Sliders & State:** NEVER save sliders per tick, drop via `try_send`, or show draft as live -> ALWAYS `.on_release(...)` unbounded cmd, multiline `text_editor`, two-click confirms, live `ApiServerStatus`+restart hint.
