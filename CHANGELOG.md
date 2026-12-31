# Changelog

本项目遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 风格；版本号对应 Git 标签。

## Unreleased

### Changed

- **工程收尾：移除 macOS 适配**：按明确范围决定 macOS 不做适配；移除 `ci.yml` 的 `macos` job、`release.yml` 的 `macos-cli` job 与 `lineagefs-daemon-macos-x64.tar.gz` 上传、validator 的 macOS 资产要求，以及 release README/签名文档中的 macOS CLI 与公证说明。后续发布只包含 Windows 桌面安装包/portable zip 与 Linux CLI daemon 包；已发布的 v1.2.1 历史资产保留不动。

## v1.2.1 — 2026-12-31

### Changed

- **FTS5 改为 contentless 存储，真实语料 DB 体积下降约 34%**：`file_search` 与 `file_search_tri` 使用 `content='' / contentless_delete=1`，不再重复保存文件名/路径/关键词/文本摘要副本；检索结果与摘要仍来自 `files`/`file_features`。旧 DB 首次打开自动检测并迁移（drop/rebuild 双 FTS 索引后 compact）。真实语料（本机 Documents 目录，4202 文件）实测 `147,308,544 → 97,415,168` 字节（-33.9%），FTS/trigram 查询结果正常。
- **自动 compact**：新增 `Store::maybe_compact()`，当空闲页 ≥256 且占比 ≥5%，或 WAL ≥8 MiB 时执行 `wal_checkpoint(TRUNCATE) + VACUUM`；在扫描、根目录变更、rescan/reload、watcher 增量与启动 diff 后自动检查，避免长期使用后 DB/WAL 膨胀。
- **桌面壳与 47820 demo daemon 解耦**：桌面壳启动时探测 47820 及邻近端口；若 47820 被 demo/其他 daemon 占用，自动选择空闲端口启动自己的 daemon（使用 `%APPDATA%\ai.lineagefs.desktop\roots.json` 与 `lineagefs.db`，watcher 开启）并把窗口导航到该端口；若已存在桌面 daemon 则复用。修复直接启动桌面版时误连 demo daemon、导致目录修改不持久化且 watcher 不工作的问题。
- **演示 daemon 持久化与 watcher**：`sync_local_release.py` 启动 47820 demo 时生成 `demo-roots.json` 并传入 `--roots-config`，同时启用 watcher；`/api/roots` 与 `/api/health` 新增 `persisted` / `roots_persisted` / `watching`；Web“索引目录”对话框在 daemon 未启用配置持久化时显示明确警告。
- 版本号统一为 `1.2.1`（Cargo workspace/Tauri/npm package-lock/安装包名 `LineageFS_1.2.1_x64-setup.exe` / `LineageFS_1.2.1_x64_en-US.msi`）。

### Tests

- store 10 项（新增旧 FTS schema → contentless 自动迁移测试）；daemon 19 / core 24 / gpu 4 / bridge 3 通过；`scripts/check.sh`、`soak_test.py` 通过。
- E2E WebGPU 67/67、Canvas2D 67/67；a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`；桌面壳在 47820 被 demo 占用时自动在 47821 启动并保持 `roots_persisted=true / watching=true` 已实测。
- 真实语料迁移与检索复验（4202 文件，DB 147.3 MB → 97.4 MB）。

## v1.2.0 — 2026-12-31

### Added

- **桌面端真实目录引导与多根管理**：daemon 根目录改为运行时可配置（`GET /api/roots`、`POST /api/roots`、`POST /api/roots/pick`、`POST /api/roots/demo`），支持多根目录、Windows 原生文件夹选择器、演示数据一键加载、`--roots-config` 持久化与 watcher 动态重配；桌面壳从 `%APPDATA%\ai.lineagefs.desktop\roots.json` 读取根目录并在首次启动进入引导；Web 顶栏新增“索引目录”对话框（首次欢迎引导、添加/移除根目录、选择文件夹、加载演示数据、保存并重建索引）。
- **版本栈纠错与整理建议**：store 新增 `detach_from_stack(file_id)`，`POST /api/stack/detach` 与检视器“从版本栈分离”按钮可纠正误合并的版本栈并重建血缘；`GET /api/organize/suggestions` 返回重复内容组、可归档旧版本栈与命名建议，Web 新增“整理建议”对话框（只读建议、不自动修改/重命名磁盘文件，归档走确认预览）。
- **脏数据与 watcher 长时 soak**：`scripts/soak_test.py` 生成损坏容器、Unicode/空格/深层路径、重复内容、空文件、64 KiB 级大文本尾部标记、忽略目录与多根目录，验证初始扫描、FTS 尾部/子串/中文检索、整理建议、动态多根、watcher 创建/修改/删除循环、rescan 与 doctor；CI e2e job 执行。
- **FTS5 扩展**：文本摘要索引上限 16 KiB → 64 KiB；新增 `file_search_tri`（trigram tokenizer）用于子串/中文/非词首匹配（`engine=fts5-trigram`），旧 DB 自动回填，扫描/增量/删除/重建同步维护双表；Web 显示 `FTS5 子串` 标签。
- **归档完整备份包**：CLI 新增 `audit --export-bundle <zip> --root <root>`、`--verify-bundle <zip>`、`--restore-bundle <zip> --root <root> [--apply]`；zip 含 `manifest.json`（审计、事务、文件 size/sha256）与 `archive/` 归档字节；校验哈希与条目；恢复默认 dry-run，`--apply` 恢复缺失归档文件（不覆盖冲突）并导入缺失事务元数据。
- **发布加固与跨平台 CLI**：`scripts/generate_sbom.py` 生成 CycloneDX 1.5 SBOM（Cargo + npm 组件，当前 402 项），打包并随 release 发布、由 validator 校验；release workflow 新增 `linux-cli` / `macos-cli` job，发布 `lineagefs-daemon-linux-x64.tar.gz` 与 `lineagefs-daemon-macos-x64.tar.gz`；`package_release.py` 支持 `LINEAGEFS_EXTRA_ASSETS`；版本徽章同时检测 UI / daemon / 桌面壳 `desktop_version`。
- **发布签名与更新说明**：新增 `docs/RELEASE_SIGNING.md` / `LineageFS-发布签名与更新说明.md`，记录 Authenticode、GPG/Sigstore、macOS 公证接入步骤与零云端本地更新流程。

### Changed

- E2E 增至 **67 项**：新增 `roots-api`、`search-trigram-api`、`roots-dialog`、`organize-dialog`；a11y 审计新增“索引目录”“整理建议”对话框与 AX 断言。
- 版本号统一为 `1.2.0`（Cargo workspace/Tauri/npm package-lock/安装包名 `LineageFS_1.2.0_x64-setup.exe` / `LineageFS_1.2.0_x64_en-US.msi`）。
- 发布必需资产新增 `sbom.cdx.json`、`lineagefs-daemon-linux-x64.tar.gz`、`lineagefs-daemon-macos-x64.tar.gz`；桌面 GUI 安装包仍为 Windows x86_64，Linux/macOS 当前提供 CLI daemon 包。

### Tests

- store 9 项（新增 trigram/64KiB 尾部检索、detach 与 organize 报告）；daemon 19 项（lib 2 含 archive bundle roundtrip + incremental 2 + cli 3 + server_api 12，新增 roots/organize/detach API 测试）；core 24 / gpu 4 / bridge 3。
- E2E：WebGPU 67/67、Canvas2D 67/67；a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`（含 roots/organize 对话框）；`scripts/soak_test.py` 全部检查通过；SBOM 生成校验通过。

