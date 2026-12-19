# Cool Tools V5 — Business Requirements Document (BRD)

| | |
|---|---|
| Release | V5 — Native Windows rewrite in Rust |
| Status | **Draft for approval** |
| Prepared | 2026-12-15 |
| Supersedes | `Cool_Tools_Business_Documentation_v3.pdf` for scope; V3 requirements are carried forward unless changed below |
| Owner | Monish (product owner) |

## 1. Summary

Cool Tools becomes a **native Windows desktop application written in Rust** with a native **Slint** UI. It is not a web app, not a PWA and has no localhost server. V5 also fixes tools that do not work as intended, redesigns AgentSync, simplifies SyncPilot, and retires WorkspacePilot.

**V5 product rule:** open the app, pick one tool, finish the job in a few clicks, and trust that nothing leaves the machine.

## 2. Goals

| ID | Goal | Success signal |
|---|---|---|
| G-1 | Ship as a production-grade installed Windows app | Signed installer; installs, upgrades and uninstalls cleanly; runs without Python, Bun or a browser |
| G-2 | Every retained tool works as documented | Each tool's acceptance criteria below pass on a clean Windows 11 machine |
| G-3 | Easier day-to-day use | AgentSync and SyncPilot reach their main action with no manual form-filling (see BR-AS, BR-SP) |
| G-4 | Keep local-first and privacy guarantees | No accounts, no telemetry, no cloud calls except those the user explicitly triggers (skills browsing, git fetch) |
| G-5 | A refined, consistent UI | One design system across all tools (see `docs/design/UI-DESIGN-v5-native.md`) |

## 3. Non-goals

- Cross-platform support (macOS/Linux). Windows 10 22H2+ and Windows 11 only.
- Accounts, cloud sync, telemetry, crash upload, or any LLM calls from CodePack.
- A browser-based or PWA edition.
- The home-page intro video/animation: **removed**.
- WorkspacePilot: **retired** (BR-WP-001).

## 4. Users

Independent developers on Windows who work across several local repos, use AI coding agents (Claude Code, Codex, Antigravity), and want small, trustworthy utilities in one place. (Unchanged from V3 §4.1.)

## 5. Tool portfolio

| # | Tool | V5 status |
|---|---|---|
| 1 | CodePack | Carried forward; verified and fixed where broken |
| 2 | AgentSync | **Redesigned** (BR-AS) |
| 3 | JSONLab | Carried forward; ported to Rust |
| 4 | API Key Vault | Carried forward; auth moves to native Windows Hello (BR-KV) |
| 5 | PortPilot | Carried forward; verified and fixed |
| 6 | MarkItDown | Carried forward; native converters first (BR-MD) |
| 7 | SyncPilot | **Simplified** (BR-SP) |
| — | WorkspacePilot | **Removed** |

## 6. Business requirements

### 6.1 Platform and delivery (BR-PL)

| ID | Requirement | Acceptance |
|---|---|---|
| BR-PL-001 | Native Windows app, Rust, Slint UI; no embedded browser, no HTTP server, no open network port | App process opens no listening socket (except the optional MarkItDown MCP server when the user starts it) |
| BR-PL-002 | Installer (MSI or MSIX) with per-user install, upgrade and uninstall | Upgrade preserves user data; uninstall leaves user data unless the user opts to delete it |
| BR-PL-003 | Installer and executable are code-signed | Windows SmartScreen shows a verified publisher |
| BR-PL-004 | System tray presence and optional "start at login" | Toggle in Settings; off by default except when a SyncPilot schedule is enabled |
| BR-PL-005 | No telemetry or crash upload; local rotating logs only | Network capture shows no unsolicited traffic |
| BR-PL-006 | Existing data (`workspace/settings`, outputs) is imported on first run; Key Vault via a one-time migration tool | Migration is non-destructive and reversible; original files are left untouched |
| BR-PL-007 | Keyboard-navigable, visible focus, readable contrast, screen-reader labels, 100–200% DPI scaling | Manual accessibility pass per release |

### 6.2 CodePack (BR-CP) — carried forward
Same behavior as V4: deterministic, read-only against the scanned project, honours `.gitignore`/`.llmignore`, skips secrets/binaries/oversized files and symlinks, writes the ZIP (`route.md`, `bundle_XXX.md`, `manifest.json`, `omitted.md`) to the outputs folder. Native folder picker. **BR-CP-001:** output for a fixed input is byte-identical across runs. **BR-CP-002:** ignored directories (for example `.git`, `node_modules`, `.venv`) are pruned during traversal and never enumerated; large repositories scan in time proportional to included files.

