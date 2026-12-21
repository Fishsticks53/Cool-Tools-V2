# Cool Tools

A native Windows desktop app with a shelf of small, local-first developer
utilities. Written in Rust with a [Slint](https://slint.dev) UI: one process,
no web server, no browser, no telemetry.

> **Open the app, pick one tool, finish the job in a few clicks, and trust
> that nothing leaves the machine.**

This repository is a fresh rebuild. The earlier web version (Python/FastAPI +
React) lives in the old `CoolTools` repository and is used only as a
reference for how features should behave; no code was carried over.

## Status

| Tool | State |
|---|---|
| JSONLab | **Working**: format, minify, sort keys, strip nulls, flatten/unflatten, YAML and TOML conversion, JSONPath query, structural diff, TypeScript and Pydantic generation |
| CodePack | **Working**: pick a folder, see what will be packed and what is left out (and why), create a deterministic ZIP of Markdown bundles in the outputs folder |
| AgentSync | **Working** (instructions): one global text plus a per-agent addition or replacement for Claude Code, Codex and Antigravity, at user or project level; presets; diff review; all-or-nothing writes that only touch a marked block. The skills browser is not built yet |
| SyncPilot | **Working**: find or clone repositories, fetch then fast-forward only (anything with local changes, local commits or another branch is skipped and left alone), run after-update commands in order, daily or every-N-hours schedules with catch-up for runs missed while the app was closed, last 20 runs with step logs. Keeps running in the tray, with a notice when a scheduled batch finishes |
| PortPilot | **Working**: listening ports with owner, project and Docker container, process details, loopback probe, end process or process tree with identity checks |
| Key Vault | **Working**: AES-256-GCM secrets under a DPAPI-protected key, Windows Hello unlock, clipboard kept out of history and cleared after 30 s |
| MarkItDown | **Working**: Word, Excel, PowerPoint, PDF text, HTML, CSV, JSON, XML and text to Markdown |

## Layout

```
crates/core       typed errors, atomic JSON storage, path containment
crates/platform   Windows APIs (file/folder dialogs, clipboard, clock); all unsafe code lives here
crates/jsonlab    JSONLab logic (pure Rust, no UI)
crates/codepack   CodePack logic: scan, ignore rules, secret checks, bundles, ZIP
crates/agentsync  AgentSync logic: agent file paths, managed block, plan, apply with rollback, presets
crates/syncpilot  SyncPilot logic: discovery, schedules, fast-forward-only update, commands, clone
crates/portpilot  PortPilot logic: sockets, processes, projects, Docker, probe, safe end
crates/keyvault   Key Vault: encryption, vault file, sessions
crates/markitdown MarkItDown converters
installer/        WiX source for the MSI
crates/app        the Slint window (cooltools.exe)
docs/             requirements (BRD, SRS), UI design, decisions
```

## Build and run

Requires Rust 1.88 or newer.

```bash
cargo run -p cooltools                 # open the app (Windows)
cargo test --workspace                 # all tests (Windows or Linux)
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release -p cooltools     # target/release/cooltools.exe
cargo run -p cooltools --example snapshot -- out/   # headless screenshots (PPM)
```

## Download

Each push to the `release` branch builds the installer and attaches it to a
GitHub Release, so you can download just the installer:
[CoolTools-x64.msi (newest release)](https://github.com/Fishsticks53/Cool-Tools-V2/releases/latest/download/CoolTools-x64.msi).
The release is named after the version in `Cargo.toml`; bump it for a new
release (pushing again with the same version replaces that release's file).

Every push to a branch also builds `cooltools.exe` and a per-user MSI installer
on GitHub Actions; download them from the run's **Artifacts** section. The
MSI installs to `%LOCALAPPDATA%\Programs\Cool Tools` without admin rights,
adds a Start menu shortcut and can install silently with
`msiexec /i CoolTools-<version>-x64.msi /qn`. It isn't signed yet, so
Windows SmartScreen will warn before the first install. Uninstalling keeps
your settings and vault in `%LOCALAPPDATA%\CoolTools`.

## Key decisions

See `docs/decisions/DECISIONS.md`. In short: Rust + Slint, exact JSON
numbers, direct Windows calls for file dialogs, a fixed list of approved
crates, and a hybrid editor (editable up to 32 KB, a fast viewer above that
with every action still available).
