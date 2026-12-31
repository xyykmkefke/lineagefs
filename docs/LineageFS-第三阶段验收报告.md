# LineageFS 第三阶段验收报告（v1.1.10）

> 范围：按 `LineageFS-第三阶段15小时自主工作计划.md` 执行 Block 0–8；所有验证为本机 Windows 实跑或本地脚本输出，100% 本地、零云端调用，未扫描真实 Desktop/Documents/Downloads，未修改原始物理文件。
> 发布基线：`v1.1.9`（main CI 6/6 绿，Release 12 资产）→ 本阶段代码与文档统一升级到 `v1.1.10`。

## Block 0：恢复与本地 release 基线

- 本地 `release/` 已同步 v1.1.9 CI 干净产物（144 条 `SHA256SUMS.txt` 全部通过），`lineagefs-daemon.exe --version` 输出 `lineagefs-daemon 1.1.9`，`http://127.0.0.1:47820/` 健康 `120 文件 / 4 岛屿 / 24 栈 / 436 边`，无 token POST 返回 401。
- 用 v1.1.9 发布产物在临时端口复测 E2E WebGPU 54/54、Canvas2D 54/54、a11y 0 violations / 0 AX failures（该基线在 Block 1–4 新改动之前）。

## Block 1：`doctor` / `compact` / 归档审计导出

- `lineagefs-core` 新增 `ArchiveAudit` / `ArchiveAuditIssue`。
- `lineagefs-store` 新增 `integrity_check`、`compact`（WAL checkpoint TRUNCATE + VACUUM，报告前后字节数）、`audit_archive`；归档/还原 IO 错误带路径上下文，归档目标重名采用确定性后缀（`__1`、`__2`…），预览 `target_path` 与实际 `archived_path` 一致。
- `lineagefs-daemon` CLI 新增 `doctor` / `compact` / `audit`；`doctor` 检查 DB 完整性、统计、挂载根可读性、归档审计、web dist 与版本；HTTP 新增 `GET /api/archive/audit` 与 `GET /api/archive/export?format=json|markdown`（只读、错误脱敏）。
- 测试：store 4 项通过；daemon `lib 1 + incremental 2 + cli 2 + server_api 10 = 15` 项通过。
- 回归修复：审计对“restore 后再次 archive 同一路径”的历史 restored 事务误报；现在跳过被当前 committed 事务覆盖的历史路径，并加入 store 回归断言。

## Block 2：Web 归档审计与 UI

- 归档历史面板新增“导出审计 JSON”/“复制审计 Markdown”按钮、审计状态计数（`role="status" aria-live="polite"`）、事务问题徽章、详情“审计状态”与问题列表。
- E2E 新增 `archive-audit-api`、`archive-audit-ui` 与详情审计断言；搜索区域 `aria-live="polite"` 纳入断言。

## Block 3：GET 读接口 token 化

- 除 `/api/health` 与静态资源外，全部 `/api/*`（GET + POST）校验本地 token：`X-LineageFS-Token` header、`lineagefs_token` cookie 或 `?token=` query 三选一，常量时间比较；`/api/health` 放行并设置 `Set-Cookie: lineagefs_token=...; Path=/; HttpOnly; SameSite=Strict`；WebSocket 仍校验 `?token=`。
- 实跑探测：无 token GET `/api/meta` 401、无 token POST 401；health 200 + Set-Cookie；header/cookie/query 均 200。
- 测试：`server_api` 新增 `get_requires_token_and_accepts_cookie_header_or_query`；daemon 测试 15 项通过。

## Block 4：无障碍与交互

- 归档预览对话框：焦点陷阱（Tab/Shift+Tab 环绕）、初始焦点、`Enter` 确认、`Esc` 取消、焦点归还（优先触发按钮，否则回退“归档历史”）；`#archive-preview-body` 与 `#archive-count` 为 `aria-live="polite"`。
- `prefers-reduced-motion: reduce`：CSS 动画/过渡降至 0.01ms；`Camera.animateTo`/`update` 直接到位，无平滑动画。
- E2E 新增 `archive-preview-a11y`、`archive-preview-focus-restore`、`prefers-reduced-motion`；a11y 审计新增 reduced-motion 场景；人工无障碍清单新增 J 项与归档预览键盘/审计项（Narrator 听测仍待人工执行）。

## Block 5：性能优化与压测