## v1.1.12 — 2026-12-31

### Fixed

- 修复搜索异步竞态：FTS5 服务端响应在 Enter/Escape/点击选中/点击外部关闭搜索面板后返回，会把已关闭的结果面板重新打开，导致 `search-keyboard-enter` E2E 偶发失败（CI Canvas2D job）。现在关闭搜索面板时取消在途防抖/请求并使响应序号失效，且响应到达时若面板已隐藏则忽略；同时将搜索筛选头与结果列表分离渲染，服务端结果返回时只更新列表与计数，不再重建筛选按钮，避免点击筛选瞬间按钮被重绘导致点击丢失；WebGPU 与重复 Canvas2D E2E 稳定 63/63。

### Changed

- 版本号统一为 `1.1.12`（Cargo workspace/Tauri/npm package-lock/安装包名 `LineageFS_1.1.12_x64-setup.exe` / `LineageFS_1.1.12_x64_en-US.msi`）。

### Tests

- E2E：WebGPU 63/63、Canvas2D 63/63（连续重复 3 次）；a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`；发布产物复验 63/63。

## v1.1.11 — 2026-12-31

### Added

- 归档自愈：store 新增 `repair_archive(dry_run)`，CLI 新增 `doctor --fix`（默认 dry-run）与 `doctor --fix --apply`；保守修复范围包括：committed 事务归档文件缺失但原文件已在原位时标记 restored 并修正 files 表；restored 事务原文件缺失但归档文件存在时移回原路径；restored 事务原文件存在但残留归档副本时移入 `.lineage_archive/_residual/tx<id>/`（不删除文件）；其余冲突/双缺失列为 unfixable。
- 归档备份校验与恢复演练：store 新增 `sync_archive_backup(backup, apply)`；CLI 新增 `audit --verify-backup <json>`、`audit --restore-backup <json>`（默认 dry-run）与 `--apply`；校验 `lineagefs-archive-audit/v1` 格式、事务/移动结构、与现有事务冲突、磁盘路径状态，并可仅导入缺失事务元数据（不移动物理文件）。
- FTS5 全文检索：SQLite `file_search` FTS5 虚拟表（`unicode61 remove_diacritics 2`）索引文件名/URI/扩展名/关键词/文本摘要（前 16 KiB）；store 新增 `search_files(query, limit, kinds)`，支持 BM25 排序、字段匹配标记、内容摘要 snippet，短查询或子串/中文无 FTS 命中时回退 LIKE；索引在 `replace_graph`、`upsert_file(s)`、`delete_file` 与增量更新时同步，打开旧 DB 时自动回填。
- daemon 新增 `GET /api/search?q=&group=all|document|pdf|table|code|media|other&limit=`（受 token 保护），返回 `engine`（`fts5-unicode61` / `like-fallback`）、`total`、`hits`。
- Web 搜索接入 FTS5：输入即时本地结果 + 60ms 防抖服务端检索更新，结果项显示内容摘要片段与命中字段（文件名/关键词/内容等），筛选 chips 传给服务端按 kind 分组过滤，保留键盘导航/高亮/空结果提示。
- 版本检查（纯本地，无云端调用）：Vite 构建注入 `__APP_VERSION__`；状态栏新增可点击 `v<version>` 版本徽章，加载时与 `GET /api/health.version` 比较，一致显示“版本一致”，不一致显示红色徽章并 Toast 警告；`window.__lineagefs.versionInfo` / `checkVersion()` 可供自动化检查；桌面壳启动时探测同目录 daemon 二进制的 `--version`，与桌面壳版本不一致时输出警告。
- 发布加固：`validate_release.py` 新增压缩包一致性校验（portable zip 内 daemon/desktop/README 哈希与顶层一致、含 web dist 与 demo_data；`lighttable-web-dist.zip` 含 `dist/index.html`；`demo_data.zip` 非空）；修复 `package_release.py` 中便携 zip 在 README.txt 复制之前构建导致缺少 README 的缺陷；`desktop-smoke` CI 增加 daemon 健康版本与 workspace 版本一致性断言。

### Changed

- E2E 增至 **63 项**：新增 `version-check`、`search-api-fts`、`search-content-fts`；`search-filters` 断言 FTS5 引擎与摘要/匹配字段展示。
- 版本号统一为 `1.1.11`（Cargo workspace/Tauri/npm package-lock/安装包名 `LineageFS_1.1.11_x64-setup.exe` / `LineageFS_1.1.11_x64_en-US.msi`）。

### Tests

- `cargo test -p lineagefs-store --lib`：7 项（新增 `archive_repair_dry_run_and_apply`、`archive_backup_verify_and_import`、`fts5_search_index_and_sync`，含 quarantine 残留归档副本断言）。
- `cargo test -p lineagefs-daemon --lib --tests`：17 项（lib 1 + incremental 2 + cli 3 + server_api 11，新增 doctor --fix/备份 CLI 测试与 `/api/search` 分组测试）。
- E2E：WebGPU 63/63、Canvas2D 63/63；a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`；发布产物复验 63/63。

