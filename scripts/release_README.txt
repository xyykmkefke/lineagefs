LineageFS v1.2.1 release bundle
================================

Contents
--------
- lineagefs-daemon.exe      Rust daemon (scan / serve / export / archive / restore / doctor [--fix] / compact / audit [--verify-backup/--restore-backup]; FTS5 search API; topology import API; watcher suppression)
- lighttable-web-dist/      Built WebGPU optical light table (served by daemon; v1.2.1 UI)
- demo_data/                120-file, 4-island demo corpus
- demo.db                   Demo SQLite WAL database (clean 120 files / 4 islands / 24 stacks / 436 edges; daemon can rescan)
- lineagefs-desktop.exe     Tauri v2 desktop shell (release build)
- LineageFS_1.2.1_x64-setup.exe  NSIS installer (bundles daemon, demo_data, web dist)
- LineageFS_1.2.1_x64_en-US.msi  MSI installer (bundles daemon, demo_data, web dist)
- LineageFS-portable-win64.zip   Portable zip (desktop + daemon + demo_data + web dist)
- SHA256SUMS.txt            SHA-256 checksums
- LICENSE                   MIT license
- CHANGELOG.md              v1.2.1 changelog
- sbom.cdx.json             CycloneDX 1.5 SBOM (Cargo + npm dependency inventory)
- lineagefs-daemon-linux-x64.tar.gz   Linux x86_64 CLI bundle (daemon + README/LICENSE/CHANGELOG; build from source for GUI)
- lineagefs-daemon-macos-x64.tar.gz   macOS x86_64 CLI bundle (daemon + README/LICENSE/CHANGELOG; build from source for GUI)
- docs/                     Chinese reports (including second/third-phase plans and acceptance reports)

Quick start
-----------
1. Open a terminal in this folder.
2. Run:
   lineagefs-daemon.exe serve --root demo_data --db demo.db --bind 127.0.0.1:47820 --web-dist lighttable-web-dist
3. Open http://127.0.0.1:47820/ in Edge/Chrome (WebGPU recommended; Canvas2D fallback works).
4. Optional desktop shell:
   lineagefs-desktop.exe
   The shell reuses a desktop-managed daemon, or starts its own on 127.0.0.1:47820
   (or the next free port if 47820 is occupied by a demo/foreign daemon) using
   %APPDATA%\ai.lineagefs.desktop\roots.json and lineagefs.db with the watcher on.

v1.2.1 highlights
------------------
- Contentless FTS5 storage: file_search and file_search_tri no longer duplicate content columns (content='' / contentless_delete=1); old databases migrate automatically on first open (drop/rebuild + compact). Real corpus (4202 files) DB size: 147.3 MB -> 97.4 MB (-33.9%) with search/trigram results unchanged.
- Automatic compact: Store::maybe_compact() checkpoints/vacuums when free pages >=256 and >=5%, or WAL >=8 MiB, after scans, root changes, rescan/reload, watcher deltas and startup diff.
- Desktop shell no longer silently attaches to the 47820 demo daemon: it detects demo/foreign daemons, starts its own daemon on the next free port with desktop roots.json + watcher, and navigates the window there; existing desktop daemons are reused.
- Demo daemon persistence: sync_local_release.py launches 47820 with demo-roots.json (--roots-config) and watcher enabled; /api/roots and /api/health expose persisted/roots_persisted/watching; the roots dialog warns when persistence is disabled.
- Version: 1.2.1 (Cargo workspace/Tauri/npm package-lock/installers).

v1.2.0 highlights
------------------
- Desktop onboarding and multi-root management: first launch opens a welcome dialog to choose local folders (Windows native folder picker or absolute path input), add/remove multiple roots, load bundled demo data, persist roots to `%APPDATA%\ai.lineagefs.desktop\roots.json`, rescan/rebuild the graph and reconfigure the watcher; the top-bar "索引目录" dialog manages roots at any time.
- Version-stack correction and organize suggestions: detach a file from a wrongly merged version stack (inspector button / `POST /api/stack/detach`), and open "整理建议" for duplicate-content groups, archivable old versions and naming suggestions (read-only advice; archive still goes through confirmation preview; physical files are never auto-renamed or moved).
- Dirty corpus / watcher soak (`scripts/soak_test.py`): corrupt containers, unicode/spaced/deep paths, duplicates, empty files, 64 KiB tail marker, ignored dirs, dynamic multi-root and watcher create/modify/delete cycles, rescan and doctor; runs in CI.
- FTS5 upgrades: 64 KiB text excerpt indexing and a trigram FTS5 table for substring/CJK matches (`fts5-trigram`), with automatic backfill for old databases and sync on scan/incremental/delete.
- Archive backup bundles: `audit --export-bundle <zip> --root <root>`, `--verify-bundle <zip>`, `--restore-bundle <zip> --root <root> [--apply]` back up archived bytes + manifest (size/sha256) and restore missing files/metadata with dry-run by default.
- Release hardening: CycloneDX 1.5 SBOM (`sbom.cdx.json`) included and validated; Linux/macOS CLI daemon tar.gz bundles built by release workflow; UI/daemon/desktop version badge check; release signing/notarization steps documented in `docs/RELEASE_SIGNING.md` (certificates/Apple account are external credentials and not included).
- Tests: E2E 67/67 WebGPU and forced Canvas2D; a11y includes roots and organize dialogs; store 9 / daemon 19 / core 24 / gpu 4 / bridge 3.