| 场景 | v1.1.9 / 基线 | v1.1.10 实测（本机 debug daemon + headless Edge） |
| --- | --- | --- |
| 500k Canvas2D mid-zoom | 31.3 fps | **96.2 fps**（目标 ≥40） |
| 500k Canvas2D fit / focused / min | 45.1 / 154.4 / 45.6 | 45.0 / 150.8 / 46.6 |
| 500k WebGPU fit / mid / focused / min | 103.7 / 137.6 / 110.2 / 102.2（v1.1.9 记录） | 163.0 / 165.0 / 161.4 / 156.1 |
| 1M WebGPU fit / mid / focused / min | 100.7 / 98.5 / 115.9 / 124.0（v1.1.9 记录） | 159.1 / 163.4 / 165.0 / 144.2 |

- Canvas2D 优化：`<12px` 卡片使用按 UV 区域缓存的图集平均色 `fillRect` LOD，避免每卡片 `drawImage`；无页面错误。
- WebGPU culling 复测通过并新增 `webgpu-culling` E2E 断言；500k/1M 压测零页面错误、VRAM 满足 384 MB 上限。

## Block 6：CI / 发布加固

- `scripts/validate_release.py`：版本对齐（Cargo workspace / Tauri Cargo+conf / npm package+lock / README / release_README / CHANGELOG）、必需资产名、`SHA256SUMS.txt` 完整性与全部摘要、`lineagefs-daemon --version`、`doctor` 校验 demo.db、二进制/压缩包本地路径泄漏扫描（放行 `.cargo`/`.rustup` 依赖缓存路径，拒绝工作区/用户本地路径）。
- `.github/workflows/release.yml`：解析版本并校验 tag 与 workspace 版本一致；打包后执行 `sha256sum -c SHA256SUMS.txt` + `validate_release.py`；发布文件名动态取版本。
- `.github/workflows/ci.yml`：macOS job 扩展运行 `cargo test -p lineagefs-daemon --lib --tests`；rust job 已包含新 CLI/server_api/store 测试。
- `scripts/package_release.py`：从 `Cargo.toml` 动态读取版本与安装包名并清理旧版本安装包。
- `scripts/sync_local_release.py`：下载 release 资产 → 上游 SHA256SUMS 校验 → 解包 web dist/demo_data（保留 zip 时间戳）→ release daemon 重扫 demo.db → 同步文档 → 重算 SHA256SUMS → validate → 重启 47820 demo（`--assets-dir` 离线、`--no-restart` 跳过）；已用 v1.1.9 资产离线试跑到验证阶段（仅因旧 daemon 无 `doctor` 命令而按预期失败，其余步骤通过）。

## Block 7：文档、全量验证与 v1.1.10 发布