### 6.3 AgentSync (BR-AS) — redesigned

| ID | Requirement | Acceptance |
|---|---|---|
| BR-AS-001 | On open, show the **current instructions actually on disk** for each supported agent (Claude Code, Codex, Antigravity) | Edits made outside the app appear after refresh; nothing is hidden |
| BR-AS-002 | One **Global** instruction set that applies to all agents | Editing Global and choosing "Update all agents" changes every agent's file |
| BR-AS-003 | Optional **per-agent addendum or override** | Updating one agent leaves the other agents' files untouched (verified byte-for-byte) |
| BR-AS-004 | Update target choice: **All agents** or **Selected agents only**, with a per-agent diff preview before writing | No file is written before the user confirms |
| BR-AS-005 | **Presets**: save, rename, duplicate, delete, apply to all or selected agents, export/import as a file; ship a small set of built-in starters | Applying a preset shows the same diff preview as a manual edit |
| BR-AS-006 | Keep drift detection and all-or-nothing writes with byte-exact rollback | A failure mid-sync restores every touched file |
| BR-AS-007 | **Skills browser** backed by skills.sh: search/browse, preview a skill, choose target agents, install, and list/remove installed skills | Installing to agent A does not touch agent B. Skills install through the real `npx skills` CLI; the app detects missing Node.js and explains how to proceed |
| BR-AS-008 | Third-party skill content is untrusted: show source and contents before install; never execute skill scripts without an explicit, per-action confirmation | No code from a skill runs implicitly |

### 6.4 JSONLab (BR-JL) — carried forward
Syntax-error pinpointing; pretty/minify/sort/strip-nulls; RFC 6901 flatten/unflatten; zero-eval JSONPath (root, field, wildcard, index, negative index, slice, recursive descent); YAML and TOML conversion with explicit rejection of anchors/tags/null/date-times; structural diff; TypeScript and Pydantic type generation. Fully offline.

### 6.5 API Key Vault (BR-KV) — auth modernised

| ID | Requirement | Acceptance |
|---|---|---|
| BR-KV-001 | AES-256-GCM per-secret encryption with fresh nonces; secret id, version and service bound as AAD | Tampering with any bound field fails decryption |
| BR-KV-002 | Master key protected by Windows DPAPI (current user) | Vault files are unreadable under another Windows account |
| BR-KV-003 | Unlock with **native Windows Hello** (PIN, fingerprint, face); no WebAuthn/browser | Unlock prompt is the OS dialog |
| BR-KV-004 | Session: 10 min idle, 30 min hard limit, locked on app exit and on workstation lock | Timeouts verified by test |
| BR-KV-005 | Reveal only on explicit action; auto-hide after 10 s; memory zeroed after use | No plaintext on disk or in logs |
| BR-KV-006 | Copy to clipboard with conditional 30 s auto-clear; excluded from clipboard history/cloud sync where Windows allows | Clipboard cleared only if it still holds the secret |
| BR-KV-007 | One-time, non-destructive migration from the V4 `vault.db` | Every migrated secret decrypts to the original value; V4 files remain untouched |

### 6.6 PortPilot (BR-PP) — carried forward
All V3 requirements BR-PP-001 … BR-PP-014 remain in force (ports/sockets, project attribution, Docker enrichment, loopback-only probe, PID-reuse-safe termination with explicit "End process / End process tree" wording, no env-var values). Degrades gracefully without administrator rights; never auto-elevates.

### 6.7 MarkItDown (BR-MD) — native first

| ID | Requirement | Acceptance |
|---|---|---|
| BR-MD-001 | Convert **locally** with native Rust converters for DOCX, XLSX, PPTX, HTML, CSV, JSON, XML and plain text; PDF text extraction with documented fidelity limits | Supported-format list in the UI matches what works |
| BR-MD-002 | Images and audio are **not supported in V5.0**; shown as unsupported, never silently failing. An optional Python sidecar may add them later | Unsupported files report a clear reason |
| BR-MD-003 | Batch conversion preserving relative folders; one failing file never stops the batch | Per-item status: queued, converting, done, failed |
| BR-MD-004 | Reject remote URIs; originals never modified; atomic output writes with collision-safe names | Output only in the outputs folder |
| BR-MD-005 | Optional managed MCP server bound to `127.0.0.1` only, started and stopped by the user; AgentSync exports client config | Server never binds a non-loopback address |

