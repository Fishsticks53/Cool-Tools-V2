# ADR-002: Native Windows application in Rust with Slint

## Status
Accepted for the fresh rebuild in Cool-Tools-V2 (2026-12-19). Originally proposed 2026-12-15.

Update 2026-12-19: the rebuild happens in a new repository. The old Python/React app in the CoolTools repository remains the behavioural reference; point 7 below now refers to that repository. See `DECISIONS.md` for the editor, number and dialog decisions.

## Context
V1–V4 are a local web app: a FastAPI backend on `127.0.0.1:8765` and a React frontend on `127.0.0.1:5174`. The owner wants a production-grade, installable, native Windows application written in Rust, not a web app or PWA. Some tools do not work as intended and several need redesign. The home intro animation is not wanted.

## Decision
1. **Language and shape:** a single Rust process; no HTTP server, no WebView, no localhost port.
2. **UI toolkit:** Slint (declarative, native rendering). Chosen over egui (weaker polish and accessibility), iced (thinner widget set) and Tauri (web UI inside a WebView).
3. **Workspace:** `core`, `platform`, one crate per tool, and `app`. Tool crates do not depend on each other; Windows APIs sit behind traits in `platform` so logic is testable on Linux.
4. **Tools:** seven. WorkspacePilot is removed. AgentSync and SyncPilot are redesigned. MarkItDown uses native converters first; an optional sidecar is deferred.
5. **Key Vault:** native Windows Hello and DPAPI replace WebAuthn; a one-time, non-destructive migration reads V4 vaults.
6. **Skills:** AgentSync installs skills by invoking the skills.sh CLI (`npx`), so Node.js is an optional prerequisite for that panel only.
7. **Migration strategy:** the Python/React app remains the reference implementation until each tool reaches parity, and its tests become the Rust test specification. Stages are signed off one at a time.
8. **Dependencies** are added only with explicit approval per stage.

## Consequences
- No browser, Python or Bun at runtime; single signed installer.
- The 14k lines of React UI are rewritten in Slint; heavy widgets (editor, diff, table) must be built.
- Windows-only code cannot be validated in the Linux build environment; Windows CI and manual testing are required.
- Reverses ADR-001's "local-first web application" application model and its FastAPI/React/Bun/uv stack. ADR-001's tool isolation, determinism and local-first rules remain.
- Slint license (verified from the 1.19.1 crate): `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`. Route chosen: Royalty-free 2.0, which needs an `AboutSlint` About screen, no embedded use, and no exposure of Slint APIs. Owner confirms against Slint's current terms before public release.
- The skills.sh CLI behavior is unverified and must be confirmed before release.