- 版本统一 `1.1.10`（Cargo workspace、Tauri Cargo/conf、npm package/lock、安装包名 `LineageFS_1.1.10_x64-setup.exe` / `LineageFS_1.1.10_x64_en-US.msi`）。
- 文档更新：README、CHANGELOG、`scripts/release_README.txt`、人工无障碍验收清单、本报告、第三阶段计划状态。
- 本地验证：`scripts/check.sh`（`LINEAGEFS_SKIP_E2E=1`）、`cargo check --workspace`、`npm ci --dry-run`、E2E WebGPU/Canvas2D 60/60、a11y strict 0/0/0、500k/1M 压测。
- 提交前使用 `git filter-repo --mailmap` 清理提交身份（提交 `3eec845`），推送 main；main CI run `52800278677` **6/6 全绿**（rust / web / tauri-check / macos / e2e / desktop-smoke，macOS 已运行 core/store/daemon 测试）。
- 推送 tag `v1.1.10` 触发 Release workflow run `52805236669`，`Resolve and verify release version`、`Validate release artifacts`（`sha256sum -c` + `validate_release.py`）全部通过；GitHub Release `v1.1.10` 非草稿，**12 个资产**：`LineageFS_1.1.10_x64-setup.exe`、`LineageFS_1.1.10_x64_en-US.msi`、`LineageFS-portable-win64.zip`、`lineagefs-daemon.exe`、`lineagefs-desktop.exe`、`lighttable-web-dist.zip`、`demo_data.zip`、`demo.db`、`SHA256SUMS.txt`、`README.txt`、`LICENSE`、`CHANGELOG.md`。
- 本地运行 `scripts/sync_local_release.py --version 1.1.10`：下载 11 个资产并通过上游 SHA256SUMS 校验；清理旧版 1.1.9 安装包；解包 web dist 与 demo_data（120 文件、保留时间戳）；release daemon 重扫 demo.db（120 文件 / 4 岛屿 / 24 栈 / 436 边 / errors 0）；同步 11 份文档；生成 145 条 `SHA256SUMS.txt`；`validate_release.py` 通过（`daemon --version: lineagefs-daemon 1.1.10`、`daemon doctor: OK`、6 个二进制/条目 0 路径泄漏）；自动停止旧 47820 进程并启动 v1.1.10 demo daemon，健康 `120 文件 / 4 岛屿 / 24 栈 / 436 边`。
- 发布产物复验：`release/lineagefs-daemon.exe --version` 输出 `1.1.10`；`doctor` ok=true / errors=[] / warnings=[]；`sha256sum -c SHA256SUMS.txt` 145 条全部 OK；47820 无 token GET `/api/meta` 401，health 200 且下发 `HttpOnly; SameSite=Strict` cookie；用发布产物（release daemon + release lighttable-web-dist）在临时目录/端口复测 E2E WebGPU **60/60**、Canvas2D **60/60**、a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`。

## Block 8：缓冲、清理与后续

- 修复 Block 1–6 过程中发现的问题（归档审计历史 restored 误报、归档预览焦点回退、重复 E2E 对同一 daemon 的审计一致性）。
- 清理 `~/.capy/work/` 临时目录（保留 prepublic backup bundle 与 mailmap）；本地 release 保持 v1.1.10 且 `validate_release.py` 通过，47820 运行 v1.1.10 demo daemon。
- 仍待人工：Narrator/NVDA 听测（清单见 `LineageFS-人工无障碍验收清单.md`，含新增 J 项）；完整 WCAG 逐项人工审查。自动化 axe/AX/reduced-motion/E2E 已全部通过。
- 后续建议：将 release 校验脚本扩展为可选签名/SBOM；在真实大语料上复测归档审计与 doctor；继续评估 Canvas2D 更大规模与 WebGPU 交互流畅度。

## 后续迭代：v1.1.11（归档自愈、FTS5 与版本检查）

- **归档自愈**：`repair_archive(dry_run)` + `doctor --fix [--apply]`；安全修复 committed 缺失归档但原文件已回位（mark restored）、restored 缺原文件但归档存在（restore original）、restored 残留归档副本（移入 `.lineage_archive/_residual/tx<id>/` 隔离，不删除）；冲突/双缺失列为 unfixable。store 测试含 dry-run/apply/quarantine 断言。
- **备份恢复演练**：`sync_archive_backup` + `audit --verify-backup/--restore-backup [--apply]`；校验格式/事务结构/与现有 DB 冲突/磁盘路径状态；可仅导入缺失事务元数据（不移动物理文件）；store 与 CLI 测试通过。
- **FTS5 全文检索**：`file_search` FTS5（unicode61）索引文件名/URI/扩展名/关键词/摘要（16 KiB），BM25 排序、摘要片段与命中字段；短查询/子串/中文回退 LIKE；扫描/增量/删除同步索引，旧 DB 打开自动回填；新增 token 保护的 `GET /api/search`；Web 搜索接入并显示摘要/命中字段/FTS5 标记；E2E 新增 `search-api-fts`、`search-content-fts`。
- **本地版本检查**：Vite 注入 `__APP_VERSION__`；状态栏版本徽章加载时对比 daemon `/api/health.version`，不一致时红色警告 + Toast，可点击复检；`window.__lineagefs.versionInfo` / `checkVersion()`；桌面壳启动时探测同目录 daemon 二进制 `--version` 并在不一致时输出警告；E2E 新增 `version-check`；无云端调用。
- **发布加固**：`validate_release.py` 新增 portable zip 内二进制/README 哈希一致性与 web dist/demo_data 压缩包内容检查；修复 `package_release.py` 便携 zip 在复制 README 前构建导致缺少 README 的问题；`desktop-smoke` 增加 daemon 健康版本与 workspace 版本一致性断言。
- **验证**：store 7 / daemon 17 / core 24 / gpu 4 / bridge 3 通过；E2E 63/63（WebGPU 与 Canvas2D）、a11y 0/0/0。
- **v1.1.11 发布结果**：提交 `337aa40`；main CI run `52887944566` **6/6 全绿**；tag `v1.1.11` 触发 Release workflow run `52888663971` 成功，`Validate release artifacts`（含新增压缩包一致性检查）通过，GitHub Release `v1.1.11` 非草稿、12 个资产（`LineageFS_1.1.11_x64-setup.exe` / `LineageFS_1.1.11_x64_en-US.msi` / portable zip 等）。
- **本地同步与复验**：`sync_local_release.py --version 1.1.11` 首次发现 47820 daemon 占用 `release/demo.db` 导致 Windows 覆盖失败；已修复为先停止 47820 旧 daemon 再替换文件，重跑成功（停止 pid 14008 → 同步 120 文件/436 边 → 145 条 SHA256SUMS → validate OK → 重启 v1.1.11 demo）。发布产物复验：`sha256sum -c` 145 条全部 OK；portable zip 包含 `LineageFS/README.txt`（126 entries）；`doctor --fix` dry-run ok/actions=[]；`/api/search?q=photometry` 返回 `fts5-unicode61` 13 条；47820 健康 `120/4/24/436`；发布产物临时端口 E2E WebGPU **63/63**、Canvas2D **63/63**、a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`。

