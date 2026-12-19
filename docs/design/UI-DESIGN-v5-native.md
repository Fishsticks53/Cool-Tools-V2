# Cool Tools V5 — Native UI Design (Slint)

| | |
|---|---|
| Status | **Draft for approval** |
| Prepared | 2026-12-15 |
| Traces to | BRD-v5, SRS-v5 |
| Replaces | `DESIGN.md` (web, schema 3) for the native app. `DESIGN.md` keeps describing the Python/React reference app until it is retired |

**Visual mockups:** https://claude.ai/artifact/YMZhayyYoF8HjsDdqFNzaa (17 boards: Home in dark and light, AgentSync instructions, skills and review dialog, SyncPilot and its first run, CodePack, JSONLab, Key Vault, PortPilot, MarkItDown, Settings, design tokens and shared components). The mockups are the visual reference; this document is the specification.

Light-theme accent changed from `#B9751A` to `#9A5F0E` so white text on it passes 4.5:1.

## 1. Direction

**Calm, dense, trustworthy workbench.** A native dark-first app that feels like a good Windows developer tool, not a website. The night-sky identity survives as colour and tone only: no intro video, no scene art, no parallax. Every screen answers "what is the one thing to do here?" and makes it the most prominent control.

Principles
1. One primary action per screen, in amber.
2. Show real state, never hide it (current files on disk, current process owner, current repo status).
3. Confirm before anything that writes or ends something, with a preview of exactly what changes.
4. Plain language first, technical detail one click away.
5. Keyboard-first: every action has a shortcut and a visible focus ring.
6. No motion that is not functional. Transitions ≤ 150 ms, disabled when Windows "Animation effects" is off.

## 2. Design tokens

Continuity with the current palette, adjusted for native rendering and contrast.

| Token | Dark (default) | Light (optional) | Use |
|---|---|---|---|
| `bg` | `#070A1C` | `#F6F7FB` | Window background |
| `surface` | `#0E1330` | `#FFFFFF` | Panels, cards |
| `surface-2` | `#161D42` | `#EEF0F8` | Inputs, hover, wells |
| `border` | `#2C345C` | `#D5D9EA` | Dividers |
| `text` | `#F3F5FF` | `#10142B` | Primary text |
| `text-dim` | `#A8B0CC` | `#4B5275` | Secondary text |
| `accent` | `#F2B85E` | `#9A5F0E` | Primary action, selection, focus |
| `accent-hover` | `#FFCB78` | `#80500B` | Hover |
| `on-accent` | `#070A1C` | `#FFFFFF` | Text on accent |
| `ok` | `#5FD3A8` | `#13795B` | Success / up to date |
| `warn` | `#F2B85E` | `#9A6700` | Needs attention |
| `danger` | `#FF7B8A` | `#C62839` | Error / destructive |
| `info` | `#7FA8FF` | `#2F5FD0` | Neutral info |

All text/background pairs meet 4.5:1 (large text 3:1); to be machine-checked in a test. Status is never colour-only: each status has an icon and a word.

Typography: Segoe UI Variable (system, no bundling) for UI; Cascadia Mono (fallback Consolas) for code, paths and logs. Scale 12 / 13 (body) / 15 / 18 / 24. Line height 1.4.
Spacing: 4-pt grid (4, 8, 12, 16, 24, 32). Radius: 6 (controls), 10 (cards). Elevation: border plus 1-step surface change, no heavy shadows.
Icons: one outline icon set embedded as SVG, 16 and 20 px. **Asset choice to be approved.**
Density: default comfortable; Settings offers compact.

## 3. App shell

