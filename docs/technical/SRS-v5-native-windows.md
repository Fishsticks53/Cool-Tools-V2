# Cool Tools V5 — Software Requirements Specification (SRS)

| | |
|---|---|
| Status | **Draft for approval** |
| Prepared | 2026-12-15 |
| Traces to | `docs/business/BRD-v5-native-windows.md` |
| Reference implementation | Python/FastAPI backend and React frontend in this repository (kept until parity) |

Items marked **[unverified]** have not been tested; they depend on Windows or on third-party behavior that could not be checked in the Linux build environment.

## 1. Architecture

### 1.1 Overview
A single Rust process. The Slint UI calls tool logic in-process. There is no HTTP layer, no IPC server and no WebView.

```
┌────────────────────────── cooltools.exe ──────────────────────────┐
│  app (Slint UI, view-models, tray, notifications, scheduler host) │
│        │ typed calls + async events (channels)                     │
│  ┌─────▼──────────────────────────────────────────────────────┐   │
│  │ tool crates: codepack  agentsync  jsonlab  keyvault        │   │
│  │              portpilot markitdown syncpilot                │   │
│  └─────┬──────────────────────────────────────────────────────┘   │
│  core (storage, locks, paths, errors, logging, process runner)     │
│  platform (Windows: DPAPI, Hello, folder picker, clipboard,        │
│            process/ports, toast, autostart)                        │
└────────────────────────────────────────────────────────────────────┘
```

