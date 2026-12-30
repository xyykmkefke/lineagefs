LineageFS v1.1.9 release bundle
================================

Contents
--------
- lineagefs-daemon.exe      Rust daemon (scan / serve / export / archive / restore; includes topology import API and watcher suppression)
- lighttable-web-dist/      Built WebGPU optical light table (served by daemon; v1.1.9 UI)
- demo_data/                120-file, 4-island demo corpus
- demo.db                   Demo SQLite WAL database (clean 120 files / 4 islands / 24 stacks / 436 edges; daemon can rescan)
- lineagefs-desktop.exe     Tauri v2 desktop shell (release build)
- LineageFS_1.1.9_x64-setup.exe  NSIS installer (bundles daemon, demo_data, web dist)
- LineageFS_1.1.9_x64_en-US.msi  MSI installer (bundles daemon, demo_data, web dist)
- LineageFS-portable-win64.zip   Portable zip (desktop + daemon + demo_data + web dist)
- SHA256SUMS.txt            SHA-256 checksums
- LICENSE                   MIT license
- CHANGELOG.md              v1.1.9 changelog
- docs/                     Chinese reports (including second-phase plan and acceptance report)

Quick start
-----------
1. Open a terminal in this folder.
2. Run:
   lineagefs-daemon.exe serve --root demo_data --db demo.db --bind 127.0.0.1:47820 --web-dist lighttable-web-dist
3. Open http://127.0.0.1:47820/ in Edge/Chrome (WebGPU recommended; Canvas2D fallback works).
4. Optional desktop shell:
   lineagefs-desktop.exe
   The shell probes 127.0.0.1:47820 and starts lineagefs-daemon.exe if needed.

v1.1.9 highlights
-----------------
- Archive/restore diff preview: GET /api/archive/preview?stack_id= and GET /api/restore/preview?transaction_id=; Web "确认归档旧版本" dialog shows moves, sizes, original -> .lineage_archive paths and disables confirm when files are missing; restore confirmation embeds archived -> original path/size/conflict preview.
- Version alignment: Cargo workspace, Tauri config/lock, npm package/lock and installer names are now 1.1.9 (LineageFS_1.1.9_x64-setup.exe / LineageFS_1.1.9_x64-en-US.msi).
- CI: e2e job now also runs axe-core + Chromium AX tree checks (LINEAGEFS_A11Y_STRICT=1); new desktop-smoke job builds the debug Tauri shell, starts the daemon, closes the window and asserts daemon reclaim/port release; E2E increased to 54 checks.
- Canvas2D: inlined projection math, cached background gradient and dense-scene 1/2 (<10px) + 1/4 (<5px) sampling; 500k mid-zoom 16.5 -> 32.6 fps, min-zoom 18.1 -> 41.8 fps (same-machine debug daemon + headless Edge).
- Accessibility: new archive preview dialog audit; AX tree assertions (canvas/search/archive history/help/archive preview dialog/confirm button) 0 failures; manual Narrator checklist in docs.
- Store archive errors include path context and are redacted to <root> by the daemon; deterministic archive target suffixes keep preview target_path equal to actual archived_path.