```
┌────────────────────────────────────────────────────────────────────────────┐
│ ◈ Cool Tools                                         🔍 Jump to tool…  ⚙   │  title bar (native, with search)
├──────────────┬─────────────────────────────────────────────────────────────┤
│  Home        │  [ Page heading ]                          [ Primary action ]│
│  ─────────   │  one-line description                                        │
│  CodePack    │ ───────────────────────────────────────────────────────────  │
│  AgentSync   │                                                              │
│  JSONLab     │                    tool content                              │
│  Key Vault 🔒│                                                              │
│  PortPilot   │                                                              │
│  MarkItDown  │                                                              │
│  SyncPilot ● │                                                              │
│  ─────────   │                                                              │
│  Settings    │                                                              │
├──────────────┴─────────────────────────────────────────────────────────────┤
│ ● Ready · Vault locked · SyncPilot: next run 08:30                          │  status bar
└────────────────────────────────────────────────────────────────────────────┘
```
- Sidebar 220 px, collapsible to 56 px icon rail (auto-collapses below 900 px width). Active item: accent bar plus `surface-2` fill. Badges show live state (Key Vault lock, SyncPilot attention count).
- Title-bar search (Ctrl+K) jumps to any tool or command.
- Status bar is the only always-visible system state; replaces the old "backend ready" lamp. There is no backend, so no "offline" state.
- Minimum window 800 × 560. Size and position remembered.
- Tray: left click opens window; menu has Update all repos, Lock vault, Open outputs, Quit.

Shortcuts: Ctrl+K jump, Ctrl+1…7 tools, Ctrl+, settings, F5 refresh, Ctrl+Enter run primary action, Esc closes dialogs/lock-cancels.

## 4. Home: the Launchpad

Decision: Home stays, as a launchpad. It is a static "control room": useful at a glance, no hero, no video, no animation.

```
┌ Cool Tools ─────────────────────────────────────────────── 🔍 Ctrl+K ─ ⚙ ┐
│ Good evening                                     Tue 15 Dec · 3 things on │
├───────────────────────────────────────────────────────────────────────────┤
│ NEEDS ATTENTION                                                           │
│ ⚠ SyncPilot · tools skipped, 3 files changed        [Open folder] [View]  │
│ 🔒 Key Vault is locked                                      [Unlock]      │
├───────────────────────────────────────────────────────────────────────────┤
│ START SOMETHING                          (large tiles, primary verbs)     │
│ ┌ CodePack ───┐ ┌ MarkItDown ─┐ ┌ JSONLab ────┐   one verb per tile:      │
│ │ ▣  Pack a   │ │ ▤  Convert  │ │ {} Format & │   "Pack a project"        │
│ │  project    │ │  documents  │ │  convert    │   "Convert documents"     │
│ │ last: web   │ │ last: 3 PDF │ │ last: 2h    │   "Format & convert JSON" │
│ └─────────────┘ └─────────────┘ └─────────────┘   each shows last use     │
│ KEEP THINGS IN ORDER                                                      │
│ ┌ AgentSync ──┐ ┌ SyncPilot ──┐ ┌ PortPilot ──┐ ┌ Key Vault ──┐           │
│ │ 3 agents ✔  │ │ 6 repos     │ │ 14 ports    │ │ 🔒 locked   │ live      │
│ │ in sync     │ │ 1 attention │ │ 2 conflicts │ │ 23 secrets  │ summary   │
│ └─────────────┘ └─────────────┘ └─────────────┘ └─────────────┘           │
│ RECENT                                                                    │
│ ▣ web_llm.zip · CodePack · 2 h ago                    [Open folder]       │
│ ⟳ api updated 3 commits · SyncPilot · today 08:30     [View run]          │
└───────────────────────────────────────────────────────────────────────────┘
```

- **Greeting** follows the clock (morning, afternoon, evening). It is text only.
- **Needs attention** appears only when something needs it (failed or skipped SyncPilot repos, locked vault, a PortPilot conflict, AgentSync drift). Each row has the fix action inline. When empty, it collapses to nothing.
- **Tiles are grouped by intent**, not by number: "Start something" (one-shot tools) and "Keep things in order" (ongoing tools with live status). Each tile shows its own live summary, so the launchpad doubles as a dashboard.
- **Recent** merges the latest outputs and runs from all tools, with a direct action on each.
- Tiles are buttons: Enter opens, arrow keys move, Ctrl+1…7 jump. Status uses icon, word and colour.
- Live summaries are computed on open and refreshed on focus; no background polling beyond what SyncPilot's scheduler already does.