## v1.1.10 — 2026-12-31

### Added

- 维护 CLI：`lineagefs-daemon doctor --root ... --db ... [--web-dist ...] [--json]` 输出 SQLite `integrity_check`、文件/岛屿/栈/边统计、挂载根可读性、归档审计、web dist 与版本检查（错误/警告分类，存在 error 时退出非零）；`compact --db ... [--json]` 执行 WAL checkpoint(TRUNCATE) + `VACUUM` 并报告前后 DB 字节数；`audit --db ...` 输出结构化归档审计 JSON。
- store 新增 `audit_archive()` 与 `ArchiveAudit` / `ArchiveAuditIssue`：检查 committed 事务归档文件缺失、原路径被占用，restored 事务归档残留/原文件缺失，以及未知状态；被后续 committed 事务重新归档同一路径的历史 restored 事务不会误报。
- daemon 新增只读 `GET /api/archive/audit` 与 `GET /api/archive/export?format=json|markdown`（含事务/moves/审计摘要，Markdown 供人读）。
- Web 归档历史面板新增“导出审计 JSON / 复制审计 Markdown”按钮、审计状态计数（`role="status" aria-live="polite"`）、事务审计问题徽章与详情“审计状态/问题列表”；搜索结果区域保留 `aria-live="polite"` 并纳入 E2E 断言。
- 无障碍：归档预览对话框焦点陷阱与焦点归还（优先回到触发的“归档旧版本”按钮，否则回退到“归档历史”按钮）、`Enter` 确认 / `Esc` 取消键盘流程；`prefers-reduced-motion: reduce` 下 CSS 动画/过渡关闭（0.01ms）且 `Camera.animateTo/update` 直接到位；a11y 审计新增 reduced-motion 场景。
- 发布脚本：`scripts/validate_release.py`（版本对齐 Cargo/Tauri/npm/docs、必需资产名、SHA256SUMS 完整性与全部摘要、`lineagefs-daemon --version`、`doctor` 校验 demo.db、二进制/压缩包本地路径泄漏扫描）；`scripts/sync_local_release.py`（下载/上游校验和解包/重扫 demo.db/文档同步/重算校验和/验证/重启 47820 一键同步）；release workflow 增加版本解析、tag 与版本一致性检查、`sha256sum -c` 与 validate_release 步骤，发布文件名动态取版本。
- CI：macOS job 扩展运行 `cargo test -p lineagefs-daemon --lib --tests`；`scripts/package_release.py` 从 `Cargo.toml` 动态读取版本与安装包名并清理旧版本安装包。

### Changed

- 安全模型：除 `/api/health` 与静态资源外，所有 `/api/*` GET 与 POST 均要求本地 token（`X-LineageFS-Token` header、`lineagefs_token` cookie 或 `?token=` query，常量时间比较）；`/api/health` 放行并设置 `Set-Cookie: lineagefs_token=...; Path=/; HttpOnly; SameSite=Strict`，Web UI 的 GET/缩略图/raw/QuickLook 自动携带同源 cookie；WebSocket 仍校验 `?token=`。
- Canvas2D：对屏幕尺寸 `<12px` 的卡片改用缓存的图集平均色 `fillRect` LOD（按 UV 区域缓存，避免每卡片 `drawImage`）；500k 同机对照 mid-zoom 31.3 → 96.2 fps、fit-all 45.0、focused 150.8、min-zoom 46.6 fps；WebGPU 500k（fit 163.0 / mid 165.0 / focused 161.4 / min 156.1）与 1M（fit 159.1 / mid 163.4 / focused 165.0 / min 144.2）无回归、零页面错误。
- E2E 增至 **60 项**：新增 `archive-audit-api` / `archive-audit-ui` / `archive-preview-a11y` / `archive-preview-focus-restore` / `prefers-reduced-motion` / `webgpu-culling`，归档详情增加审计状态断言，`archive-preview-confirm` 改走焦点 + `Enter` 键盘确认。
- 文档：README、`scripts/release_README.txt`、人工无障碍验收清单与第三阶段验收报告同步 v1.1.10；版本号统一为 `1.1.10`（Cargo workspace/Tauri/npm package-lock/安装包名 `LineageFS_1.1.10_x64-setup.exe` / `LineageFS_1.1.10_x64_en-US.msi`）。