### 6.8 SyncPilot (BR-SP) — simplified

| ID | Requirement | Acceptance |
|---|---|---|
| BR-SP-001 | **Discover**: pick a projects folder; the app finds all git repositories and lets the user tick which to follow | Remote, branch and commands pre-filled; no manual form needed |
| BR-SP-002 | Add by **pasting a repository URL** (clone into a chosen folder) | Sign-in uses Git Credential Manager; the app never stores git credentials |
| BR-SP-003 | **Update all** and per-repo **Update now** | Result visible per repo within the same screen |
| BR-SP-004 | Safe by default: fetch, then fast-forward only; skip (never stash, reset, rebase or force) on local changes, local commits, wrong branch, detached HEAD or divergence | Skipped repos are unchanged on disk |
| BR-SP-005 | After-update commands (install/rebuild) are **suggested automatically** from lockfiles/compose files, on by default, individually toggleable | Stop at first failed step; remaining steps marked skipped |
| BR-SP-006 | Plain-language status with a **fix hint** and one-click action (for example "Open folder", "Open in terminal") | No raw git jargon as the only explanation |
| BR-SP-007 | **Daily schedule on by default** per repo; runs while the app is in the tray; optional start at login | Missed runs execute on next start |
| BR-SP-008 | Tray notification summarising results, for example "4 updated, 1 needs attention" | Notification links to the affected repo |
| BR-SP-009 | Keep last 20 runs per repo with a 40-line output tail per step | Viewable in a run-details panel |

### 6.9 Retired: WorkspacePilot (BR-WP)
**BR-WP-001:** Remove the tool, its navigation entry, data schema, wiki page and tests. Existing `workspacepilot.json` is left on disk untouched and ignored. No other tool may depend on it.

## 7. Constraints and assumptions

- Windows-only features cannot be exercised on the Linux build environment; they require a Windows test machine or Windows CI.
- Slint 1.19.1 is dual/triple licensed: `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` (read from the crate's `Cargo.toml` and bundled `LICENSES/`). Cool Tools uses the **Royalty-free 2.0** route (desktop applications; no source release required). Conditions: show the `AboutSlint` widget in an About screen reachable from the top-level menu (or the "Made with Slint" badge on the public download page); no embedded systems; do not expose Slint APIs; keep license notices. **Owner to confirm against Slint's current terms before first public distribution; not legal advice.**
- AgentSync skills depend on Node.js and the current behavior of the skills.sh CLI. **Unverified** until tested.
- Each new Rust dependency requires explicit approval per stage.

## 8. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Key Vault rewrite introduces a crypto flaw | High | Test vectors, migration round-trip tests, independent security review before release |
| Windows APIs cannot be tested on Linux | High | Windows CI plus manual test checklist; mark unverified until run |
| MarkItDown native fidelity lower than Microsoft's library | Medium | Documented format matrix; optional sidecar later |
| skills.sh CLI changes | Medium | Wrap behind one adapter; version-check; clear error when it fails |
| "Tools that don't work" are not yet diagnosed | High | Diagnosis pass (tests plus code review) before porting each tool |
| Slint custom widgets (code editor, diff) take longer than expected | Medium | Build them in Stage 1 and share across tools |

## 9. Delivery stages

0. Design and requirements (this document set); then foundation workspace, shared primitives, CI, installer scaffold.
1. CodePack and JSONLab; shared editor, diff and table widgets.
2. AgentSync and SyncPilot.
3. PortPilot.
4. API Key Vault (security-gated).
5. MarkItDown.
6. Hardening: signing, installer, logging, accessibility, audit, documentation.

Each stage ends with passing tests and owner sign-off.

## 10. Decisions and open items

Decided (2026-12-15):
1. AgentSync manages **both** user-level and project-level instruction files, with a scope switch.
2. **Dark and light** themes both ship; default follows Windows, user can override.
3. Home is a **launchpad** with live per-tool status and an attention list (no animation).
4. On first window close the app **asks** (hide to tray or quit) and remembers the choice; it is changeable in Settings.
5. Diagnosis of the current tools is recorded in `docs/implementation/DIAGNOSIS-v4-tools.md` and feeds requirements BR-AS-001, BR-AS-007 and BR-CP-002.

Open:
1. Symptoms for PortPilot, Key Vault, MarkItDown and SyncPilot on the owner's Windows machine (not yet reported).
2. Final confirmation of the Slint license route (Royalty-free 2.0 chosen; see section 7). Requires an About screen with `AboutSlint`.
3. Code-signing certificate source.