### 1.2 Workspace layout (proposed)
```
Cargo.toml                    (workspace)
crates/core/                  storage, locks, paths, errors, logging, runner
crates/platform/              Windows-specific APIs behind traits
crates/codepack/ agentsync/ jsonlab/ keyvault/ portpilot/ markitdown/ syncpilot/
crates/app/                   Slint UI (.slint files), view-models, tray, main
installer/                    MSI/MSIX definition, signing scripts
```
Rules: tool crates never depend on each other. Shared code lives in `core` or `platform` only. Tool crates expose pure, testable APIs with no UI types. `platform` traits have in-memory fakes so tool logic is testable on Linux. (Carries forward ADR-001's tool isolation.)

### 1.3 Concurrency
`tokio` runtime on worker threads; the Slint event loop owns the UI thread. Long operations (scan, fetch, convert, clone) run as cancellable tasks and report progress through channels; UI updates are marshalled with Slint's `invoke_from_event_loop`. A keyed lock (per repo, per project, per vault) serialises conflicting operations.

### 1.4 Data locations
Per-user, under `%LOCALAPPDATA%\CoolTools\` (settings, vault, logs, staging) and a user-chosen outputs folder, default `Documents\CoolTools\outputs`. Portable-mode override via a config flag. All JSON is written atomically (temp file, flush, replace) with a corruption backup on parse failure.

## 2. Cross-cutting requirements

### 2.1 Functional
| ID | Requirement |
|---|---|
| FR-X-001 | A tool registry in `app` lists the seven tools; adding a tool needs no dynamic plugin loading |
| FR-X-002 | Every fallible operation returns a typed error with a stable code and a human message; the UI never shows raw error debug text |
| FR-X-003 | Folder selection uses the Windows `IFileOpenDialog` (pick-folders mode) and honours cancel without clearing state |
| FR-X-004 | Settings page: outputs folder, start at login, theme (dark default, system option), data folder, open logs, About/licenses |
| FR-X-005 | First run imports V4 settings from a user-selected `workspace\settings` folder, read-only |
| FR-X-006 | Single-instance: launching again focuses the existing window |
| FR-X-007 | About screen (Settings > About, reachable from the top-level menu) shows the Slint `AboutSlint` widget, the app version and the third-party license list; required by the Slint Royalty-free 2.0 license |

### 2.2 Non-functional
| ID | Requirement |
|---|---|
| NFR-001 | Cold start to interactive window ≤ 1.5 s on a mid-range laptop (target) |
| NFR-002 | UI thread never blocks > 50 ms on I/O; all disk, process and network work is off-thread |
| NFR-003 | No telemetry; the only network use is user-triggered (git fetch/clone, skills.sh, optional MCP on loopback) |
| NFR-004 | Memory: idle ≤ 150 MB (target) |
| NFR-005 | `unsafe` is confined to `platform` and wrapped in safe functions; every `unsafe` block carries a safety comment |
| NFR-006 | Logs never contain secret values, file contents, or credentials; rotation capped (for example 5 × 2 MB) |
| NFR-007 | Dependencies pinned via `Cargo.lock`; `cargo deny`/`audit` clean before release; each new crate approved |
| NFR-008 | Accessible: keyboard operable, focus visible, screen-reader names (Slint accessibility properties), contrast ≥ 4.5:1 text, supports 100–200% DPI |
| NFR-009 | Tests: unit tests ported from the 76 backend test files plus Windows integration tests; CI runs `cargo fmt`, `clippy -D warnings`, `cargo test` on Linux and Windows |
| NFR-010 | Installer is per-user, code-signed, supports silent install |

## 3. Tool specifications

### 3.1 CodePack
- **FR-CP-001** Inspect: given a root, produce counts, included/omitted classification and estimated size without writing anything.
- **FR-CP-002** Ignore rules: `.gitignore` and `.llmignore` semantics (use the `ignore` crate behavior; confirm parity with `pathspec` on the existing test cases).
- **FR-CP-003** Skip symlinks, binaries (content sniff), oversized files, and files matching secret patterns; scan the full eligible file, not a prefix.
- **FR-CP-004** Emit ZIP with `route.md`, `bundle_NNN.md`, `manifest.json` (including `snapshot` and `git` blocks from read-only `git rev-parse`/`git status --porcelain`), `omitted.md`. Fixed entry order and timestamps so output is deterministic.
- **FR-CP-005** Never write inside the scanned project; output path containment check against the outputs folder.
- **FR-CP-006** Progress and cancellation for large trees.
- **FR-CP-007** Traversal prunes ignored directories before descending (the V4 implementation enumerated ~22k files to ignore ~22k in this repo). Omission reporting for pruned directories is a single summary record per directory, not one per file.

### 3.2 AgentSync
**Data model**
```
Scope        = User | Project(path)
AgentId      = Claude | Codex | Antigravity
InstructionSet { global: String, per_agent: Map<AgentId, AgentLayer> }
AgentLayer   { mode: Inherit | Append | Replace, text: String }
Preset       { id, name, description, builtin: bool, global, per_agent }
```
Effective text per agent: `Inherit` = global; `Append` = global + separator + text; `Replace` = text.

| ID | Requirement |
|---|---|
| FR-AS-001 | On open (and on scope change), read each agent's file for the selected scope and show it as "current on disk", with managed-block markers distinguishing app-managed text from hand-written text |
| FR-AS-002 | Edit global and per-agent layers; a live preview shows the effective text per agent |
| FR-AS-003 | Apply target: all agents or a chosen subset. Non-selected agents' files must not be opened for write |
| FR-AS-004 | Plan step builds a diff per agent and classifies state: `create`, `update_safe`, `unchanged`, `missing_managed`, `drift_target_only`, `drift_both`, `conflict` (retain the 7 existing states). The user must confirm before write |
| FR-AS-005 | Write step is transactional: temp file per target, flush, replace; on any failure restore all touched files byte-for-byte |
| FR-AS-006 | Presets stored as JSON; CRUD, apply (all or subset), export/import with schema version and validation; built-in presets are read-only but duplicable |
| FR-AS-007 | Output is deterministic for a given state (stable ordering and line endings; preserve the target file's existing line-ending style) |
| FR-AS-008 | Agent adapters isolate path and format differences (CLAUDE.md, AGENTS.md, `.agents/agents.md` and user-level equivalents) **[verify exact user-level paths per agent before implementing]** |

**Skills (via skills.sh CLI)**
| ID | Requirement |
|---|---|
| FR-AS-020 | Detect Node.js and `npx`; if missing, show install guidance and disable only the skills panel. Never return an empty result for a failure: every CLI failure (not found, timeout, non-zero exit, unparsable output) surfaces a typed error to the UI (V4 returned an empty list) |
| FR-AS-021 | Search/browse through the skills.sh CLI/catalog behind a `SkillSource` adapter; results cached with a TTL; offline shows cached results **[unverified: current CLI commands and output format]** |
| FR-AS-022 | Preview shows source repository, description and the skill's text before install |
| FR-AS-023 | Install runs the CLI as a child process with a fixed argument vector (no shell string), a clean environment, a timeout, and streamed output in the UI; target agents are explicit |
| FR-AS-024 | List installed skills per agent, with remove/disable |
| FR-AS-025 | Skill scripts are never executed by the app implicitly. Any "run" action requires per-action confirmation showing the exact command and working directory |
| FR-AS-026 | Inputs from the catalog (names, URLs, text) are treated as untrusted: validated, length-limited, and rendered as plain text |

### 3.3 JSONLab
Pure-Rust port of the TypeScript logic, with the existing `*.test.ts` cases converted to Rust tests as the specification.
- **FR-JL-001** Parse with exact line/column/position and a caret snippet (use a parser that reports positions; preserve key order and big numbers losslessly using `serde_json` with `preserve_order` and `arbitrary_precision` features **[confirm feature behavior]**).
- **FR-JL-002** Transforms: pretty (2 spaces, trailing newline), minify, recursive key sort, strip nulls from objects only.
- **FR-JL-003** RFC 6901 flatten/unflatten with `~0`/`~1` escaping and explicit conflict errors.
- **FR-JL-004** JSONPath engine written without dynamic evaluation: `$`, `.key`, `['key']`, `.*`, `[n]`, negative index, slices, `..key`. No filter-expression evaluation unless specified later.
- **FR-JL-005** YAML⇄JSON and TOML⇄JSON; reject YAML anchors, aliases and custom tags, TOML null/date-time, and non-table TOML roots.
- **FR-JL-006** Structural diff by JSON pointer: added, removed, changed.
- **FR-JL-007** TypeScript and Pydantic generators; output must match the existing generator test expectations.
- **FR-JL-008** Editor widget: monospace, line numbers, error marker, undo/redo, search, large-document virtualisation (target 5 MB without freezing).

### 3.4 API Key Vault
**Storage**: a versioned file format (not required to match V4; V4 data comes in through the migration tool). Metadata and ciphertext only; no plaintext.

| ID | Requirement |
|---|---|
| FR-KV-001 | Generate a 256-bit master key from the OS CSPRNG; store it wrapped by DPAPI (`CryptProtectData`, current-user scope, UI forbidden) |
| FR-KV-002 | Encrypt each secret with AES-256-GCM, a fresh 96-bit random nonce, and AAD = secret id ‖ version ‖ service. Renaming the service re-encrypts |
| FR-KV-003 | Unlock requires Windows Hello user verification through the Windows `UserConsentVerifier` (or `KeyCredentialManager`) API **[unverified; choose the API in a spike, document the decision in an ADR]** |
| FR-KV-004 | In-memory key and decrypted values use zeroizing buffers; the key is dropped on lock |
| FR-KV-005 | Session limits: 600 s idle, 1800 s hard, lock on exit and on workstation lock |
| FR-KV-006 | Reveal returns plaintext to the UI only on explicit action; the UI clears it after 10 s or on navigation |
| FR-KV-007 | Clipboard copy via Win32 clipboard APIs with the "exclude from history / cloud" format flags; a 30 s timer clears only if the contents still equal the copied value |
| FR-KV-008 | No secret value in logs, panics, error messages, debug output or crash dumps (custom `Debug` that redacts) |
| FR-KV-009 | Migration tool: reads a V4 vault and its DPAPI key (same Windows user), re-encrypts into the V5 format, verifies each secret by decrypt-compare, never modifies V4 files |
| FR-KV-010 | Security review and test vectors required before release (Stage 4 gate) |

### 3.5 PortPilot
| ID | Requirement |
|---|---|
| FR-PP-001 | Enumerate TCP/UDP sockets (IPv4/IPv6) with state, address scope (`loopback`, `lan`, `wildcard`, `other`) using the Windows IP Helper tables or an approved crate **[choose in a spike]** |
| FR-PP-002 | Process details: exe, command line, cwd, user, creation time, uptime, CPU, RSS, threads, children. Each field reports `ok` / `denied` / `unavailable` individually |
| FR-PP-003 | Project attribution by walking up from cwd/exe to a marker (`.git`, `package.json`, `pyproject.toml`, `Cargo.toml`, `go.mod`, `pom.xml`, `build.gradle`); report the marker used; cache results |
| FR-PP-004 | Docker enrichment through `docker ps --format json` with a 3 s timeout and a fixed argument vector; absence of Docker is a normal state |
| FR-PP-005 | End process / End process tree: re-validate a fingerprint (PID, creation time, normalised exe path) immediately before termination; reject with `stale_process` on mismatch; tree is terminated children-first |
| FR-PP-006 | Loopback probe: resolve and verify the target is `127.0.0.0/8`, `::1` or `localhost` **after** DNS resolution; bounded timeout and redirect policy; report status, latency, selected headers |
| FR-PP-007 | Port-conflict checker, favorites, manual and optional auto refresh that preserves selection |
| FR-PP-008 | Never display environment-variable values; never auto-elevate; degrade to `partial` when not admin |
| FR-PP-009 | A managed-process runner in `core` (ring-buffered logs, clean environment, timeout, tree kill) used by SyncPilot and MarkItDown MCP |

### 3.6 MarkItDown
| ID | Requirement |
|---|---|
| FR-MD-001 | Converter trait per format with a registry; each converter declares extensions, MIME and a fidelity note shown in the UI |
| FR-MD-002 | Native converters: DOCX (headings, lists, tables, links, images referenced), XLSX (sheets to tables), PPTX (slides and notes), HTML, CSV, JSON, XML, TXT; PDF text extraction (no OCR) |
| FR-MD-003 | Unsupported or encrypted/corrupt inputs fail that item with a typed reason; the batch continues |
| FR-MD-004 | Stage inputs under a UUID folder, never echo raw paths across layers beyond the UI, prune stale staging after a TTL (default 1 h) |
| FR-MD-005 | Outputs written atomically with collision-safe names inside the outputs folder; containment check rejects `..` and symlink escapes |
| FR-MD-006 | Bounded worker pool (default 2, max 4); per-item states `queued`, `converting`, `completed`, `failed`; cancel supported |
| FR-MD-007 | Optional MCP server: started by the user, bound to `127.0.0.1`, pre-flight port check, killed on exit. Implementation choice (native Rust MCP vs managed sidecar) deferred to an ADR **[open]** |
| FR-MD-008 | Reject `http`, `https`, `ftp`, `file`-URI-to-network and any non-local input |

### 3.7 SyncPilot
Data model:
```
Repo { id, name, root, remote, branch, commands: [Command], schedule, enabled }
Command { label, line, enabled, timeout_s }       // line is a single-line shell string
Schedule { mode: Off | Daily(time) | EveryNHours(n) }
Run { id, trigger, status, message, before, after, commits: [subject<=20], steps: [Step] }
```
| ID | Requirement |
|---|---|
| FR-SP-001 | Discover: recursive scan of a chosen folder (depth-limited, skipping `node_modules`, `.git` internals, build folders) for git roots; show name, branch, remote, and current state |
| FR-SP-002 | Suggest commands per repo from lockfiles and compose files (as in the V4 `suggest` logic): `bun/pnpm/yarn/npm install`, `uv sync` / `pip install -r`, and `docker compose up -d --build` last |
| FR-SP-003 | Clone by URL into a user-chosen folder. Validate the URL scheme (`https`, `ssh`); run `git` with `GIT_TERMINAL_PROMPT=0` and rely on Git Credential Manager; surface an auth failure with a plain-language hint |
| FR-SP-004 | Update algorithm: `git fetch --prune <remote>` (120 s); skip on detached HEAD, other branch checked out, dirty, ahead, diverged; up-to-date records and stops; else `git merge --ff-only`. Never stash, reset, rebase or force |
| FR-SP-005 | Run commands in order via the process runner; stop at first failure or timeout; mark the rest `skipped`; keep a 40-line tail per step |
| FR-SP-006 | Per-repo lock; a concurrent update returns `update_in_progress`; the scheduler skips locked repos |
| FR-SP-007 | Scheduler runs in the app process (tray-resident); on start, executes runs missed while the app was closed; **start at login** via the per-user Run registry key or Startup entry **[unverified]** |
| FR-SP-008 | Status mapping from internal result to plain-language message plus an action (`open_folder`, `open_terminal`, `retry`, `open_url`) |
| FR-SP-009 | Toast notification summarising a scheduled batch (updated / up-to-date / needs attention); clicking opens the relevant repo **[unverified on Windows]** |
| FR-SP-010 | Keep the last 20 runs per repo |
| FR-SP-011 | Command lines are not interpreted by the app. They are passed to `cmd /d /s /c` as a single argument with a clean environment plus approved location variables (`APPDATA`, `LOCALAPPDATA`, `PROGRAMDATA`, `DOCKER_*`) |

### 3.8 Removed: WorkspacePilot
FR-WP-001: delete the code, UI, data schema handling, wiki page and tests. Nothing else may reference it. Its settings file is left on disk and ignored.

## 4. Security requirements

| ID | Requirement |
|---|---|
| SEC-001 | Scanned or managed user files are never modified except by the explicit, confirmed AgentSync and SyncPilot actions |
| SEC-002 | All path inputs are canonicalised and checked for containment before use; symlink escapes rejected |
| SEC-003 | Child processes use argument vectors where possible; where a command line is user-authored (SyncPilot commands), it is stored and shown verbatim and never constructed from untrusted data |
| SEC-004 | Third-party content (skills, repo files, documents) is rendered as text only |
| SEC-005 | No elevation; reduced capability is reported, not worked around |
| SEC-006 | Release builds: overflow checks on, panics abort with a redacted log, `cargo audit` clean |
| SEC-007 | The Key Vault threat model from `wiki/tools/keyvault.md` is carried forward and revised for native Hello |

## 5. Verification matrix

| Area | Linux CI | Windows CI | Manual on Windows |
|---|---|---|---|
| Core, CodePack, JSONLab, AgentSync planner/sync, SyncPilot logic, MarkItDown converters | ✔ | ✔ | smoke |
| Key Vault crypto and format | ✔ (vectors) | ✔ | DPAPI, Hello, clipboard |
| PortPilot | fakes only | ✔ | real sockets, admin and non-admin |
| Tray, toast, autostart, folder picker, installer | – | ✔ build | full |
| UI layout and accessibility | screenshot tests | ✔ | screen reader, DPI |

## 6. Open technical decisions (to become ADRs)
1. Windows Hello API: `UserConsentVerifier` vs `KeyCredentialManager`.
2. Socket enumeration: direct IP Helper calls vs an existing crate.
3. MCP server: native vs sidecar.
4. Installer: MSI (WiX) vs MSIX; signing method.
5. Slint license route: Royalty-free 2.0 selected (see FR-X-007); final confirmation by the owner against Slint's current terms.
6. Git access: invoke the `git` CLI (matches current behavior and credentials) vs `gix`. Default: CLI.