## 5. Shared components (build once in Stage 0–1)

| Component | Notes |
|---|---|
| `PageHeading` | title, description, optional badge, actions slot |
| `Button` | primary / secondary / quiet / danger; sizes sm, md; loading state |
| `TextField`, `PathField` | `PathField` is read-only with a Browse button (folder picker) and Clear |
| `Segmented`, `Toggle`, `Select` | keyboard operable |
| `Card`, `Section` | `Section` is collapsible for advanced options |
| `StatusChip` | icon + word + colour: ok, warn, danger, info, neutral, running |
| `Banner` | inline message with optional action; used instead of popups |
| `Dialog` | confirmation with explicit verb buttons ("End process tree", never "OK") |
| `DataTable` | sortable, filterable, keyboard row navigation, column resize, virtualised, row actions |
| `CodeView` / `CodeEditor` | monospace, line numbers, error marker, search, virtualised; read-only mode |
| `DiffView` | side-by-side and unified, per-hunk, word-level highlight |
| `LogView` | tail with auto-scroll toggle, copy, ANSI stripped |
| `Toast` | in-app, plus Windows toast bridge |
| `EmptyState` | icon, one sentence, one action |
| `ProgressRow` | determinate and indeterminate, cancel |

States every component must define: default, hover, focus (2 px accent ring), pressed, disabled, loading, error.

## 6. Tool screens

### 6.1 AgentSync (redesigned)

Scope switch at top: **User-level** | **Project** [path field]. Three agents shown as tabs next to a **Global** tab.

```
AgentSync — keep every AI agent on the same page          Scope: (User)(Project…)
┌ Preset: [ Strict TDD ▾ ]  [Save as preset] [Manage…] ───────────────────────────┐
├ Global ─ Claude Code ─ Codex ─ Antigravity ─────────────────────────────────────┤
│ ┌ Editor ───────────────────────────┐ ┌ Effective for Claude Code ─────────────┐│
│ │ (Global tab)                      │ │ read-only preview of what will be      ││
│ │ Prefer small diffs. Run tests…    │ │ written, with the file path above it   ││
│ │                                   │ │ ~/.claude/CLAUDE.md          ✎ in sync ││
│ │                                   │ │                                        ││
│ └───────────────────────────────────┘ └────────────────────────────────────────┘│
│  (Agent tab only) This agent uses: (•) Global (○) Global + addition (○) Replace │
│ Status: Claude ✔ in sync · Codex ⚠ edited outside the app · Antigravity ＋ new   │
├──────────────────────────────────────────────────────────────────────────────────┤
│ Apply to: [✔ Claude] [✔ Codex] [☐ Antigravity]              [ Review changes ▸ ]│
└──────────────────────────────────────────────────────────────────────────────────┘
```
- **Opens on the current on-disk content** for each agent, with a "Refresh from disk" action and a clear marker where the file differs from what the app last wrote (drift).
- **Apply to** checkboxes default to all agents; "Selected only" is simply unticking. The primary button always reads **Review changes** and opens the diff dialog; **Apply N files** is inside it.
- Diff dialog: one tab per selected agent, `DiffView`, per-file note on drift, buttons **Apply 2 files** / Cancel. Failure shows which file failed and confirms everything was rolled back.
- **Presets**: dropdown for quick apply to the current editor; **Manage…** opens a list (rename, duplicate, delete, export, import, built-ins marked). Choosing a preset loads it into the editor first (nothing is written until Review → Apply).