### Fixed

- 归档审计对“还原后再次归档同一路径”的 restored 事务误报 `restored_archived_residual` / `restored_original_missing`：审计现在跳过被当前 committed 事务覆盖的历史 restored 路径，并新增 store 回归断言。
- 模态焦点归还在触发元素不可用（如上下文菜单/`el.click()`）时回退到对应顶栏按钮，避免关闭对话框后焦点丢失。

### Tests

- `cargo test -p lineagefs-store --lib`：4 项（含 restore→re-archive 后 audit ok 断言）；`cargo test -p lineagefs-daemon --lib --tests`：15 项（lib 1 + incremental 2 + cli 2 + server_api 10，新增 GET token/health Set-Cookie/audit/export/doctor/compact/audit CLI 测试）；core 24 / gpu 4 / bridge 3。
- E2E：WebGPU 60/60、强制 Canvas2D 60/60（含同一 daemon 重复运行审计一致性）；a11y：`TOTAL_VIOLATIONS=0`、`AX_TREE_FAILURES=0`、`MOTION_FAILURES=0`（初始页 + 快捷键/导入/归档历史/归档预览 + reduced motion 6 个场景）。
- 发布前校验：`release/` v1.1.9 基线通过 `validate_release.py` 的版本/哈希/路径扫描（旧 daemon 无 doctor 命令除外）；v1.1.10 发布后由 release workflow 执行 `sha256sum -c` + `validate_release.py` 并同步本地 release。

## v1.1.9 — 2026-12-30

### Added

- 归档/还原 diff 预览：store 新增 `preview_archive_old_versions` / `preview_restore_archive`；daemon 新增 `GET /api/archive/preview?stack_id=` 与 `GET /api/restore/preview?transaction_id=`（只读、路径根校验、错误脱敏）；Web 新增“确认归档旧版本”对话框（摘要 + 文件清单 + 大小 + 原始/目标路径 + 缺失禁用确认）与还原确认条内嵌路径变化/大小/冲突预览。
- 版本号统一为 `1.1.9`：Cargo workspace、Tauri 配置与 Cargo.lock、npm package/lock、安装包文件名 `LineageFS_1.1.9_x64-setup.exe` / `LineageFS_1.1.9_x64_en-US.msi` 与 release workflow 同步。
- CI：`e2e` job 在 daemon 启动后追加 `LINEAGEFS_A11Y_STRICT=1 npm run a11y`；新增 `desktop-smoke` job（`windows-latest` 构建 debug daemon + Tauri 桌面壳，启动后验证 `/api/health`，发送窗口关闭并断言子 daemon 回收/端口释放）。
- 无障碍：`a11y-audit.mjs` 增加归档预览对话框审计与 Chromium Accessibility Tree 断言（画布/搜索/归档历史/快捷键/归档预览 dialog/确认按钮），输出 `AX_TREE_FAILURES`；新增 `LineageFS-人工无障碍验收清单.md`（Narrator 逐项听测清单）。
- 归档/还原 store 错误补充路径上下文（`failed to create archive directory ...` / `failed to move ... to ...` / `failed to restore ... to ...`），经 daemon `redact_roots` 脱敏为 `<root>`。

### Changed

- Canvas2D 优化：渲染循环内联 `worldToScreen` 计算避免每卡片数组分配、缓存背景径向渐变、dense 场景（>2000 实例）对 `<10px` 卡片 1/2 采样、`<5px` 卡片 1/4 采样（demo 小图不触发）；500k Canvas2D 同机对照：mid-zoom 16.5 → 32.6 fps（约 2×）、fit-all 40.9 → 43.8、focused 109.7 → 139.6、min-zoom 18.1 → 41.8 fps（本机 debug daemon + headless Edge）。
- E2E 增至 **54 项**：新增 `archive-preview` / `archive-preview-cancel` / `archive-preview-confirm` / `archive-restore-preview`；归档种子改走 UI 预览确认流程，还原确认等待预览加载后再点击。

### Fixed

- 归档目标文件重名时改用确定性后缀（`__1`、`__2`…），使预览 `target_path` 与实际归档路径一致。

### Tests

- store 3 项（含归档/还原预览与目标路径一致性断言）；daemon 11 项（lib 1 + incremental 2 + server_api 8：新增 `archive_and_restore_preview_roundtrip`、`archive_error_redacts_mounted_root`）；core 24 / gpu 4 / bridge 3。
- E2E WebGPU 54/54、Canvas2D 54/54；a11y：初始页 + 快捷键/导入/归档历史/归档预览 5 个界面 `TOTAL_VIOLATIONS=0`、`AX_TREE_FAILURES=0`。
- `cargo check --workspace` 0 warning；`npm ci --dry-run` 通过。

## v1.1.8 — 2026-12-30

### Added

- CI 新增 `e2e` job（`windows-latest`）：构建 debug daemon 与 demo 数据，扫描并启动 daemon，在 `LINEAGEFS_FORCE_CANVAS2D=1` 下自动运行 50 项 E2E；headless 软件 Canvas2D 环境下 `LINEAGEFS_MIN_FPS=1`（其余断言与本地一致）。
- CI 新增 `macos` job（`macos-15-intel`）：`cargo check --workspace` + core/store 测试。
- 所有 `POST /api/*` 变更接口要求 `X-LineageFS-Token`（值来自 `/api/health` 的 `ws_token`，常量时间比较）；Web 客户端自动携带，E2E 直连 POST 同步适配。
- `redact_roots` 错误脱敏：handler 错误响应、`index_error` 事件与导入越界提示不再泄露挂载根绝对路径，统一替换为 `<root>`。
- WebGPU 小卡片采样 LOD：屏幕尺寸 <2.2px 的卡片按 1/4 采样绘制，500k/1M fit-all 与 min-zoom 提升。

