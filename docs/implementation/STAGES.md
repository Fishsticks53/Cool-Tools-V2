# Delivery stages

Each stage ends with passing tests (`cargo fmt`, `clippy -D warnings`,
`cargo test`) on Linux and Windows CI, and a commit pushed to the working
branch.

| Stage | Scope | Status |
|---|---|---|
| 0 | Workspace, core (errors, storage, paths), platform (dialogs, clipboard, clock), app shell (sidebar, Home, Settings with About), themes, CI | Done (2026-12-19) |
| 1 | JSONLab: lossless parser, transforms, RFC 6901, JSONPath, YAML/TOML, diff, generators; hybrid editor, virtualised viewer, result tables | Done (2026-12-19) |
| 2 | CodePack (uses the approved `ignore`, `zip`, `regex` crates) | Next |
| 3 | AgentSync and SyncPilot | Planned |
| 4 | PortPilot | Planned |
| 5 | Key Vault (security review gate) | Planned; needs crypto crates approved |
| 6 | MarkItDown | Planned; needs document-format crates approved |
| 7 | Hardening: single instance, tray, installer, signing, accessibility pass | Planned |

## Verified so far

- Linux: all unit tests, clippy for Linux and `x86_64-pc-windows-gnu`, headless screenshots of Home, JSONLab (small, large, error, query, diff), Settings in dark and light.
- Not yet verified on a real Windows machine: the window itself, file dialogs, clipboard, fonts, IME input in the editor, keystroke speed at 32 KB on the GPU renderer.