**Skills tab** (separate tab next to the instruction tabs):
```
Skills        [ Search skills.sh…                 ]   Node.js ✔ v22   [Installed (6)]
┌ Results ───────────────────────────┐ ┌ Preview ───────────────────────────────┐
│ ▸ frontend-design     ★ 12.4k      │ │ frontend-design                        │
│   code-review         ★ 8.1k       │ │ source: github.com/…        ✔ verified  │
│   …                                │ │ (SKILL.md rendered as plain text)       │
└────────────────────────────────────┘ │ Install to: [✔ Claude][☐ Codex][☐ Anti.]│
                                       │ [ Install ]   output ▾ (live log)       │
                                       └────────────────────────────────────────┘
```
- If Node.js is missing, the tab shows an `EmptyState`: "Skills need Node.js" with **Open nodejs.org** and **Check again**. The instruction editor keeps working.
- Install shows a live `LogView`. Skill scripts are never run implicitly; any run action shows the exact command and directory in a `Dialog`.

### 6.2 SyncPilot (simplified)

First run (no repos) is a three-step guided empty state:
```
Keep your repositories up to date.
  1  Choose the folder that holds your projects         [ Browse… ]
  2  Pick the ones to follow  (we found 9)              ☑ api  ☑ web  ☐ docs-old …
  3  Done — updates run daily; you'll get a notification.   [ Start following ]
        or paste a repository link to clone it:  [ https://github.com/… ] [Clone]
```
Main screen:
```
SyncPilot                                    [ Update all ]   Next run: tomorrow 08:30
 Summary: 4 up to date · 1 updated · 1 needs attention
┌────────────────────────────────────────────────────────────────────────────────┐
│ ● web        main    Updated 3 commits, ran bun install         2 min ago  ▸  │
│ ● api        main    Up to date                                  2 min ago  ▸  │
│ ⚠ tools      main    Skipped — you have changes in 3 files   [Open folder]  ▸  │
│ ✖ infra      main    Update failed at "docker compose up"  [View log] [Retry]  │
│ ○ docs-old   —       Paused                                       [Resume]  ▸  │
└────────────────────────────────────────────────────────────────────────────────┘
 + Add repositories…
```
- Row expands in place to show: schedule (Off / Daily at / Every N hours), after-update commands as a checklist with suggested ones pre-ticked (add, edit, reorder), and the last runs with step logs.
- One summary line and one button cover the common case; everything else is inside a row.
- Plain-language status table:

| Internal | Shown as | Action |
|---|---|---|
| `dirty` | "Skipped — you have changes in N files" | Open folder |
| `ahead` | "Skipped — you have N commits not pushed" | Open terminal |
| `diverged` | "Skipped — local and remote histories differ" | Open terminal |
| `wrong_branch` | "Skipped — a different branch is checked out" | Open terminal |
| `detached` | "Skipped — not on a branch" | Open terminal |
| fetch auth error | "Couldn't sign in to the remote" | How to fix |
| command failed | "Failed at '<command>'" | View log, Retry |

### 6.3 CodePack
Linear flow on one screen: **1 Choose folder** (`PathField`) → inspection summary appears automatically (file counts, included vs omitted, size, git branch/dirty) → collapsed **Advanced** (chunk size, extra ignore rules) → primary **Create bundle**. Result card: ZIP path, size, **Open folder**, **Copy path**. Changing the folder clears stale results. Omitted files viewable in a `DataTable` with reasons (ignored, sensitive, binary, oversized).

### 6.4 JSONLab
Two-pane workbench: `CodeEditor` input left, output right. Toolbar: Format · Minify · Sort keys · Strip nulls · Convert ▾ (YAML, TOML) · Generate ▾ (TypeScript, Pydantic) · Diff. A JSONPath bar above the output shows matches live. Parse errors appear as an inline marker plus a `Banner` with line/column and a caret snippet. Diff mode swaps the right pane for a second editor and a `DiffView` of added/removed/changed pointers. Everything is offline; a small "Offline" chip states it.

### 6.5 Key Vault
Locked state is a single centered card: lock icon, "Vault is locked", **Unlock with Windows Hello**. Unlocked: left list (search, service grouping), right detail with masked value, **Reveal (10 s countdown ring)**, **Copy (clears in 30 s)**, edit, delete (confirm dialog). Session timer in the status bar; **Lock now** always visible. First run: create vault → Windows Hello enrolment prompt. **Migrate from V4** lives in Settings → Data.