### Fixed

- E2E `context-menu` 步骤等待相机动画结束与菜单可见（`waitForFunction`），避免 headless 软件 Canvas2D 低帧率下右键命中漂移导致偶发 0 items。

### Changed

- 清理 GitHub Release `v1.0.0` / `v1.1.0` / `v1.1.1` 的旧构建资产（含本地构建路径，非密钥），保留 release 历史并在正文标注改用最新 CI 产物。
- 本地 `release/` 同步至最新 CI 干净产物并重新扫描本地 `demo.db`；更新 README、release README 与验收报告。

### Tests

- `cargo test -p lineagefs-daemon --lib --tests`：lib 1（`redact_roots`）+ incremental 2 + server_api 6（新增 `post_requires_matching_api_token`）全部通过。
- E2E WebGPU 50/50、Canvas2D 回退 50/50 通过；`npm run a11y` TOTAL_VIOLATIONS=0。
- 500k WebGPU：fit 103.7 / mid 137.6 / focused 110.2 / min-zoom 102.2 fps；1M：fit 100.7 / mid 98.5 / focused 115.9 / min-zoom 124.0 fps（本机 debug daemon + headless Edge）。

## v1.1.7 — 2026-12-30

### Added

- `e2e/a11y-audit.mjs` 与 `npm run a11y`：引入 `axe-core` 4.14.1（devDependency），按 WCAG 2A/2AA 审计初始页、快捷键帮助、导入对话框、归档历史对话框；`LINEAGEFS_A11Y_STRICT=1` 时有违规返回非零。

### Fixed

- 归档历史筛选按钮 `role="tab"` 缺少 `role="tablist"` 父级（axe `aria-required-parent` critical）：`#archive-filters` 增加 `role="tablist" aria-label="归档状态筛选"`。

### Tests

- `npm run a11y`：初始页 passes=22 violations=0；快捷键帮助 passes=22 violations=0；导入对话框 passes=22 violations=0；归档历史 passes=24 violations=0；TOTAL_VIOLATIONS=0。
- E2E 保持 50/50 通过；发布 `v1.1.7`（标签触发 Release workflow 自动发布）。

## v1.1.6 — 2026-12-30

### Added

- E2E 支持 `LINEAGEFS_FORCE_CANVAS2D=1` 强制 Canvas2D 回退模式；WebGPU 与 Canvas2D 均 50/50 通过（Canvas2D 模式 `backend=canvas2d`、VRAM 4 MB）。

### Changed

- Tauri `app.security.csp` 从 `null` 收紧为与页面 meta CSP 一致：`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self' ws: wss:; font-src 'self' data:; object-src 'none'; base-uri 'self'; frame-src 'none'`。
- 发布 `v1.1.6`（标签触发 Release workflow 自动发布）。

### Tests

- E2E WebGPU：50/50；E2E Canvas2D 回退：50/50（含 CSP、无障碍、归档/导入/QuickLook 全部通过）。

## v1.1.5 — 2026-12-30

### Changed

- `Canvas2DRenderer` 对屏幕尺寸 <2px 的极小卡片按 1/8 采样绘制 1.5px 点阵（`rgba(150,190,240,0.55)`），避免 500k fit-all 整片空白，同时保持交互帧率；<0.4px 仍跳过。
- 500k Canvas2D 回退压测：fit-all 48.3 fps / mid-zoom 20.3 fps / focused 159.7 fps / min-zoom 48.5 fps。
- 发布 `v1.1.5`（标签触发 Release workflow 自动发布）。

### Tests

- E2E 50/50 通过（WebGPU 路径）；Canvas2D 500k 压测脚本实跑无页面错误。

## v1.1.4 — 2026-12-30

### Changed

- `Canvas2DRenderer` 小卡片快速路径：屏幕尺寸 <28px 的卡片跳过 `save`/`roundRect`/`clip`/`restore`，直接 `drawImage`，仅高亮或版本栈卡片绘制简单描边；普通小卡片不再绘制低对比边框。
- 500k Canvas2D 回退压测：mid-zoom 约 2 万卡片从 2.8 fps 提升到 15.8 fps（约 5.6×）；focused 99 fps；fit-all/min-zoom 仍跳过 <2px 卡片（65.2 / 120.3 fps 背景）。
- E2E 保持 50/50 通过；发布 `v1.1.4`（标签触发 Release workflow 自动发布）。

## v1.1.3 — 2026-12-30

### Added

- 页面 meta CSP：`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self' ws: wss:; font-src 'self' data:; object-src 'none'; base-uri 'self'; frame-src 'none'`；E2E 新增 `no-csp-errors` 断言，总数 50 项。
- `bench-500k.mjs` 支持 `LINEAGEFS_SYNTHETIC=1000000` 与 `LINEAGEFS_FORCE_CANVAS2D=1`；新增 1M WebGPU 与 500k Canvas2D 回退压测数据。

### Changed