## 后续迭代：v1.1.12（搜索异步竞态修复）

- **问题**：main CI run `52890180840`（docs/脚本提交 `1b66b5c`）Canvas2D e2e job 偶发 `FAIL search-keyboard-enter`；复测发现两处异步竞态：(1) FTS 响应在 Enter/Escape/点击选中/点击外部关闭搜索面板后返回，把已隐藏的结果面板重新打开；(2) 服务端结果返回时整体重建搜索面板，筛选按钮在点击瞬间被替换导致点击丢失（CI run `52891957463` 中 `search-filter-empty` 超时）。
- **修复**：`cancelServerSearch()` 在关闭/清空/点击外部时取消防抖与在途请求并递增序号，响应到达时校验序号、查询词与面板可见性；搜索筛选头与结果列表分离渲染，异步响应只更新 `.search-list` 与 `.search-count`，筛选按钮保持挂载，且调度时捕获 group。
- **本地验证**：WebGPU E2E 63/63、Canvas2D E2E 63/63（连续多次）；a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`；`scripts/check.sh`（`LINEAGEFS_SKIP_E2E=1`）、Tauri `cargo check`、`npm ci --dry-run` 通过。
- **v1.1.12 发布结果**：提交 `25a6081`（前置 `cc9f1d6`）；main CI run `52893083744` **6/6 全绿**；tag `v1.1.12`（tag 对象 `5dc1598`）触发 Release workflow run `52893628343` 成功，`Validate release artifacts` 通过；GitHub Release `v1.1.12` 非草稿、12 个资产（`LineageFS_1.1.12_x64-setup.exe` / `LineageFS_1.1.12_x64_en-US.msi` / portable zip 等）。
- **本地同步与复验**：`sync_local_release.py --version 1.1.12` 成功（停止旧 daemon pid 26380 → 清理旧安装包 → 同步 web dist/demo_data 120 文件 → 重扫 demo.db 120/4/24/436 → 同步 11 份文档 → 145 条 SHA256SUMS → validate OK → 重启 47820）；`sha256sum -c` 全部 OK；portable zip 126 entries 含 `LineageFS/README.txt`；`doctor --fix` dry-run ok/actions=[]；`/api/search?q=photometry` 返回 `fts5-unicode61` 13 条；47820 健康 v1.1.12 `120/4/24/436`；无 token `/api/meta` 401；发布产物（release daemon + release web dist）临时端口 47822 复验 E2E WebGPU **63/63**、Canvas2D **63/63**、a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`。

## 后续迭代：v1.2.0（真实目录引导、整理建议、soak 与发布加固）