### 6.6 PortPilot
Top bar: search, protocol / scope / project filters, auto-refresh toggle, **Refresh**. `DataTable`: Port · Proto · Address (scope chip) · Process · PID · Project · Docker. Row click opens a right-hand detail drawer (fields marked "denied" individually, children, connections). Drawer actions: Copy PID / URL, Open path, Open in browser (loopback only), Probe, **End process**, **End process tree** (danger dialog restating the target name, PID and what will close). A "Check a port" box answers "who is using 5173?". Non-admin shows a banner: "Some details are hidden. Run as administrator to see more" (informational; no auto-elevation).

### 6.7 MarkItDown
Drop zone plus **Add files / Add folder**. Queue table with per-item status and progress; select an item to preview Markdown in `CodeView`; **Copy**, **Save**, **Open output folder**. A "Supported formats" chip opens a panel stating exactly what works and the fidelity notes; unsupported items fail with a clear reason. **MCP server** is a collapsed card with Start/Stop, port, and **Export config for agents** (hands off to AgentSync).

### 6.8 Settings
Sections: General (outputs folder, start at login, theme, density) · Data (data folder, import V4 settings, Key Vault migration, open logs) · SyncPilot (tray and notification behaviour) · About (version, licenses, no-telemetry statement).

## 7. Behaviour

- **Loading:** skeleton rows for tables, indeterminate bar for long tasks, always with Cancel when cancellable.
- **Errors:** inline `Banner` next to the cause with the human message and, when useful, an action. Raw codes live under a "Details" disclosure.
- **Destructive actions:** confirmation dialog names the object; the destructive button is `danger` and uses a specific verb; Cancel is the default focus.
- **Empty states:** one sentence plus the single next action.
- **Window close:** close hides to tray when a SyncPilot schedule is active (first time asks), otherwise exits. Key Vault locks on exit.
- **Reduced motion / animations off:** all transitions become instant.

## 8. Accessibility checklist
- Tab order follows visual order; every control reachable and operable by keyboard; focus ring never removed.
- Each interactive element has an accessible name and role; status chips expose their text, not just colour.
- 4.5:1 contrast for text, 3:1 for icons and borders; verified in a unit test over the token table.
- Minimum hit target 32 × 32 px (44 for touch devices).
- Works at 100–200% DPI; no truncation of key text at 200% (wrap or tooltip).
- Screen-reader pass with Narrator before release **[manual, Windows]**.

## 9. Slint implementation notes

- Structure: `ui/theme.slint` (a `global Theme` holding tokens, swappable dark/light), `ui/components/*.slint`, `ui/tools/<tool>.slint`, with view-models in Rust (`crates/app/src/vm/`). Business logic never lives in `.slint` files.
- Data flows through `ModelRc` and properties; callbacks call into tool crates through async commands and results return via `invoke_from_event_loop`.
- Custom heavy widgets (`DataTable`, `CodeEditor`, `DiffView`, `LogView`) are built once in Stage 1 and need virtualisation; prototype with 100k rows and a 5 MB document before committing.
- Renderer: use the default Windows renderer; verify text rendering and IME input in the editor **[unverified]**.
- Screenshot tests on Linux (software renderer) guard layout regressions; fonts for CI pinned.
- License route: Slint Royalty-free 2.0. Settings > About must contain the `AboutSlint` widget, reachable from the top-level navigation, plus the licenses of all dependencies **[to build in Stage 6 or earlier]**.

## 10. Decisions and open questions

Decided (2026-12-15):
1. **Theme:** dark and light both ship (tokens in §2 cover both; default follows the Windows setting, user can override).
2. **Home:** launchpad (§4).
3. **AgentSync scope:** both user-level and project, with the scope switch in §6.1.
4. **Close behavior:** ask on first close (hide to tray, or quit), with "remember my choice" and a Settings toggle to change it later. Key Vault always locks on exit.

Open:
1. Icon set choice.
2. Light-theme contrast verification for every token pair.