- 1M WebGPU 合成视图：fit-all 80.5 fps / mid-zoom 152.4 fps / focused 163.4 fps / min-zoom 85 fps；注入 46.9 ms；实例缓冲 48 MB。
- 500k Canvas2D 回退：fit-all/min-zoom 跳过 <2px 卡片（97.7 / 123.8 fps 背景）；mid-zoom 约 2 万卡片仅 2.8 fps；focused 154.4 fps。记录为已知限制。
- 发布 `v1.1.3`（标签触发 Release workflow 自动构建与发布）。

### Tests

- E2E：50/50 通过（含 `no-csp-errors`、`no-page-errors`）。
- 1M WebGPU 与 500k Canvas2D 压测脚本实跑通过。

## v1.1.2 — 2026-12-30

### Added

- 公开仓库迁移：Git 历史与当前树清理个人路径/邮箱（提交作者、提交者、标签作者统一为 `Deckard <xyykmkefke@users.noreply.github.com>`）；本地保留改写前备份。
- `release.yml` 在打包前用 release daemon 扫描 `demo_data` 生成干净 `demo.db`，纳入 `SHA256SUMS.txt` 与发布资产；开启自动 release notes 与 `fail_on_unmatched_files`。
- `ci.yml` 增加 `workflow_dispatch` 与 `contents: read`；`bench-100k.yml` 增加 `contents: read`。

### Changed

- `package_release.py` 强制 stdout UTF-8，修复 Windows Runner 上 cp1252 打印中文文件名导致的 `UnicodeEncodeError`。
- 尝试新增 `macos-latest` CI job；GitHub 托管 macOS arm64 Runner 因容量限制 15 分钟无法分配（`The job was not acquired by Runner of type hosted`），已移除该 job 以保持 CI 绿灯。
- 公开后 GitHub Actions 账单阻塞解除：`ci.yml` 在标准 Runner 上通过；`v1.1.2` 由 Release workflow 自动构建并发布 12 个资产（`windows-release` 12m48s，全部步骤成功）。

### Tests

- CI：`rust` / `web` / `tauri-check` 全部成功。
- 下载 `v1.1.2` 的 `SHA256SUMS.txt` / `demo.db` / `lineagefs-daemon.exe` / `lineagefs-desktop.exe` 抽检 `sha256sum -c --ignore-missing` 全部 OK；二进制无 `Users.ASUS` 路径，`demo.db` 路径为 `D:\a\lineagefs\lineagefs\demo_data\...`。

## v1.1.1 — 2026-12-30

### Added

- 安全：`guard_local_request` 中间件，Host 必须为回环（`127.0.0.1`/`localhost`/`[::1]`），Origin（若存在）必须为回环或 Tauri origin，否则 403。
- 安全：`canonical_under_roots` 规范化路径校验，覆盖 `raw`/`thumbnail`/`open`/`archive`/`restore`/`atlas`；拓扑导入拒绝挂载根之外的路径。
- 无障碍：画布/搜索框/小地图/上下文菜单/QuickLook/归档历史/导入与快捷键对话框 ARIA 语义与 `aria-labelledby`；toasts `aria-live`；焦点可见轮廓。
- 无障碍：快捷键帮助、导入对话框、归档历史打开聚焦、Tab 焦点循环、关闭归还焦点。
- `packages/lighttable-web/e2e/bench-500k.mjs`：500k 合成实例 WebGPU 压测脚本。
- `LineageFS-第二阶段补充验收报告.md` 与仓库 `docs/` 副本。

### Changed

- 移除 `CorsLayer::permissive()`，改为回环 Host/Origin 守卫；本地 API 不再允许任意外部网页跨域读取。
- Windows 打开文件从 `cmd /C start "" <path>` 改为 `explorer <path>`；`/api/open` 成功响应不再返回绝对路径，失败返回通用错误；`/api/raw` 缺失文件返回通用 `file not found`。
- `WebGPURenderer` 新增 CPU 视口裁剪与亚像素 LOD 保护：可见实例 ≤ 总数 75% 时仅绘制可见实例，否则全量绘制；相机未变化时复用缓存。
- E2E 从 42 项扩至 49 项，新增 `a11y-landmarks`、`a11y-help-focus-trap/restore`、`a11y-import-focus-trap/restore`、`a11y-archive-focus-trap/restore`。
- daemon 集成测试从 5 项增至 7 项（新增 `import_topology_rejects_paths_outside_roots`、`guard_blocks_non_loopback_host_and_origin`）。
- 发布产物刷新为 v1.1.1：新 daemon、Web dist、Tauri 桌面壳/NSIS/MSI、便携 zip、SHA256SUMS。
- 仓库转为公开：Git 历史与当前树已清理个人路径/邮箱（提交作者统一为 GitHub noreply）；`ci.yml` 增加 `workflow_dispatch` 与 `contents: read`，`bench-100k.yml` 增加 `contents: read`。

### Fixed

- 拓扑导入后 `thumbnail`/`atlas` 可读取任意本地路径、`archive`/`restore` 可移动任意本地路径的问题：导入校验 + 路由规范化校验双重限制。
- 符号链接逃逸：路径字符串位于挂载根内但真实目标在根外时，规范化校验拒绝读取/移动。
- 对话框缺少焦点管理与焦点归还、画布/搜索/对话框缺少 ARIA 语义的问题。

### Tests

- `cargo check --workspace`：0 warning。
- Rust 测试：core 24 / store 3 / daemon 7 / gpu 4 / bridge 3 通过；accuracy 5/5。
- E2E：49/49 通过（release demo 47820，WebGPU 165fps / 20MB；结束状态 120/4/24/430）。
- 500k 合成 WebGPU 压测（500,000 实例 / 24 MB 缓冲）：fit-all 86.8 fps、mid-zoom 140.9 fps、focused 159.8 fps、min-zoom 78.2 fps；旧 v1.1.0 对照 82.8 / 85.1 / 101.6 / 85.2 fps。
- Tauri 关闭回收：临时端口 47823 启动 release 桌面壳，关闭窗口后桌面壳与子 daemon 均退出、端口释放。
- 安全 curl 复测：normal health 200 / evil host 403 / evil origin 403 / loopback origin 200。

