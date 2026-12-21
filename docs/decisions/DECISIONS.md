# Owner decisions

Decisions made by the owner (Monish), recorded so later work does not have
to ask again. Newest first.

| Date | Decision | Notes |
|---|---|---|
| 2026-12-21 | **Installer: per-user MSI built with WiX.** | Owner picked MSI over MSIX and a portable ZIP. Built on GitHub Actions with WiX Toolset 5.0.2 (MS-RL). WiX 6 and later add the Open Source Maintenance Fee for products that make money; Cool Tools is personal, but 5.0.2 is pinned so no new terms apply. Unsigned until a signing certificate is chosen. |
| 2026-12-21 | **Approved crates for Key Vault and MarkItDown:** `aes-gcm` and `zeroize` (Key Vault), `quick-xml` and `pdf-extract` (MarkItDown). | Owner picked the recommended options. Not chosen: Windows-only CNG encryption for Key Vault; `calamine` and `htmd` for MarkItDown (old `.xls` and richer HTML conversion stay out). DPAPI, random numbers and Windows Hello go through the `windows` crate. |
| 2026-12-19 | **Start over in a fresh repository (Cool-Tools-V2).** No code is carried over from the old CoolTools repository. | The old repo is a reference for behaviour only. Its SRS, BRD, ADR-002, UI design and V4 diagnosis are copied into `docs/`. |
| 2026-12-19 | **Editor: option A (hybrid).** Documents up to about 32 KB open in the editable text box; bigger documents open in a virtualised read-only viewer. Format, Minify, Sort, Query, Convert and Diff work at any size because they run in Rust on the data. | Prototype (Linux, software renderer): the stock Slint text box costs about 0.64 ms per KB per keystroke (670 ms at 1 MB); a `ListView`-based viewer handled 5 MB at about 5 ms per frame and a table handled 100,000 rows. Option B (a custom editor with full editing at any size) can replace A later. |
| 2026-12-16 | **JSON numbers stay exact.** | Implemented with our own parser that keeps each number's literal text, so no `serde_json` `arbitrary_precision` feature is needed. |
| 2026-12-16 | **Folder picker: direct Windows calls** (`IFileOpenDialog`), no `rfd` crate. | Same approach for open/save dialogs and the clipboard. |
| 2026-12-16 | **Approved crates:** `ignore` 0.4.35, `zip` 9.9.0 (deflate only), `regex` 1.13.2, `yaml-rust2` 0.13.2, `toml` 1.2.3, plus `serde_json`'s `preserve_order` feature. | `ignore`, `zip` and `regex` are for CodePack and not used yet. Earlier foundation crates: `slint`, `serde`, `serde_json`, `thiserror`, `tempfile` (tests), `windows`. Anything else needs approval first. |
| 2026-12-15 | Rust single-process app with Slint UI; dark and light themes; Home is a launchpad; WorkspacePilot retired; ask on first window close (tray or quit). | See BRD §10 and ADR-002. |

## Still open

- Code-signing certificate source.
- Final confirmation of the Slint Royalty-free 2.0 license route before public release.