v1.1.8 highlights (retained)
----------------------------
- Security: all POST /api/* mutations require X-LineageFS-Token (value from GET /api/health ws_token); missing/wrong token returns 401. Error responses and index_error events redact mounted root paths to <root>; import path-outside-roots no longer echoes the path.
- CI: windows-latest e2e job runs the Canvas2D fallback suite against a freshly built daemon and demo corpus (fps floor 1 under headless software rendering); macos-15-intel job runs cargo check --workspace + core/store tests.
- Performance: WebGPU tiny-card sampling LOD (1/4 sampling for cards <2.2px) lifts 500k/1M fit-all and min-zoom; 500k fit 103.7 / min 102.2 fps, 1M fit 100.7 / min 124.0 fps (local debug daemon + headless Edge).
- Release hygiene: old v1.0.0/v1.1.0/v1.1.1 assets with local build paths removed; release notes point to CI-built assets from v1.1.2 onward.

v1.1.7 highlights (retained)
----------------------------
- Archive: full moves detail, 6-item summary, extension distribution, copy path/summary, restore confirmation bar, status filters (all/restorable/restored).
- Search: 7 kind filter chips, result count/highlight, Up/Down/Enter/Esc keyboard navigation, "/" focus.
- Shortcut help overlay: press "?" or use the sidebar button; 10 shortcuts; Esc closes.
- Topology import: POST /api/import/topology (direct topology or {topology} wrapper, 64MB body limit); Web dialog with file picker, preview, warnings, invalid-JSON error, confirm import, refresh + fitAll.
- Stability: archive/restore suppresses watcher events around the store operation (2.5s window + per-path filter), keeping 120/4/24/430 and stack IDs 1..24 stable; incremental stack rebuild now persists version-evolution edge changes to the store.
- Quality: cargo check --workspace 0 warnings; scripts/check.sh one-shot checks; E2E 50/50 (incl. CSP); core 24 / store 3 / daemon 7 / gpu 4 / bridge 3 tests.
- CSP enforced in page meta and Tauri app.security.csp; E2E 50/50 in both WebGPU and forced Canvas2D fallback; axe-core WCAG 2A/2AA audit 0 violations (initial + 3 dialogs); 1M WebGPU synthetic (fit 80.5 / mid 152.4 / focused 163.4 fps); 500k Canvas2D fallback: fit 48.3 / mid 20.3 / focused 159.7 / min-zoom 48.5 fps (small-card fast path + 1/8 sampled dot LOD for <2px cards).
- Security: loopback Host/Origin guard (non-loopback 403), canonical path checks for import/archive/restore/raw/thumbnail/open/atlas, Windows open uses explorer.
- Accessibility: ARIA landmarks/dialogs, aria-live, focus trap + focus restore for help/import/archive dialogs, focus-visible styles.
- Performance: CPU viewport culling in WebGPU renderer; 500k synthetic benchmark (fit 86.8 / mid 140.9 / focused 159.8 fps vs old 82.8 / 85.1 / 101.6); Tauri close reclaims daemon verified.

Notes
-----
- Loopback only (127.0.0.1); no cloud calls.
- Scanning/watching/preview never modifies original files.
- Archive is explicit: old versions move to .lineage_archive/ with a rollback transaction log.
- Watcher: cold first create 10.9-12.5ms, hot create 10.3ms / modify 0.11-0.15ms / delete 1.1-2.2ms; all <50ms.
- 100k cold scan: optimized best 7.21s (consecutive 7.2-7.6s), under the 8s target; Desktop first run was 109.3s and Defender can still push analyze up to 59s in some runs. See the top-level acceptance report.
- Browser 100k view (real 100,020-file graph, Edge WebGPU BC7 4096²): 2.65s load, 112fps fit-all, 149fps focused, 20MB VRAM.
- Archive history: top-bar 归档历史 lists transactions, supports status filters, full detail, restore confirmation (with diff preview) and restore; /api/archive/history, /api/archive/preview, /api/restore/preview.
- Desktop startup failure error page: if 127.0.0.1:47820 is not reachable within 3.6s the shell shows a Chinese diagnostic page (screenshots/18-tauri-error-page.png).
- MSI installer verified: silent per-user install (ALLUSERS=2 MSIINSTALLPERUSER=1 for non-admin shells), installed app starts its bundled daemon and loads the light table (screenshots/19-msi-installed-window.png).
- /api/meta?compact=1 omits the edge list and returns edge_count (35.7MB vs 114.6MB for the real 100k graph).
- --no-diff (with --no-watch) serves an existing DB snapshot without diffing roots on startup.
- API auth: POST mutations require X-LineageFS-Token; GET reads remain protected by loopback bind + Host/Origin guard.
- Release assets from v1.1.2 onward are built and published by GitHub Actions; v1.0.0/v1.1.0/v1.1.1 old assets were removed (release history retained with note).
- Still manual/deferred: human screen-reader walkthrough (see docs/LineageFS-人工无障碍验收清单.md) and full manual WCAG review; automated axe/AX/E2E checks pass.
