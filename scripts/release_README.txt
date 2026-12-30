LineageFS v1.1.7 release bundle
================================

Contents
--------
- lineagefs-daemon.exe      Rust daemon (scan / serve / export / archive / restore; includes topology import API and watcher suppression)
- lighttable-web-dist/      Built WebGPU optical light table (served by daemon; v1.1.7 UI)
- demo_data/                120-file, 4-island demo corpus
- demo.db                   Demo SQLite WAL database (clean 120 files / 4 islands / 24 stacks / 430 edges; daemon can rescan)
- lineagefs-desktop.exe     Tauri v2 desktop shell (release build)
- LineageFS_0.1.0_x64-setup.exe  NSIS installer (bundles daemon, demo_data, web dist)
- LineageFS_0.1.0_x64_en-US.msi  MSI installer (bundles daemon, demo_data, web dist)
- LineageFS-portable-win64.zip   Portable zip (desktop + daemon + demo_data + web dist)
- SHA256SUMS.txt            SHA-256 checksums
- LICENSE                   MIT license
- CHANGELOG.md              v1.1.7 changelog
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

v1.1.7 highlights
-----------------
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
- Archive history: top-bar 归档历史 lists transactions, supports status filters, full detail, restore confirmation and restore; /api/archive/history.
- Desktop startup failure error page: if 127.0.0.1:47820 is not reachable within 3.6s the shell shows a Chinese diagnostic page (screenshots/18-tauri-error-page.png).
- MSI installer verified: silent per-user install (ALLUSERS=2 MSIINSTALLPERUSER=1 for non-admin shells), installed app starts its bundled daemon and loads the light table (screenshots/19-msi-installed-window.png).
- /api/meta?compact=1 omits the edge list and returns edge_count (35.7MB vs 114.6MB for the real 100k graph).
- --no-diff (with --no-watch) serves an existing DB snapshot without diffing roots on startup.
- Deferred in v1.1.3: aggressive sampling LOD, Canvas2D mid-zoom optimization, full WCAG/screen-reader audit, local API token auth, Tauri config CSP tightening (page meta CSP active).
- GitHub Actions was blocked by account billing during this release; assets were built locally and uploaded via GitHub API.