v1.1.12 highlights (retained)
-----------------------------
- Fixed async FTS5 search races: closing the search panel cancels in-flight debounced server search and ignores late responses; search filter chips stay mounted while async results update only the list and count.
- All v1.1.11 features below are retained.

v1.1.11 highlights (retained)
-----------------------------
- Archive self-heal: `doctor --fix` (dry-run) / `doctor --fix --apply` conservatively marks committed transactions restored when originals are back, restores missing originals from archived copies, and quarantines residual archived copies into `.lineage_archive/_residual/tx<id>/` without deleting files; unresolved conflicts are reported as unfixable.
- Archive backup verify/import drill: `audit --verify-backup <json>`, `audit --restore-backup <json>` (dry-run) and `--apply` validate `lineagefs-archive-audit/v1` structure, conflicts and on-disk state, and can import missing transaction metadata without moving physical files.
- FTS5 full-text search: `file_search` FTS5 virtual table indexes file name, URI, extension, keywords and text excerpt (first 16 KiB) with BM25 ranking; short/substring/Chinese fallback to LIKE; index stays in sync with scans/incremental updates and auto-backfills old DBs; new token-protected `GET /api/search?q=&group=&limit=`; Web search shows content snippets, matched fields and FTS5 engine label.
- Local version check (no cloud calls): Web UI status bar shows clickable `v<version>` badge comparing UI build version with daemon `/api/health.version` and warns on mismatch; desktop shell probes the bundled daemon binary `--version` at startup and logs mismatches; `window.__lineagefs.versionInfo` / `checkVersion()` are available for automation.
- Release hardening: `validate_release.py` now verifies portable zip inner binary/README hashes and contents of web dist/demo_data zips; fixed `package_release.py` ordering so portable zip includes README.txt; desktop-smoke CI asserts health version equals workspace version.
- Tests: E2E 63/63 in WebGPU and forced Canvas2D (version check, FTS search API/UI content search); store 7 / core 24 / gpu 4 / bridge 3 / daemon 17 (lib 1 + incremental 2 + cli 3 + server_api 11).

v1.1.10 highlights (retained)
----------------------------------
- Maintenance CLI: `doctor` (SQLite integrity_check, file/island/stack/edge stats, mounted root readability, archive audit, web dist/version report; JSON or text), `compact` (WAL checkpoint TRUNCATE + VACUUM with before/after DB bytes), `audit` (structured archive audit).
- Archive audit/export: store `audit_archive()` checks committed archived files, occupied original paths, restored residuals/missing originals, and unexpected statuses (restored transactions superseded by a later archive of the same paths are not false positives); daemon adds `GET /api/archive/audit` and `GET /api/archive/export?format=json|markdown`.
- Web archive audit UI: "导出审计 JSON" / "复制审计 Markdown" buttons, audit status count with role=status/aria-live, per-transaction issue badges and detail audit status/issues list.
- Security: every `/api/*` endpoint except `/api/health` now requires the local token (constant-time compare) via `X-LineageFS-Token` header, `lineagefs_token` cookie, or `?token=` query; `/api/health` sets an `HttpOnly; SameSite=Strict` cookie so the web UI's GET/thumbnail/raw requests authenticate automatically. WebSocket still requires `?token=`.
- Accessibility: archive preview dialog focus trap/focus restore (returns to the triggering archive button or archive-history fallback), Enter confirms / Esc cancels, aria-live polite preview body and archive count/search results; `prefers-reduced-motion: reduce` disables CSS animation/transition motion and makes Camera.animateTo/update snap instantly; automated axe-core + AX tree + reduced-motion checks pass (0 violations / 0 AX failures / 0 motion failures).
- Performance: Canvas2D tiny cards (<12px) use a cached average-color LOD via fillRect instead of per-card atlas drawImage; 500k Canvas2D mid-zoom 31.3 -> 96.2 fps, fit 45.0 / focused 150.8 / min-zoom 46.6 fps; WebGPU 500k 156–165 fps and 1M 144–165 fps with no page errors.
- CI/release hardening: release workflow resolves workspace version, rejects tag/version mismatch, runs `sha256sum -c` and `scripts/validate_release.py` (version alignment across Cargo/Tauri/npm/docs, required asset names, SHA256 completeness, daemon --version, daemon doctor on demo.db, binary/archive local-path leak scan) before upload/publish; macOS CI now also runs daemon lib/CLI/API tests; `scripts/sync_local_release.py` downloads, verifies, syncs, rescans demo.db, regenerates checksums, validates and restarts the local 47820 demo daemon; `scripts/package_release.py` derives version/installer names from Cargo.toml.
- Tests: E2E 60/60 in WebGPU and forced Canvas2D (archive audit API/UI, archive preview a11y/keyboard/restore, reduced motion, WebGPU culling, CSP/page errors); store 4 / core 24 / gpu 4 / bridge 3 / daemon 15 (lib 1 + incremental 2 + cli 2 + server_api 10); a11y 6 surfaces with TOTAL_VIOLATIONS=0, AX_TREE_FAILURES=0, MOTION_FAILURES=0.