### Known limitations / deferred

- 1M 规模压测、500k Canvas2D 回退压测、更激进的采样 LOD 未做。
- 本地 HTTP API 仍无 token（依赖回环 + Host/Origin 守卫）；Tauri `security.csp` 仍为 `null`；部分 store 错误可能携带路径。
- 未做完整 WCAG 逐项审查与屏幕阅读器实测。
- GitHub Actions 仍受账户账单阻塞；`v1.1.1` 资产通过本地构建 + GitHub API 手动上传。

## v1.1.0 — 2026-12-30

### Added

- 归档体验：归档事务详情展开完整 `moves`（原路径 → 归档路径、文件 ID、移动时间）、6 项摘要、扩展名分布、复制路径/事务摘要；还原确认条（取消/确认）；状态筛选（全部 / 可还原 / 已还原）。
- 搜索体验：7 个 kind 筛选 chips（全部/文档/表格/演示/PDF/代码/文本/图片/数据/其他按 FileKind 归并）、结果计数与匹配高亮、↑/↓/Enter/Esc 键盘导航、`/` 聚焦搜索。
- 快捷键帮助浮层：`?` 或侧栏按钮打开，列出 10 条快捷键，Esc 关闭。
- 拓扑导入闭环：store `validate_topology` / `import_topology` 与 `ImportSummary`；daemon `POST /api/import/topology`（支持直接拓扑或 `{topology}` 包装，64MB body 限制）；Web 导入对话框（文件选择、6 项预览、警告、取消、无效 JSON 错误、确认导入、刷新 + fitAll）。
- 一键检查脚本 `scripts/check.sh`：`cargo check --workspace`、core/store/daemon/gpu/bridge 测试、accuracy 门、Web build、daemon 可达时运行 E2E。
- 第二阶段中文文档：`docs/LineageFS-第二阶段15小时自主工作计划.md`、`docs/LineageFS-第二阶段验收报告.md`；截图 20–24（归档详情、还原确认、搜索筛选、快捷键帮助、导入预览）。
- store/daemon 测试：`topology_import_roundtrip_and_validation`、`import_topology_replaces_graph_and_validates` 等，store 3 项 / daemon 5 项通过。

### Changed

- E2E 从 19 项扩至 42 项：搜索筛选/键盘、快捷键帮助、导出拓扑、导入预览/取消/非法 JSON、归档详情/取消/确认还原/筛选、无页面错误。
- 发布产物刷新：新 release daemon 含拓扑导入与 watcher 抑制；Web dist 含第二阶段 UI；重建 Tauri 桌面壳、NSIS/MSI 安装包、便携 zip 与 `SHA256SUMS.txt`；发布 `v1.1.0`。
- README 更新第二阶段功能、API、验收记录、已知限制与迭代记录；release README/CHANGELOG 同步。

### Fixed

- 归档/还原后图漂移：归档/还原在 store 物理移动前注册 2.5 秒 `__all__` watcher 抑制窗口，并按 `original_path` / `archived_path` 精确过滤；修复 watcher 在 HTTP handler 注册抑制前处理事件导致边与栈 ID 漂移的问题。复测归档/还原后 `120 / 4 / 24 / 429`（临时副本）与 release demo `120 / 4 / 24 / 430`、栈 ID 1..24 不变。
- 增量栈重建未持久化版本演化边：`apply_changes` 现在同步删除/插入 `StackChanges` 的 `removed_edge_ids` / `added_edges`，避免 watcher 增量更新后重启/reload 丢失版本边。
- 编译警告清零：清理 core/bench-corpus/store/daemon 的未使用 import、未使用 mut/变量、未使用字段与未使用依赖；`cargo check --workspace` 0 warning。

### Tests

- `cargo check --workspace`：0 warning。
- `cargo test -p lineagefs-core -p lineagefs-store --lib`：core 24 / store 3 通过。
- `cargo test -p lineagefs-daemon --tests`：5 项通过。
- `cargo test -p lineagefs-gpu --lib`：4 项通过。
- `cargo test -p lineagefs-bridge --test bridge_ws`：3 项通过。
- `cargo run -q -p bench-corpus -- accuracy --json`：5/5 通过。
- `npm run e2e`：42/42 通过（release demo 47820；WebGPU 165fps / 20MB；结束状态 120/4/24/430）。
- 拓扑导入临时 daemon 实测：120 文件 / 4 岛屿 / 24 栈 / 425 边。
- 发布校验：`release/SHA256SUMS.txt` 全部通过 `sha256sum -c`。

### Known limitations / deferred

- 500k 合成压力测试、WebGPU 视口裁剪/实例 LOD 未执行。
- 完整安全/无障碍审计、Tauri 关于/版本/关闭回收 daemon 专项验证顺延。
- GitHub Actions 仍受账户账单/额度阻塞；本次 `v1.1.0` 发布资产通过本地构建 + GitHub API 手动上传。

## v1.0.0 — 2026-12-29

### Added

