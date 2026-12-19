# V4 Tool Diagnosis (input to the V5 rewrite)

| | |
|---|---|
| Date | 2026-12-15 |
| Environment | Linux container, Python 3.13, Bun, Node 22. **Not Windows.** |
| Method | Full backend and frontend test suites, `ruff`, then a live run of the API with requests against each tool |
| Scope | Read-only against the repository. Installed dependencies only (`backend/.venv`, `frontend/node_modules`, both gitignored) |

## 1. Test results

| Suite | Result |
|---|---|
| Backend `pytest` | 329 passed, 19 failed, 3 skipped |
| Backend `ruff check` | clean |
| Frontend `vitest` | 155 / 155 passed (27 files) |

### The 19 backend failures

| Count | Tests | Cause | Verdict |
|---|---|---|---|
| 11 | `keyvault/test_secret_api`, `test_service`, `test_storage` | `DPAPIError: DPAPI is only supported on Windows platforms` | Environmental. Needs Windows to judge |
| 4 | `platform/folder_picker/test_service` | Windows-only native picker (`native_picker_unavailable`) | Environmental. Needs Windows |
| 2 | `agentsync/adapters/test_claude::test_claude_adapter_discover`, `test_codex::..._hierarchical_instructions` | Fixtures `.claude/settings.json` and `.codex/config.toml` are excluded by `.gitignore` (lines 51–52), so they are not in the repository | **Real defect in the test setup.** Fails on any clean clone or CI |
| 2 | `test_spa_serving::test_api_route_not_found_returns_404_json`, `test_api_prefix_alone_returns_404_json` | Expect the SPA handler's message `"API route not found"`; the handler only exists when `frontend/dist` has been built | **Real defect in the test setup.** Test depends on a prior build |

## 2. Live runtime check (Linux)

| Tool | Request | Observed | Verdict |
|---|---|---|---|
| CodePack | inspect + pack on this repo | Works; ZIP produced (673 KB), inspect 1.9 s. Enumerated **22,353** candidate files, **21,921** ignored (`.git`, `node_modules`, `.venv`) | Works. **Performance defect:** ignored directories are walked, not pruned |
| AgentSync | `GET /project` | `has_canonical_config: false`, `config: null` | **Behavior gap:** shows only its own canonical config, not what is on disk |
| AgentSync | `GET /skills/search?q=react` | `[]` with no error | **Defect:** silent failure (see §3) |
| PortPilot | snapshot, capabilities | Works; non-owned sockets reported `access: denied`; `docker_available: false` | Works on Linux. Windows behavior unverified |
| MarkItDown | capabilities | Converters and `markitdown-mcp 0.0.1a4` present; MCP not running | Works. Conversion not exercised |
| SyncPilot | `GET /suggest` | Correct remote, branch and three suggested commands | Works. Update and scheduler not exercised |
| Key Vault | auth status | Responds; not configured | Works. Crypto, Hello, clipboard unverified (Windows) |

## 3. Confirmed defects

| ID | Tool | Defect | Evidence | V5 requirement |
|---|---|---|---|---|
| D-1 | AgentSync | Skills search returns an empty list when the skills CLI is missing or fails | `skills_sh.py` executes a bare `skills` binary (not on PATH; `npx` present). `search()` returns `[]` on non-zero exit; service swallows `SkillsShError`/`OSError`. User sees no results and no reason | FR-AS-020, FR-AS-021 |
| D-2 | AgentSync | CLI calls (`find <query>`, `add <ref> -y --copy -d <dir>`) are unverified against the real skills.sh CLI, and output parsing assumes `<id> <description>` per line | Code review only; the CLI could not be run (network allowlist) | FR-AS-021 (marked unverified) |
| D-3 | AgentSync | Does not display the instructions currently on disk when opened; no per-agent editing, no presets | `/project` response; matches the owner's description | BR-AS-001…005 |
| D-4 | CodePack | Traverses ignored directories instead of pruning them | 22k files enumerated, 98% ignored | BR-CP-002, FR-CP-007 |
| D-5 | Tests | Two AgentSync adapter tests depend on gitignored fixtures | `git check-ignore` matches fixture paths | NFR-009 (fixtures committed or force-added; CI runs from a clean clone) |
| D-6 | Tests | Two SPA tests depend on a built frontend | Fail when `frontend/dist` is absent | Not applicable after rewrite (no SPA); record only |

## 4. Not diagnosed

These need a Windows machine or the owner's reported symptoms.

- **Key Vault:** DPAPI protection, Windows Hello via WebAuthn at `localhost`, reveal, clipboard copy and auto-clear.
- **PortPilot:** real socket and process data, project attribution, process kill and tree kill, PID-reuse guard, Docker enrichment, loopback probe.
- **MarkItDown:** per-format conversion quality, batch behavior, the managed MCP server lifecycle.
- **SyncPilot:** fetch and fast-forward on real repos, command execution under `cmd.exe`, scheduler, credential prompts.
- **Folder picker, Windows Terminal launch.**

**Owner-reported symptoms for these four tools: none yet.** The owner confirmed that the findings above match what they have seen.

## 5. Recommended next steps

1. Owner reports symptoms for Key Vault, PortPilot, MarkItDown and SyncPilot, or a short Windows run-through is done on the owner's machine.
2. Port tests as the specification (the 329 passing tests carry over; the 15 Windows-only tests become Windows-CI tests).
3. Fix D-5 in the reference app if it is kept alive during migration (commit the fixtures); otherwise carry the fixtures into the Rust test data.