- **桌面端真实目录与多根管理**：daemon 根目录改为运行时可配置（`GET/POST /api/roots`、`POST /api/roots/pick` Windows 原生文件夹选择器、`POST /api/roots/demo`），支持多根目录、`--roots-config` 持久化、watcher 动态重配与重建索引；桌面壳从 `%APPDATA%i.lineagefs.desktop
oots.json` 读取根目录，首次启动进入 Web 引导；顶栏“索引目录”对话框可随时管理。Playwright 实测空 roots 启动 → 欢迎引导（无关闭按钮）→ 点击“使用演示数据” → `120/4/24/436`；`roots-api` / `roots-dialog` E2E 通过。
- **版本栈纠错与整理建议**：store `detach_from_stack(file_id)` + `POST /api/stack/detach` + 检视器“从版本栈分离”；`GET /api/organize/suggestions` 返回重复内容组、可归档旧版本栈、命名建议；Web“整理建议”对话框只读建议、不自动重命名/移动文件，归档仍走确认预览；store 测试覆盖 detach 与 organize 报告，E2E `organize-dialog` 通过。
- **FTS5 扩展**：文本摘要索引上限 16 KiB → 64 KiB；新增 `file_search_tri`（trigram）用于子串/中文匹配，旧 DB 自动回填，扫描/增量/删除/重建同步维护双表；实测 `photometry` → `fts5-unicode61` 13 条、`tometry` → `fts5-trigram` 13 条；soak 尾部标记/子串/中文检索全部通过。
- **归档完整备份包**：CLI `audit --export-bundle <zip> --root <root>`、`--verify-bundle <zip>`、`--restore-bundle <zip> --root <root> [--apply]`；zip 含 `manifest.json`（审计/事务/文件 size+sha256）与 `archive/` 归档字节；默认 dry-run，`--apply` 恢复缺失归档文件（不覆盖冲突）并导入缺失事务元数据；roundtrip 单测与手动 CLI 验证（export 1 file/1 tx、verify ok、dry-run restored_files=1、apply ok 且文件回位）通过。
- **脏数据与 watcher 长时 soak**：`scripts/soak_test.py` 生成损坏容器、Unicode/空格/深层路径、重复内容、空文件、64 KiB 级大文本尾部标记、忽略目录与第二根目录；实测 80 文件 + 6 cycles × 12 ops：initial scan、search tail/substring/chinese、organize（duplicates=1 / archive_candidates=22 / naming=5）、dynamic multi-root、roots_config persisted、watcher second root、watcher soak、watcher create latency 5 ms、rescan、doctor ok 全部通过；CI e2e job 已执行该脚本。
- **发布加固与跨平台 CLI**：`scripts/generate_sbom.py` 生成 CycloneDX 1.5 SBOM（402 组件），release 发布并由 validator 校验；release workflow 新增 `linux-cli`（ubuntu-latest）与 `macos-cli`（macos-15-intel），发布 `lineagefs-daemon-linux-x64.tar.gz`（5 entries）与 `lineagefs-daemon-macos-x64.tar.gz`（5 entries）；`package_release.py` 支持 `LINEAGEFS_EXTRA_ASSETS`；UI/daemon/桌面壳 `desktop_version` 三方版本一致性检查。
- **v1.2.0 发布结果**：提交 `548ec7b`；main CI run `52899414188` **6/6 全绿**（rust / web / tauri-check / macos / desktop-smoke / e2e，含 soak 与 67 项 E2E）；tag `v1.2.0`（tag 对象 `6fec8ff`）触发 Release workflow run `52900017487` 成功，linux-cli / macos-cli / windows-release 全部成功，`Validate release artifacts` 通过；GitHub Release `v1.2.0` 非草稿、**15 个资产**（新增 `sbom.cdx.json`、Linux/macOS CLI tar.gz，含 `LineageFS_1.2.0_x64-setup.exe` / `LineageFS_1.2.0_x64_en-US.msi` / portable zip 等）。
- **本地同步与发布产物复验**：`sync_local_release.py --version 1.2.0` 成功（同步 web dist/demo_data 120 文件 → demo.db `120/4/24/436` → 12 份文档 → 149 条 SHA256SUMS → validate OK → 重启 47820）；`sha256sum -c` 149 条全部 OK；validator OK（SBOM 402 组件、daemon 1.2.0、doctor OK、6 个二进制/条目 0 路径泄漏）；portable zip 126 entries 含 README；47820 v1.2.0 健康 `120/4/24/436`，`/api/roots` 1 root + demo_root + can_pick，无 token `/api/meta` 401，`photometry` `fts5-unicode61` 13、`tometry` `fts5-trigram` 13；发布产物临时端口首次启动引导点击“使用演示数据”得到 `120/4/24/436`，E2E WebGPU **67/67**、Canvas2D **67/67**、a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`（含 roots/organize 对话框与 AX 断言）。
- **真实语料只读验证（授权后）**：使用发布版 daemon 对 `C:/Users/ASUS/Documents` 做只读扫描（临时 DB 位于 `~/.capy/work`，验证后删除，不保留任何文件元数据）：**4202 文件 / 0.92 GB / 0 errors / 51.8 s**；1352 岛屿 / 253 栈 / 3329 边；`doctor` ok=true / issues=0 / warnings=0；临时 daemon 健康 `4202/1352/253/3329`；搜索 `report` 18、`pdf` 8、`2024` 12、`data` 108（均 `fts5-unicode61`）；整理建议 duplicates 50（上限）、archive_candidates 50（上限）、naming 4；原始文件零修改。观察到 4202 文件对应 DB 约 147 MB（features/embedding 占比高），后续可评估特征压缩/compact 策略。
- **外部凭据/范围说明**：已检查本机证书存储（无带代码签名 EKU 的证书）与 GitHub Secrets（空），代码签名与 macOS 公证仍无法配置；接入步骤见 `docs/RELEASE_SIGNING.md` 与 `LineageFS-发布签名与更新说明.md`；桌面 GUI 安装包仍仅 Windows x86_64，Linux/macOS 发布 CLI daemon 包；未启用云端自动更新（零云端策略：本地同步脚本 + 版本徽章）；首次启动引导允许用户自行选择本地文件夹；人工屏幕阅读器听测与完整 WCAG 人工审查仍为可选。

## 后续迭代：v1.2.1（contentless FTS、自动 compact 与桌面/demo 解耦）

- **DB 体积优化（contentless FTS5）**：`file_search` 与 `file_search_tri` 改为 `content='' / contentless_delete=1`，不再重复保存文件名/路径/关键词/文本摘要副本，检索结果与摘要仍来自 `files`/`file_features`；旧 DB 首次打开自动检测并迁移（drop/rebuild 双 FTS 后 compact），新增 store 迁移单测（store 共 10 项）。真实语料迁移实测 `147,308,544 → 97,415,168` 字节（**-33.9%**）；迁移后 FTS 查询正常（`report` 11、`port` trigram 112）。
- **自动 compact**：`Store::maybe_compact()` 在空闲页 ≥256 且占比 ≥5%，或 WAL ≥8 MiB 时执行 `wal_checkpoint(TRUNCATE) + VACUUM`；在扫描、根目录变更、rescan/reload、watcher 增量与启动 diff 后自动检查。
- **桌面壳与 47820 demo daemon 解耦**：桌面壳启动时探测 47820 及邻近端口；若 47820 被 demo/其他 daemon 占用，自动选择空闲端口启动自己的 daemon（`%APPDATA%\ai.lineagefs.desktop\roots.json` + `lineagefs.db`，watcher 开启）并导航窗口；若已有桌面 daemon 则复用。实测发布版 `lineagefs-desktop.exe` 在 47820 demo 占用时于 **47821** 启动自己的 daemon：`version=1.2.1 / desktop_version=1.2.1 / roots_persisted=true / watching=true`。
- **演示 daemon 持久化与 watcher**：`sync_local_release.py` 启动 47820 demo 时生成 `demo-roots.json` 并传入 `--roots-config`，同时启用 watcher；`/api/roots` 与 `/api/health` 新增 `persisted` / `roots_persisted` / `watching`；Web“索引目录”对话框在未启用持久化时显示警告。
- **v1.2.1 发布结果**：提交 `09e7c72`；main CI run `52909904394` **6/6 全绿**（macos / web / tauri-check / rust / e2e / desktop-smoke）；tag `v1.2.1`（tag 对象 `aeb4f1a3`）触发 Release workflow run `52910430838` 成功（macos-cli / linux-cli / windows-release）；GitHub Release `v1.2.1` 非草稿、**15 个资产**。
- **本地同步与发布产物复验**：`sync_local_release.py --version 1.2.1` 成功（14 资产校验 → 同步 web dist/demo_data 120 文件 → demo.db `120/4/24/436` → 12 份文档 → 149 条 SHA256SUMS → validate OK → 写入 `demo-roots.json` 并重启 47820）；`sha256sum -c` 149 条全部 OK（文档同步后本地 SHA256SUMS 150 条含 `demo-roots.json`，全部 OK）；validator OK（SBOM 402 组件、daemon 1.2.1、doctor OK、6 个二进制/条目 0 路径泄漏）；47820 v1.2.1 健康 `120/4/24/436`、`roots_persisted=true`、`watching=true`，`/api/roots` 返回 `persisted=true / watching=true / can_pick=true`；搜索 `report` 24 / `pdf` 16 / `2024` `fts5-trigram` 1 / `data` 40 / `tometry` `fts5-trigram` 13；无 token `/api/meta` 401。发布产物临时端口 47831：E2E WebGPU **67/67**、Canvas2D **67/67**、a11y `TOTAL_VIOLATIONS=0` / `AX_TREE_FAILURES=0` / `MOTION_FAILURES=0`。

