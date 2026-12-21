# Third-party software

Direct dependencies of Cool Tools and their licenses (read from each crate's
`Cargo.toml`). Their own dependencies are listed by `cargo tree`.

| Crate | Version | License | Used for |
|---|---|---|---|
| slint | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 (Cool Tools uses Royalty-free 2.0; the About screen shows `AboutSlint`) | UI |
| serde | 1.0.230 | MIT OR Apache-2.0 | settings |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | settings files |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | error types |
| windows | 0.101.0 | MIT OR Apache-2.0 | Windows dialogs, clipboard, clock, sockets and processes, DPAPI, Windows Hello |
| yaml-rust2 | 0.13.2 | MIT OR Apache-2.0 | JSONLab YAML conversion |
| toml | 1.2.3 | MIT OR Apache-2.0 | JSONLab TOML conversion |
| ignore | 0.4.35 | Unlicense OR MIT | CodePack .gitignore/.llmignore matching |
| regex | 1.13.2 | MIT OR Apache-2.0 | CodePack credential patterns |
| zip | 9.9.0 (deflate only) | MIT | CodePack ZIP output |
| aes-gcm | 0.11.1 (no getrandom) | Apache-2.0 OR MIT | Key Vault encryption |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | Key Vault: wiping keys and values from memory |
| quick-xml | 0.43.0 | MIT | MarkItDown: reading Word, Excel, PowerPoint and XML files |
| pdf-extract | 0.12.1 | MIT | MarkItDown: PDF text |
| tempfile | 3.27.0 | MIT OR Apache-2.0 | tests only |

Build tools (not shipped inside the app):

| Tool | Version | License | Used for |
|---|---|---|---|
| WiX Toolset | 5.0.2 | MS-RL | Building the MSI installer on GitHub Actions. Pinned below version 6, which adds the Open Source Maintenance Fee terms for revenue-generating products. |