v1.1.9 highlights (retained)
----------------------------
- Archive/restore diff preview: GET /api/archive/preview?stack_id= and GET /api/restore/preview?transaction_id=; Web "确认归档旧版本" dialog shows moves, sizes, original -> .lineage_archive paths and disables confirm when files are missing; restore confirmation embeds archived -> original path/size/conflict preview.
- Version alignment: Cargo workspace, Tauri config/lock, npm package/lock and installer names are now 1.1.9 (LineageFS_1.1.9_x64-setup.exe / LineageFS_1.1.9_x64-en-US.msi).
- CI: e2e job now also runs axe-core + Chromium AX tree checks (LINEAGEFS_A11Y_STRICT=1); new desktop-smoke job builds the debug Tauri shell, starts the daemon, closes the window and asserts daemon reclaim/port release; E2E increased to 54 checks.
- Canvas2D: inlined projection math, cached background gradient and dense-scene 1/2 (<10px) + 1/4 (<5px) sampling; 500k mid-zoom 16.5 -> 32.6 fps, min-zoom 18.1 -> 41.8 fps (same-machine debug daemon + headless Edge).
- Accessibility: new archive preview dialog audit; AX tree assertions (canvas/search/archive history/help/archive preview dialog/confirm button) 0 failures; manual Narrator checklist in docs.
- Store archive errors include path context and are redacted to <root> by the daemon; deterministic archive target suffixes keep preview target_path equal to actual archived_path.

Notes
-----
- Loopback only (127.0.0.1); no cloud calls.
- Scanning/watching/preview never modifies original files.
- Archive is explicit: old versions move to .lineage_archive/ with a rollback transaction log.
- API auth: all /api/* except /api/health require X-LineageFS-Token header, lineagefs_token cookie (set by /api/health; HttpOnly; SameSite=Strict), or ?token= query; missing/wrong token returns 401. Static assets and /api/health are reachable without a token.
- Browser 100k view (real 100,020-file graph, Edge WebGPU BC7 4096²): 2.65s load, 112fps fit-all, 149fps focused, 20MB VRAM.
- Archive history: top-bar 归档历史 lists transactions, supports status filters, audit export/status, full detail, restore confirmation (with diff preview) and restore; /api/archive/history, /api/archive/preview, /api/restore/preview, /api/archive/audit, /api/archive/export.
- Search: `/api/search?q=...&group=all|document|pdf|table|code|media|other&limit=20` uses FTS5 BM25 over name/URI/extension/keywords/text excerpt with LIKE fallback; UI shows snippets and matched fields.
- Version check: click the `v1.2.1` status-bar badge to re-check UI vs daemon version; no network/cloud calls are made.
- Release validation: `python scripts/validate_release.py --dir release` checks version alignment, SHA256SUMS, daemon --version/doctor and local-path leaks; `python scripts/sync_local_release.py` syncs a published release into ../release and restarts 47820.
- Release assets from v1.1.2 onward are built and published by GitHub Actions; old v1.0.0/v1.1.0/v1.1.1 assets with local build paths were removed (release history retained with note).
- Still manual/deferred: human screen-reader walkthrough (see docs/LineageFS-人工无障碍验收清单.md) and full manual WCAG review; automated axe/AX/E2E checks pass.
