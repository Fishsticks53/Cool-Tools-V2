# Delivery stages

Each stage ends with passing tests (`cargo fmt`, `clippy -D warnings`,
`cargo test`) on Linux and Windows CI, and a commit pushed to the working
branch.

| Stage | Scope | Status |
|---|---|---|
| 0 | Workspace, core (errors, storage, paths), platform (dialogs, clipboard, clock), app shell (sidebar, Home, Settings with About), themes, CI | Done (2026-12-19) |
| 1 | JSONLab: lossless parser, transforms, RFC 6901, JSONPath, YAML/TOML, diff, generators; hybrid editor, virtualised viewer, result tables | Done (2026-12-19) |
| 2 | CodePack: scan with directory pruning, nested .gitignore/.llmignore, secret and binary checks, bundles, deterministic ZIP, progress and cancel | Done (2026-12-19) |
| 3a | AgentSync instructions: user and project scope, global text plus per-agent layers, presets (starters, save, delete, import, export), diff review, drift detection, all-or-nothing apply with byte-exact rollback | Done (2026-12-19) |
| 3b | AgentSync skills browser (skills.sh through `npx skills`) | Waiting: needs the CLI's behaviour confirmed, and it downloads and runs third-party code |
| 3c | SyncPilot: discover and clone, fetch plus fast-forward only with plain-language skip reasons, commands through `cmd /d /s /c` in a clean environment, per-repo queue and lock, schedules with missed-run catch-up, run history with step logs | Done (2026-12-19); tray, toast notifications and start at login move to stage 7 |
| 4 | PortPilot: TCP/UDP sockets with owner, scope and project, Docker links, field-by-field process details, loopback-only probe, End process and End process tree with identity checks, port check and favourites | Done (2026-12-21) |
| 5 | Key Vault: AES-256-GCM per secret, DPAPI-wrapped master key, Windows Hello unlock, session limits and lock with Windows, reveal for 10 s, copy kept out of clipboard history and cleared after 30 s (ADR-003) | Done (2026-12-21), except V4 migration (needs a SQLite reader crate) and the security review before release |
| 6 | MarkItDown: native converters for Word, Excel, PowerPoint, PDF (text layer), HTML, CSV/TSV, JSON, XML and text; typed failures; two workers with cancel; collision-safe outputs inside the outputs folder; Supported formats panel | Done (2026-12-21), except the optional MCP server (FR-MD-007, its ADR is still open) |
| 7 | Hardening: single instance, tray, installer, signing, accessibility pass | In progress: single instance, tray icon and menu, close question, start at sign-in and SyncPilot batch notices done (2026-12-21); per-user MSI installer built and tested on GitHub Actions (WiX 5.0.2); signing waits on a certificate |

## Verified so far

- PortPilot's socket and process reading is tested against the real operating system on Linux and Windows CI: a listener and a UDP socket opened by the test show up with the test's PID, the test process's program, command line, working folder, start time and memory read back correctly, and a real child process is refused when its start time doesn't match and ended when it does.

- CodePack's `manifest.json` no longer records the time it was made, so the same project gives a byte-identical ZIP (BR-CP-001); the Git commit identifies the snapshot. `git status` runs with `GIT_OPTIONAL_LOCKS=0` so the scanned project's index is never refreshed.
- SyncPilot's update is tested against real Git repositories (a bare remote, an upstream copy and a local clone): up to date, fast-forward with commands, a failing command skipping the rest, and skips for uncommitted changes, local commits, another branch and detached HEAD. The local files are never changed when a repository is skipped.
- Linux: all unit tests, clippy for Linux and `x86_64-pc-windows-gnu`, headless screenshots of Home, JSONLab (small, large, error, query, diff), Settings in dark and light.
- Key Vault encryption is checked against the published AES-256-GCM test vectors (McGrew and Viega cases 13 and 14); DPAPI round-trip and tamper rejection run on Windows CI.
- Not yet verified on a real Windows machine: the Windows Hello prompt and the workstation-lock check, the window itself, file dialogs, clipboard, fonts, IME input in the editor, keystroke speed at 32 KB on the GPU renderer, SyncPilot's `cmd /d /s /c` quoting with real command lines, and Open terminal (Windows Terminal, falling back to Command Prompt).