- Rust workspace：`lineagefs-core`、`lineagefs-store`、`lineagefs-daemon`、`lineagefs-gpu`、`lineagefs-bridge`、`bench-corpus`。
- `lineagefs-core`：容器先解包再 FastCDC（docx/xlsx/pptx/epub/pdf）、MinHash、本地哈希 embedding、版本栈推断、显式引用、时间衍生、语义引力、DBSCAN 岛屿、压力主序化布局、Laguerre–Voronoi 边界、缩略图与过滤规则。
- `lineagefs-store`：SQLite WAL schema、全量图替换、增量 upsert、拓扑导出、显式归档/还原事务日志与历史查询。
- `lineagefs-daemon`：`scan` / `serve` / `export` / `archive` / `restore` CLI；rayon 并行扫描、剪枝 `notify` watcher、增量图引擎、axum HTTP + WebSocket + 静态看片台；`--no-diff` 快照服务、`/api/meta?compact=1`、`/api/archive/history`。
- `lineagefs-gpu`：BC7 图集、4096² 宏图集 + 256×512² 微图 LRU 池、384 MB VRAM 上限、wgpu 31 无头渲染器、GPU wipe diff、timestamp queries、`gpu_bench`。
- `lineagefs-bridge`：token 鉴权的回环 WebSocket bridge；`resolve_uri`、`read_chunk`、`apply_patch`（`new_version`/`in_place`，`replace`/`append`）、拓扑导出、归档/还原、PdfDecomp URL 构造。
- WebGPU 光学看片台：悬停血缘弧、检查器、QuickLook（PDF/图片/代码/Markdown/表格/演示/文档）、版本胶片、GPU wipe diff、搜索、右键菜单、小地图、岛屿聚焦、归档历史/还原、PdfDecomp 深链；Canvas2D 回退。
- Tauri v2 桌面壳：启动并守护 daemon、加载看片台、daemon 启动失败中文错误页；打包 web dist、daemon 与 demo_data。
- 发布与测试：MIT `LICENSE`、`CHANGELOG.md`、`scripts/package_release.py`、`scripts/release_README.txt`、`benchmarks/` 100k 实测、`.github/workflows/ci.yml`、`.github/workflows/bench-100k.yml`、`.github/workflows/release.yml`、daemon 集成测试 4 项、store 归档测试、Playwright E2E 19 项。
- 仓库规范：`README.md`、`docs/` 报告副本、`.gitignore`、`.gitattributes`、`.editorconfig`；私有远端 `xyykmkefke/lineagefs` 与 `v1.0.0` 标签。

### Changed

- 100k 冷扫描优化：并行 collect、版本/时间键预计算、dense 语义计数、单次打开 analyze、并行岛屿标题、store `journal OFF` + 普通 INSERT、DBSCAN 邻接表；最佳 7.21 s（连续 7.2–7.6 s），语义推理 12.4 s → 0.82–1.02 s。
- watcher 使用 leading-edge 批处理；最终 release daemon 冷态首次 create 10.9–12.5 ms、热态 0.11–10.3 ms，全部 <50 ms。
- `package_release.py` 改为相对脚本定位工作区，可用 `LINEAGEFS_WORKSPACE` / `LINEAGEFS_RELEASE_DIR` 覆盖；同步二进制、NSIS/MSI、便携 zip、README/docs/LICENSE/CHANGELOG 并生成 139 条 SHA-256 校验。
- 发布目录同步 compact meta 与归档历史版本；NSIS 5.0 MB、MSI 7.1 MB、便携 zip 6.9 MB。

### Fixed

- 归档/还原后 `reload_engine` 死锁：`if let` 条件临时 `engine.read()` 守卫未释放即请求 `engine.write()`；改为先复制配置再写锁。
- watcher 早期冷态 81 ms 抖动：经最终 release daemon 在全新临时副本复测确认已达标，保留历史记录作为环境对照。
- 归档事务历史列表断言补入 store 测试；daemon 增量测试覆盖 create-modify-delete、watcher leading-edge、compact meta 与 archive history。
- Linux CI 暴露的跨平台路径缺陷：`canonical_display_path` 对 Unix 绝对路径丢失前导 `/`，导致增量测试找不到文件；修复根路径与 UNC 处理并新增单元测试（core 24）。
- CI Tauri 检查：Linux 检查前放置 bundle 资源占位文件，移除 `continue-on-error`。
- 错误页排版：`word-break: break-all` 会从词中间截断环境变量与命令；改为内联 token 不拆词、长命令独立块换行（截图 18）。

### Tests

- `cargo test -p lineagefs-core -p lineagefs-store --lib`：core 24 / store 2 通过。
- `cargo test -p lineagefs-daemon --tests`：4 项通过。
- `cargo test -p lineagefs-gpu --lib`：4 项通过。
- `cargo test -p lineagefs-bridge --test bridge_ws`：3 项通过。
- `cargo run -q -p bench-corpus -- accuracy --json`：`accuracy=1.0`，5/5 通过。
- `npm run e2e`：19/19 通过（Edge headless + Playwright core）。
- 100k 基准：100,020 文件 / 19 岛屿 / 20,038 栈 / 393,167 边 / errors 0；真实 100k 看片台 112 fps / 20 MB，合成 100k 135 fps / 20 MB。
- Tauri：NSIS 静默安装并启动（120/4/24/436，截图 17）；MSI 静默安装（非管理员 shell 使用 `ALLUSERS=2 MSIINSTALLPERUSER=1`）并启动，安装版 daemon 健康（120/4/24/435，WebGPU 82fps / 20MB，截图 19）；daemon 启动失败错误页已实测（截图 18）。
- 零侵入：demo 120 文件扫描前后 SHA-256 变更 0。
- 发布校验：`release/SHA256SUMS.txt` 139 条全部通过。
