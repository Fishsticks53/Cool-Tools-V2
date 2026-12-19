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
| SyncPilot | **Working** (while the app is open): find or clone repositories, fetch then fast-forward only (anything with local changes, local commits or another branch is skipped and left alone), run after-update commands in order, daily or every-N-hours schedules with catch-up for runs missed while the app was closed, last 20 runs with step logs. Tray, notifications and start at login come with hardening |
| PortPilot, Key Vault, MarkItDown | Planned (see `docs/implementation/STAGES.md`) |

## Layout

```
crates/core       typed errors, atomic JSON storage, path containment
crates/platform   Windows APIs (file/folder dialogs, clipboard, clock); all unsafe code lives here
crates/jsonlab    JSONLab logic (pure Rust, no UI)
crates/codepack   CodePack logic: scan, ignore rules, secret checks, bundles, ZIP
crates/agentsync  AgentSync logic: agent file paths, managed block, plan, apply with rollback, presets
crates/syncpilot  SyncPilot logic: discovery, schedules, fast-forward-only update, commands, clone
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

Every push to a branch builds `cooltools.exe` on GitHub Actions; download it
from the run's **Artifacts** section.

## Key decisions

See `docs/decisions/DECISIONS.md`. In short: Rust + Slint, exact JSON
numbers, direct Windows calls for file dialogs, a fixed list of approved
crates, and a hybrid editor (editable up to 32 KB, a fast viewer above that
with every action still available).
