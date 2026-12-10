# Antigravity Hub

Local Tauri v2 + Rust + React manager for official `agy` CLI and T3 Code.

## Architecture Boundaries

- `src/client/`: React UI, typed Tauri IPC / local HTTP transport (`api.ts`), shared helpers (`lib/`), and modal/view components (`components/`).
- `src/shared/types.ts`: Shared frontend TypeScript contracts mirroring `src-tauri/src/models.rs` and `src-tauri/src/services/types.rs`.
- `src-tauri/src/services/`: Domain orchestrator (`AppService`) split by domain (`accounts`, `login`, `quota`, `probe`, `t3`, `web_auth`, `job_runner`, `error`, `types`).
- `src-tauri/src/agy_runner.rs`: Sole allowed `agy` CLI subprocess boundary (isolated sandbox + account proxy env).
- `src-tauri/src/update/` & `autostart.rs`: GitHub Releases in-app self-updater (`reqwest` + `rustls`, scoped strictly to GitHub release endpoints, macOS bundle install tools, and Windows NSIS/MSI installers) plus macOS LaunchAgent and Windows HKCU Run auto-start helpers.
- `src-tauri/src/t3_sync/` & `t3_apply.rs`: T3 Code settings/cache/sandbox/discovery integration and selection ranking.
- `src-tauri/src/http_bridge.rs` & `web_server.rs`: Embedded local/LAN HTTP + SSE server and per-device session store.
- `src-tauri/src/fs_safe.rs`: Required atomic write (`0600`) and directory permission (`0700`) boundary for all sensitive files and backups.

## Hard Compliance Invariants

- **Official `agy` CLI only**: Never use outbound HTTP/OAuth client crates outside `src-tauri/src/update/` (which handles GitHub Releases self-update only), and never add direct Google API calls, model relay endpoints, or host binary patching (`app.asar`).
- **No proxy daemon / no background quota polling**: Never bundle Mihomo/Clash binaries or schedule `tokio::time::interval` / frontend `setInterval` quota/probe polling (`src/client/lib/updater.ts` is strictly limited to GitHub release checks).
- **Strict local security**: Preserve strict `default-src 'self'` CSP, `fs_safe` atomic `0600`/`0700` persistence (never bare `fs::write` in production Rust), and least-privilege `src-tauri/capabilities/default.json`.
- **Desktop & UI invariants**: Preserve the cross-platform single-instance desktop lock (`window_state.rs`), macOS `Unified` toolbar chrome (`macos_window.rs`), and email-first account identity (never render `account.alias` in dashboard cards/rows).
- **Windows desktop support**: Keep the Windows x64 NSIS/MSI bundle configuration in `src-tauri/tauri.windows.conf.json`, retain the `.ico` application icon, and keep the Windows update manifest keys aligned with the release workflow.
- **Test & privacy isolation**: Tests must use temporary directories, reserved domains (`example.com` / `.test`), and mock `agy` scripts—never touch real `~/.t3` or `~/.gemini`. Gate top-level `use std::os::unix` imports with `#[cfg(unix)]`.

## Documentation Ownership

- `AGENTS.md`: Agent rules, architecture boundaries, invariants, and verification gate (this file).
- `README.md`: Features, setup, runtime modes, and sync boundaries.
- `CONTRIBUTING.md`: Contribution and PR workflow.
- `RELEASING.md`: Source and binary release checklist.
- `SECURITY.md`: Vulnerability reporting and web-auth threat model.

## Verification Gate

Before finishing, run:
- `pnpm check:compliance`
- `pnpm check:privacy`
- `pnpm typecheck`
- `pnpm lint:rust`
- `pnpm test`
- `pnpm build`
