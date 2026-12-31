# LineageFS

> 本地优先的空间血缘文件系统 · Rust daemon + SQLite WAL 血缘图 + WebGPU 光学看片台 + Tauri 桌面壳

## 目录

- [立项信息](#立项信息)
- [交付物](#交付物)
- [核心设计](#核心设计)
- [快速开始](#快速开始)
- [API](#api)
- [验收记录](#验收记录)
- [性能基准](#性能基准)
- [已知限制](#已知限制)
- [迭代记录](#迭代记录)
- [目录](#目录)
- [许可证](#许可证)

## 立项信息

| 项目 | 内容 |
| --- | --- |
| 项目名 | LineageFS |
| 版本 | v1.2.1（发布标签 `v1.2.1`；v1.1.2 起为标准 Runner 自动发布；Cargo/npm/Tauri 包版本统一为 `1.2.1`，安装包文件名 `LineageFS_1.2.1_x64-setup.exe` / `LineageFS_1.2.1_x64_en-US.msi`） |
| 仓库位置 | 工作区子目录 `lineagefs/`（本文件所在目录即仓库根目录） |
| 远端 | `origin` → `https://github.com/xyykmkefke/lineagefs.git`（private） |
| 状态 | 公开仓库 + 标准 Runner 自动发布（含 Windows E2E/a11y/桌面壳冒烟 CI、macOS Intel CI）；CSP、全 `/api/*` token（health 除外，cookie/header/query）、错误脱敏、归档/还原 diff 预览、doctor/compact/audit CLI、归档自愈与备份恢复演练、FTS5 全文检索、归档审计导出、reduced-motion、无障碍、本地版本检查、500k/1M 压测、WebGPU/Canvas2D LOD、发布前校验与本地一键同步；E2E 67 项 |
| 交付形态 | Rust workspace + WebGPU 单页看片台 + Tauri v2 桌面壳；全部本地运行，无云端调用 |
| 平台 | Windows x86_64（NSIS/MSI 安装包与便携 zip）；Rust/Web 代码可在 Linux CI 检查 |
| 许可证 | MIT（见 `LICENSE`） |
| 工作区文档 | 顶层 `../LineageFS-*.md` 中文报告（含第二/第三阶段计划与验收报告、人工无障碍清单）与 `../screenshots/` 24 张截图；`docs/` 内为仓库内副本 |

## 交付物

### 核心 Rust workspace

| 路径 | 说明 |
| --- | --- |
| `crates/lineagefs-core` | 数据模型、容器解包（docx/xlsx/pptx/epub/pdf 先解包再 FastCDC）、FastCDC、MinHash、本地哈希 embedding、版本栈推断、显式引用、时间衍生、语义引力、DBSCAN 岛屿、压力主序化布局、Laguerre–Voronoi 边界、缩略图、过滤规则 |
| `crates/lineagefs-store` | SQLite WAL schema、全量图替换、增量 upsert、拓扑导出/校验/导入替换（`validate_topology` / `import_topology`）、显式归档/还原事务日志与 `list_archive_transactions`、`audit_archive`、`repair_archive`、`sync_archive_backup`、`integrity_check`、`compact` / `maybe_compact` 自动回收、contentless FTS5 `file_search` / `file_search_tri` 索引（旧 DB 自动迁移）与 `search_files` |
| `crates/lineagefs-daemon` | `scan` / `serve` / `export` / `archive` / `restore` / `doctor [--fix --apply]` / `compact` / `audit [--verify-backup|--restore-backup [--apply]]` CLI；rayon 并行扫描、剪枝 `notify` watcher、增量图引擎、axum HTTP + WebSocket + 静态看片台；除 `/api/health` 外全部 `/api/*` token 保护（header/cookie/query），health 设置 HttpOnly cookie；`GET /api/search`、`/api/archive/audit`、`/api/archive/export?format=json|markdown`；`POST /api/import/topology`（64MB body 限制）；归档/还原前后 watcher 窗口抑制 |
| `crates/lineagefs-gpu` | BC7 图集构建、4096² 宏图集 + 256×512² 微图 LRU 池、384 MB VRAM 硬上限、wgpu 31 无头渲染器、GPU wipe diff、timestamp queries、`gpu_bench` |
| `crates/lineagefs-bridge` | 回环 WebSocket bridge，token 鉴权；`resolve_uri`、`read_chunk`、`apply_patch`（`new_version`/`in_place`，`replace`/`append`）、拓扑导出、归档/还原、PdfDecomp URL 构造 |

### Web 看片台与桌面壳

| 路径 | 说明 |
| --- | --- |
| `packages/lighttable-web` | Vite + TypeScript + WebGPU 光学看片台（Canvas2D 回退）：悬停血缘弧、检查器、QuickLook（PDF/图片/代码/Markdown/表格/演示/文档）、版本胶片、GPU wipe diff、FTS5 搜索（内容摘要/命中字段/kind 分组/键盘导航）、状态栏本地版本徽章与不一致警告、快捷键帮助浮层、右键菜单、小地图、岛屿聚焦、归档审计导出/状态/问题列表、归档详情/状态筛选/确认还原、归档预览焦点陷阱/键盘确认/焦点归还、`prefers-reduced-motion`、拓扑导入预览与确认、PdfDecomp 深链 |
| `packages/lighttable-web/e2e/run-e2e.mjs` | 可重复 Playwright E2E（63 项），覆盖加载、版本检查、WebGPU、fps/VRAM、7 类 QuickLook、FTS5 搜索 API/内容摘要/筛选/键盘、快捷键帮助、拓扑导出/导入预览、右键菜单、岛屿聚焦、归档预览/焦点陷阱/键盘确认、归档审计 API/UI、归档详情/筛选/确认还原、reduced-motion、WebGPU culling、CSP 与无页面错误 |
| `packages/lighttable-web/e2e/bench-500k.mjs` | 合成实例压测脚本（默认 500k，可设 `LINEAGEFS_SYNTHETIC=1000000`；`LINEAGEFS_FORCE_CANVAS2D=1` 测 Canvas2D 回退）：采样 fit-all / mid-zoom / focused / min-zoom fps 与 VRAM |
| `packages/lighttable-web/e2e/a11y-audit.mjs` | axe-core WCAG 2A/2AA 自动审计：初始页 + 快捷键/导入/归档历史/归档预览 + reduced-motion 6 个场景，Chromium AX tree 与 reduced-motion 断言；`LINEAGEFS_A11Y_STRICT=1` 有违规/失败即失败 |
| `packages/shell-desktop/src-tauri` | Tauri v2 桌面壳：启动并守护 daemon、加载看片台、启动时探测 daemon 二进制版本并记录不一致警告；若 47820 被 demo/其他 daemon 占用则自动选择空闲端口启动桌面 daemon（桌面 `roots.json` + watcher）并导航窗口；daemon 启动失败时显示中文错误页；打包资源含 web dist、daemon、demo_data |
| `tests/bench_corpus` | 混合语料生成器（100k/120 demo）、版本栈准确率门、SHA-256 目录树工具 |
| `benchmarks/` | 100k 冷扫描实测 JSON/日志（Desktop 首次、重跑、优化最佳、优化最终） |
| `scripts/package_release.py` | 组装 `release/`（二进制、NSIS/MSI、便携 zip、README/docs）、生成 `SHA256SUMS.txt`；版本与安装包名从 `Cargo.toml` 动态读取；路径可通过 `LINEAGEFS_WORKSPACE` / `LINEAGEFS_RELEASE_DIR` 覆盖 |
| `scripts/validate_release.py` | 发布前校验：版本对齐（Cargo/Tauri/npm/README/CHANGELOG）、必需资产、`SHA256SUMS.txt` 完整性与摘要、`lineagefs-daemon --version`、`doctor` 校验 demo.db、二进制/压缩包本地路径泄漏扫描、portable zip 内二进制/README 哈希与 web dist/demo_data 压缩包内容校验 |
| `scripts/sync_local_release.py` | 本地一键同步：下载指定 release 资产 → 上游 SHA256SUMS 校验 → 解包 web dist/demo_data（保留时间戳）→ release daemon 重扫 demo.db → 同步文档 → 重算 SHA256SUMS → validate → 写入 `demo-roots.json` 并重启 47820 demo（启用 `--roots-config` 与 watcher；`--assets-dir` 可离线，`--no-restart` 可跳过重启） |
| `scripts/check.sh` | 一键检查：`cargo check --workspace`、core/store/daemon/gpu/bridge 测试、accuracy 门、Web build，及 daemon 可达时运行 E2E（可用 `LINEAGEFS_SKIP_E2E=1` 跳过） |
| `scripts/release_README.txt` | 发布包 README 模板，打包时复制为 `release/README.txt` |
| `.github/workflows/` | `ci.yml`（Rust/Web/Tauri 检查与 daemon tests、Windows E2E/a11y/桌面壳冒烟含版本一致性断言、macOS core/store/daemon tests）、`bench-100k.yml`（手动 100k 基准）、`release.yml`（tag 触发版本/tag 一致性检查、Windows NSIS/MSI 构建、`sha256sum -c` + validate_release 校验并发布 GitHub Release） |

### 工作区发布物（仓库外）

- `../release/`：`lineagefs-daemon.exe`（含拓扑导入、watcher 抑制、doctor/compact/audit、归档自愈/备份校验/完整归档备份包、FTS5 搜索与归档审计导出、运行时根目录管理）、`lineagefs-desktop.exe`、`LineageFS_1.2.1_x64-setup.exe`（NSIS）、`LineageFS_1.2.1_x64_en-US.msi`、`LineageFS-portable-win64.zip`、`lighttable-web-dist.zip`、`demo_data.zip`、`demo.db`（干净 120 文件 / 4 岛屿 / 24 栈 / 436 边）、`sbom.cdx.json`、`lineagefs-daemon-linux-x64.tar.gz`、`lineagefs-daemon-macos-x64.tar.gz`、`docs/`、`LICENSE`、`CHANGELOG.md`、`SHA256SUMS.txt`。
- `../screenshots/` 24 张：扫描、WebGPU 看片台、100k 真实/合成图、归档历史/详情/还原确认、搜索筛选、快捷键帮助、拓扑导入预览、Tauri 安装窗口、daemon 启动失败错误页、MSI 安装窗口等。
- 顶层中文报告：交接全案、构建验收报告、复查评估、调研报告、15 小时自主工作计划、第二阶段计划/验收/补充验收报告、第三阶段计划/验收报告与人工无障碍验收清单；仓库内 `docs/` 保存副本。

## 核心设计

### 扫描与血缘流水线

```text
roots → 并行收集 → 单次打开分析（容器先解包 / FastCDC / MinHash / 本地 embedding / 关键词）
      → 版本栈推断 → 显式引用 → 时间衍生 → 语义引力 → DBSCAN 岛屿
      → 压力主序化布局 + Laguerre–Voronoi 边界 → SQLite WAL 全量替换
      → HTTP/WS 服务 → WebGPU 图集上传与光学看片台
```

- **版本栈同父目录约束**：同父目录/同项目根优先；单标点差异等准确率门 5/5。
- **语义引力**：排除 code / spreadsheet / data；时间衍生同目录/项目根优先。
- **稳定布局**：已锁定质心与 `is_pinned` 优先；未碰撞岛屿保持质心。
- **增量**：watcher leading-edge 批处理；create/modify/delete 走增量图引擎，避免全量重扫。

### 系统不变量

- 物理磁盘零侵入：显式归档前不修改原始文件；扫描与监听只读。
- 容器先解包再 FastCDC：docx/xlsx/pptx/epub/pdf 的原始 ZIP/PDF 字节不进入 chunk 图。
- VRAM 硬上限 384 MB；100% 本地，无云端调用。
- 归档/还原是显式事务，回滚日志位于 `.lineage_archive/`；`GET /api/archive/history` 可查历史，UI 可还原。
- 看片台只绑定回环地址；bridge 使用 token 鉴权。

### 归档与还原

- `archive` 将版本栈旧版本移入 `.lineage_archive/` 并记录事务；`restore --transaction <id>` 按事务还原。
- 归档/还原后通过 `reload_engine` 重载引擎；修复了条件守卫持有 `engine.read()` 后取 `engine.write()` 导致的死锁。
- 安全边界：仅回环绑定；移除 permissive CORS，Host/Origin 必须为回环/Tauri origin；除 `/api/health` 与静态资源外，所有 `/api/*`（GET 与 POST）要求本地 token（`X-LineageFS-Token` header、`lineagefs_token` cookie 或 `?token=` query，值取自 `/api/health` 的 `ws_token`，常量时间比较）；`/api/health` 放行并设置 `Set-Cookie: lineagefs_token=...; Path=/; HttpOnly; SameSite=Strict`；WebSocket 仍校验 `?token=`；导入/归档/还原/缩略图/raw/open/atlas 路径经规范化校验限制在挂载根内；错误响应与 `index_error` 中的挂载根路径统一脱敏为 `<root>`；Windows 打开文件使用 `explorer` 而非 `cmd /C start`。
- HTTP 归档/还原在 store 物理移动前注册 2.5 秒 `__all__` watcher 抑制窗口，并按移动路径精确过滤；修复 watcher 在抑制注册前处理事件导致边/栈 ID 漂移的问题。
- `apply_changes` 同步持久化 `StackChanges` 的版本演化边增删，保证增量更新与 reload 后图一致。
- 归档历史 API 与 UI 已通过 daemon 集成测试和 E2E 验证。

## 快速开始

前置：Rust stable、Node.js 22+、Python 3（仅打包脚本）；Windows 桌面安装包另需 Tauri CLI。

```bash
# 1. Rust workspace
cargo check --workspace
cargo test -p lineagefs-core -p lineagefs-store --lib
cargo test -p lineagefs-daemon --tests
cargo test -p lineagefs-gpu --lib -- --nocapture
cargo test -p lineagefs-bridge --test bridge_ws
cargo run -q -p bench-corpus -- accuracy --json

# 或一键执行以上检查 + Web build + 可选 E2E
bash scripts/check.sh

# 2. Demo 语料 + daemon
cargo run -q -p bench-corpus -- demo --out demo_data
cargo run -q -p lineagefs-daemon -- scan --root demo_data --db demo.db --json
cargo run -q -p lineagefs-daemon -- serve --root demo_data --db demo.db --bind 127.0.0.1:47820 --web-dist packages/lighttable-web/dist
# 仅服务已有 DB 快照、不 diff 根目录：追加 --no-diff --no-watch

# 3. Web 看片台
cd packages/lighttable-web
npm ci
npm run build
# 浏览器打开 http://127.0.0.1:47820/
npm run e2e            # 需本机 daemon 在 47820 运行，或设置 LINEAGEFS_URL

# 4. Tauri 桌面壳
cd packages/shell-desktop/src-tauri
cargo check
npx --yes @tauri-apps/cli@2.13.1 build --bundles nsis
npx --yes @tauri-apps/cli@2.13.1 build --bundles msi

# 5. 100k 基准
cargo build --release -p lineagefs-daemon -p bench-corpus
./target/release/bench-corpus.exe generate --out ./bench_100k --count 100000 --json
./target/release/lineagefs-daemon.exe scan --root ./bench_100k --db ./bench_100k.db --json

# 6. 组装 release（先构建 release 二进制与 web dist）
python scripts/package_release.py
```

`serve` 支持环境变量（桌面壳使用）：`LINEAGEFS_PORT`、`LINEAGEFS_DAEMON_BIN`、`LINEAGEFS_ROOT`、`LINEAGEFS_DB`、`LINEAGEFS_WEB_DIST`。

## API

仅回环地址。除 `GET /api/health` 与静态资源外，所有 `/api/*`（GET 与 POST）必须提供本地 token（`X-LineageFS-Token: <ws_token>` 请求头、`lineagefs_token=<ws_token>` cookie 或 `?token=<ws_token>` query 三选一；`ws_token` 来自 `GET /api/health`，常量时间比较）；缺少或错误的 token 返回 `401`。`/api/health` 允许匿名访问并设置 `Set-Cookie: lineagefs_token=<ws_token>; Path=/; HttpOnly; SameSite=Strict`，浏览器同源请求（`<img>`/raw/thumbnail/QuickLook）自动携带 cookie。

- `GET /api/health`：文件/岛屿/栈/边计数、bridge token 与 ws 地址；同时下发 `lineagefs_token` HttpOnly cookie。
- `GET /api/meta`（`?compact=1` 省略边列表并返回 `edge_count`）。
- `GET /api/search?q=&group=all|document|pdf|table|code|media|other&limit=20`：FTS5 全文检索（BM25；文件名/URI/扩展名/关键词/文本摘要；短查询/子串/中文回退 LIKE），返回 `engine`、`total` 与带 `snippet`/`matched_fields` 的 `hits`。
- `GET /api/instances.bin`、`/api/islands`、`/api/lineage/{id}`、`/api/stack/{id}`。
- `GET /api/quicklook/{id}`、`/api/thumbnail/{id}`、`/api/raw/{id}`（Range）、`/api/atlas.bin`。
- `GET /api/archive/history`、`/api/archive/preview?stack_id=`（归档旧版本只读 diff 预览）、`/api/restore/preview?transaction_id=`（还原只读 diff 预览）、`/api/archive/audit`（结构化审计）、`/api/archive/export?format=json|markdown`（审计/备份导出）、`/api/export/topology`、`/api/pdfdecomp/{id}`。
- `POST /api/import/topology`：接受拓扑 JSON（直接或 `{topology}` 包装，64MB body 限制），校验后替换图并返回 files/islands/stacks/edges 统计。
- `POST /api/export`、`/api/archive`、`/api/restore`、`/api/pin`、`/api/move`、`/api/move_island`、`/api/rescan`、`/api/open`：均要求本地 token（header/cookie/query）；错误响应不返回挂载根绝对路径。
- CLI：`lineagefs-daemon doctor --root ... --db ... [--web-dist ...] [--fix [--apply]] [--json]`、`compact --db ... [--json]`、`audit --db ... [--verify-backup <json> | --restore-backup <json> [--apply]]`。
- `WS /ws?token=...`：`hello`、`graph_delta`、`graph_reloaded`、`file_moved`、`island_moved`、`pin_updated`、`rescan_started`、`rescan_complete`、`index_error`。

## 验收记录

| 检查项 | 结果 |
| --- | --- |
| Rust 单元/集成测试 | core 24 / store 7（含归档自愈 dry-run/apply/quarantine、备份校验导入、FTS5 索引同步与 LIKE 回退）/ gpu 4 / bridge 3 通过；daemon 测试 17 项通过（lib 1；incremental 2；cli 3：doctor/compact/audit、doctor --fix、audit --restore-backup；server_api 11：含 `/api/search` FTS5/分组测试）；`cargo check --workspace` 0 warning |
| 版本栈准确率门 | `accuracy=1.0`，5/5 通过 |
| 浏览器 E2E | `npm run e2e` 63/63 通过（WebGPU 与 `LINEAGEFS_FORCE_CANVAS2D=1` 强制 Canvas2D 回退均 63/63；同一 daemon 重复运行审计一致性通过）：加载、`version-check`、fps、VRAM、7 类 QuickLook、FTS5 `search-api-fts`/`search-content-fts`/筛选/键盘、快捷键帮助、拓扑导出/导入预览、右键菜单、岛屿聚焦、归档预览/焦点陷阱/键盘确认/焦点归还、归档审计 API/UI、归档详情/筛选/还原预览/确认还原、reduced-motion、WebGPU culling、无障碍/焦点归还、无 CSP 错误、无页面错误；CI `e2e` job 在 `windows-latest` 自动运行 a11y（strict）+ Canvas2D 回退 63 项（fps 下限 1）；`desktop-smoke` job 构建 debug 桌面壳并验证启动/关闭回收与版本一致性；`macos` job 在 `macos-15-intel` 通过 `cargo check --workspace` 与 core/store/daemon 测试 |
| 100k 冷扫描 | 最佳 7.21 s（连续 7.2–7.6 s）：100,020 文件 / 19 岛屿 / 20,038 栈 / 393,167 边 / errors 0 |
| 100k 浏览器视图 | 真实 100k 图 112 fps fit-all / 149 fps focused / 20 MB VRAM；合成 100k 图 135 fps / 20 MB；demo 165 fps / 20 MB |
| 500k 合成视图（WebGPU） | v1.1.10 复测 fit-all 163.0 fps / mid-zoom 165.0 fps / focused 161.4 fps / min-zoom 156.1 fps（本机 debug daemon + headless Edge；v1.1.9 记录为 103.7 / 137.6 / 110.2 / 102.2 fps）；实例缓冲 24 MB，GPU 缓冲合计约 44 MB |
| 1M 合成视图（WebGPU） | v1.1.10 复测 fit-all 159.1 fps / mid-zoom 163.4 fps / focused 165.0 fps / min-zoom 144.2 fps（本机 debug daemon + headless Edge；v1.1.9 记录为 100.7 / 98.5 / 115.9 / 124.0 fps）；实例缓冲 48 MB |
| 500k Canvas2D 回退 | v1.1.10 对 `<12px` 卡片改用缓存图集平均色 `fillRect` LOD：本机同机对照 mid-zoom 31.3 → 96.2 fps（目标 ≥40）、fit-all 45.0、focused 150.8、min-zoom 46.6 fps；v1.1.9 记录为 mid 32.6 / fit 43.8 / focused 139.6 / min 41.8 fps |
| 安全审计 | 非回环 Host/Origin 403；除 `/api/health` 外全部 `/api/*` GET/POST 无 token 401、header/cookie/query 均 200；health 200 且 `Set-Cookie: lineagefs_token=...; HttpOnly; SameSite=Strict`；错误响应根路径脱敏为 `<root>`；导入越界路径 400 且不回显路径；raw/thumbnail/open/archive/restore/atlas 规范化路径校验；Windows 打开文件改用 explorer；页面 meta CSP（default-src self / script-src self / object-src none / frame-src none）；发布校验扫描二进制/压缩包本地路径泄漏（当前 v1.1.9 基线 6 个二进制/条目 0 泄漏）；旧 release v1.0.0/v1.1.0/v1.1.1 的旧构建资产已清理并保留说明 |
| 无障碍 | 画布/搜索/小地图/对话框 ARIA 与 aria-live（搜索结果、归档计数 `role=status aria-live=polite`）；快捷键/导入/归档历史/归档预览浮层焦点陷阱与归还；归档预览 Enter 确认 / Esc 取消；`prefers-reduced-motion` CSS/相机瞬时定位；axe-core WCAG 2A/2AA 审计 0 violations（初始页 + 快捷键/导入/归档历史/归档预览 + reduced-motion 6 个场景）；Chromium AX tree 断言 `AX_TREE_FAILURES=0`、`MOTION_FAILURES=0`；人工 Narrator 听测清单见 `LineageFS-人工无障碍验收清单.md`（待人工完成） |
| watcher 增量 <50 ms | 最终 release daemon：冷态首次 create 10.9–12.5 ms；热态 create 10.3 ms / modify 0.11–0.15 ms / delete 1.1–2.2 ms |
| 零侵入 | `demo_data` 120 文件扫描前后 SHA-256 变更 0 |
| 归档/还原 | 归档历史 API/UI、详情、状态筛选、确认还原、`reload_engine` 死锁修复均已验证；v1.1.9 新增归档/还原 diff 预览（store + GET API + 归档确认对话框 + 还原确认条内嵌路径/大小/冲突清单）；watcher 抑制后归档/还原保持 120/4/24/436 且栈 ID 1..24 不变 |
| Tauri 桌面壳 | `cargo check` + `tauri build --bundles nsis` / `msi` 通过；NSIS 5.0 MB + MSI 7.1 MB；NSIS 已静默安装并启动（120/4/24/436）；MSI 已静默安装并启动，安装版 daemon 健康（120/4/24/435，WebGPU 82fps / 20MB）；daemon 启动失败错误页已实测（`screenshots/18-tauri-error-page.png`）；安装窗口截图 `screenshots/17`、`screenshots/19`；关闭回收验证：临时端口 47823 启动后关闭窗口，桌面壳与子 daemon 均退出、端口释放 |
| 发布校验 | release workflow 发布前执行版本/tag 一致性检查、`sha256sum -c SHA256SUMS.txt` 与 `scripts/validate_release.py`（版本对齐/必需资产/SHA256/daemon --version/doctor/本地路径扫描/portable zip 内二进制与 README 哈希/web dist 与 demo_data 压缩包内容）；修复便携 zip 缺 README 的打包顺序问题；本地 `scripts/sync_local_release.py` 可离线/在线同步并复验；v1.2.0 发布后本地 `release/SHA256SUMS.txt` 全通过 |
| 本地演示 | release daemon 运行于 `http://127.0.0.1:47820/`（v1.2.1 CI 产物同步后：120 文件 / 4 岛屿 / 24 栈 / 436 边；同步由 `scripts/sync_local_release.py` 完成并自动重启，`demo-roots.json` 持久化并启用 watcher） |

复现命令见[快速开始](#快速开始)；完整验收细节见 `docs/LineageFS-构建验收报告.md`、`docs/LineageFS-交接全案-v1.0.0.md`、`docs/LineageFS-第二阶段验收报告.md`、`docs/LineageFS-第二阶段补充验收报告.md` 与 `docs/LineageFS-第三阶段验收报告.md`。

## 性能基准

### 100k 冷扫描

| 运行 | 文件 | 岛屿 | 栈 | 边 | 耗时 | 备注 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Desktop 首次 | 100,020 | 19 | 20,038 | 393,167 | 109.3 s | Defender 实时扫描环境对照 |
| 重跑 | 100,020 | 19 | 20,038 | 393,167 | 26.7 s | 抖动期对照 |
| 优化最佳 | 100,020 | 19 | 20,038 | 393,167 | 7.21 s | collect 610 / analyze 2913 / infer 1877 / dbscan 643 / store 1420 / build graph 4281 ms |
| 优化最终 | 100,020 | 19 | 20,038 | 393,167 | 7.59 s | 连续复测 7.2–7.6 s |

优化要点：并行 collect、版本/时间键预计算、dense 语义计数、单次打开 analyze、并行岛屿标题、store `journal OFF` + 普通 INSERT、DBSCAN 邻接表；`infer_semantic_affinity` 候选生成/余弦校验 rayon 并行后 semantic 12.4 s → 0.82–1.02 s，语义边数保持 139,749。

> 100k 结果受 Windows Defender 实时扫描影响明显（analyze 2.9–59 s 波动）；报告保留全部对照，最佳值不是每次稳定值。

### Watcher

- 冷态首次 create：10.9–12.5 ms（全新临时副本两次复测：10.87 ms / 12.5 ms）。
- 热态：create 10.3 ms、modify 0.11–0.15 ms、delete 1.1–2.2 ms。
- 早期 81 ms 为旧构建/Defender 抖动，最终 release daemon 已全部 <50 ms。

### WebGPU

- 真实 100k 图：2.65 s 加载，112 fps fit-all，149 fps focused，VRAM 20 MB（BC7 4096²）。
- 合成 100k 图：135 fps fit-all，139 fps focused，VRAM 20 MB。
- Demo 图：165 fps / 20 MB。

## 已知限制

- 100k 冷扫描耗时受 Windows Defender 抖动影响；CI 基准在 Linux 运行，结果不可直接与 Windows 对照。
- 看片台已完成 500k/1M WebGPU 合成压测、CPU 视口裁剪/亚像素保护与 <2.2px 卡片 1/4 采样 LOD；500k Canvas2D 回退经小卡片快速路径、<2px 采样点阵、内联投影/缓存渐变、密集 1/2+1/4 采样与 <12px 平均色 `fillRect` LOD 后，本机同机对照 mid-zoom 31.3 → 96.2 fps、min-zoom 46.6 fps。
- 桌面壳无云端自动更新（零云端策略；状态栏版本徽章检测 UI/daemon/桌面壳版本不一致，本地更新使用 `scripts/sync_local_release.py`）；归档/还原 diff 预览、归档审计导出、doctor/compact/audit CLI、全 `/api/*` token、reduced-motion、拓扑导入 UI、归档自愈/备份恢复演练与完整归档备份包均已实现；桌面 GUI 安装包仍仅 Windows x86_64，Linux/macOS 发布 CLI daemon 包；代码签名/公证需要外部证书与 Apple 账号，接入步骤见 `docs/RELEASE_SIGNING.md`。
- 安全残余：除 `/api/health` 外全部 `/api/*` 已要求本地 token（header/cookie/query），`/api/health` 仍允许匿名读取并下发 HttpOnly cookie，用于页面首次鉴权；仅回环绑定 + Host/Origin 守卫；store 错误中的挂载根路径已脱敏为 `<root>`；Tauri `security.csp` 已收紧为与页面 meta CSP 一致；发布二进制仍可能包含依赖注册表路径（如 CI runner 的 `.cargo\registry`），校验脚本放行依赖缓存路径并拒绝工作区/开发者本地路径；人工屏幕阅读器实测与完整 WCAG 逐项人工审查仍待做（本项目当前以视觉操作为主，人工听测为可选项）。
- FTS5 检索索引文本摘要前 64 KiB；trigram 表支持子串/中文检索，短查询或仍无 FTS 命中时回退 LIKE 扫描；双 FTS 表为 contentless 存储（`content='' / contentless_delete=1`），旧 DB 首次打开会自动迁移、重建并 compact；真实语料（4202 文件）DB 约 147 MB → 97 MB（-33.9%）。
- 自动 compact：`Store::maybe_compact()` 在空闲页 ≥256 且占比 ≥5% 或 WAL ≥8 MiB 时执行 `wal_checkpoint(TRUNCATE) + VACUUM`，在扫描/根目录变更/rescan/reload/watcher 增量/启动 diff 后检查。
- 版本检查为纯本地（UI 构建版本 vs daemon `/api/health.version` vs 桌面壳注入的 `desktop_version`），不访问云端更新服务；桌面壳从 `%APPDATA%\ai.lineagefs.desktop\roots.json` 读取索引根目录，首次启动由 Web UI 引导选择真实文件夹或演示数据；若 47820 已被 demo/其他 daemon 占用，桌面壳会在邻近空闲端口启动自己的 daemon 并导航窗口，不再误连 demo daemon。
- 无障碍已补 ARIA/焦点陷阱/焦点可见样式，axe-core WCAG 2A/2AA 自动审计 0 violations、AX tree 断言 0 failures；人工屏幕阅读器听测与完整 WCAG 逐项人工审查仍待做，清单见 `LineageFS-人工无障碍验收清单.md`。
- CI 在 Linux 上对 Tauri 做 `cargo check`（使用占位资源），Windows 上通过 `desktop-smoke` 构建 debug 桌面壳并验证启动/关闭回收；Windows 安装包由 tag 触发的 release workflow 构建，并在发布前执行 `sha256sum -c` 与 `validate_release.py`。
- 发布二进制与安装包位于工作区 `../release/`，不随源码仓库提交；发布资产含 CycloneDX SBOM、Linux/macOS CLI 包与 Windows GUI 安装包；签名/公证未配置（需要外部凭据）。

## 迭代记录

- **v1.0.0 · 核心与存储**：完成 analyzer、容器解包、FastCDC、MinHash、embedding、版本栈、显式/时间/语义血缘、DBSCAN、布局、SQLite WAL store 与归档事务日志。
- **v1.0.0 · daemon 与增量**：实现 `scan`/`serve`/`export`/`archive`/`restore`、rayon 扫描、剪枝 watcher、增量图引擎、axum HTTP/WS、compact meta、归档历史 API；修复 `reload_engine` 死锁。
- **v1.0.0 · 100k 优化**：collect/analyze/infer/dbscan/store 全链路优化，冷扫描 109.3 s → 7.21 s；保留 Defender 对照与阶段耗时。
- **v1.0.0 · WebGPU 与桌面**：BC7 图集、384 MB VRAM 上限、真实/合成 100k 浏览器视图、QuickLook、版本胶片、wipe diff、归档历史 UI、PdfDecomp 深链；Tauri 壳、NSIS/MSI、错误页、安装版启动验证。
- **v1.0.0 · 测试与交付**：daemon 集成测试 4 项、store 归档测试、bridge WS 测试、Playwright E2E 19 项、CI 与手动 100k workflow、MIT LICENSE、CHANGELOG、139 条发布校验。
- **v1.0.0 · 仓库规范化**：参照 `A Room of One's Cipher` 工作区建立标准 git 仓库：完整 README/CHANGELOG、`.gitignore`/`.gitattributes`/`.editorconfig`、`docs/` 报告副本、私有 GitHub 远端 `xyykmkefke/lineagefs`、`v1.0.0` 标签。
- **v1.0.0 · 发布收口**：实测 Tauri daemon 启动失败错误页（修复 `word-break` 断词，截图 18）与 MSI 静默安装/启动（截图 19）；打包脚本同步 NSIS/MSI/README 并重建便携 zip；新增 tag 触发的 `release.yml`。
- **v1.1.0 · 体验闭环**：归档详情/完整 moves/摘要/复制、状态筛选与确认还原；搜索 kind 筛选、结果计数/高亮、↑/↓/Enter/Esc 与 `/` 聚焦；快捷键帮助浮层；拓扑导入 store/daemon/Web 全链路（预览、校验、错误、确认、刷新）。
- **v1.1.0 · 稳定性**：修复归档/还原触发 watcher 竞态导致的边与栈 ID 漂移；`apply_changes` 持久化版本演化边增删；`cargo check --workspace` 0 warning；新增 `scripts/check.sh`。
- **v1.1.0 · 测试与发布**：E2E 42/42；core 24 / store 3 / daemon 5 / gpu 4 / bridge 3；截图 20–24；刷新 daemon/Web dist/Tauri 安装包/便携 zip/SHA256SUMS，发布 `v1.1.0`。
- **v1.1.1 · 安全加固**：移除 permissive CORS，Host/Origin 回环守卫，导入/归档/还原/缩略图/raw/open/atlas 规范化路径校验，Windows 打开文件改用 explorer；daemon 测试增至 7 项。
- **v1.1.1 · 无障碍**：画布/搜索/小地图/对话框 ARIA、aria-live、三个浮层焦点陷阱与归还、focus-visible；E2E 新增 7 项断言，总数 49/49。
- **v1.1.1 · 性能与桌面**：500k 合成压测脚本；WebGPU CPU 视口裁剪使 mid-zoom 85.1→140.9 fps、focused 101.6→159.8 fps，fit-all 82.8→86.8 fps；验证 Tauri 关闭窗口回收子 daemon；发布 `v1.1.1`。
- **v1.1.2 · 公开与自动发布**：仓库公开、Git 历史清理个人路径/邮箱；`ci.yml` 增加 `workflow_dispatch` 与 `contents: read`；`release.yml` 现场生成干净 `demo.db` 并自动发布 12 个资产；`package_release.py` 强制 UTF-8 修复 Windows Runner 编码；CI 绿灯、`v1.1.2` 自动发布成功。
- **v1.1.3 · CSP 与更大规模**：页面 meta CSP 生效且无 CSP 错误（E2E 50/50）；新增 1M WebGPU 与 500k Canvas2D 回退压测数据（1M fit 80.5 / mid 152.4 / focused 163.4 fps；Canvas2D mid 2.8 fps）；发布 `v1.1.3`。
- **v1.1.4 · Canvas2D 小卡片优化**：<28px 卡片跳过 save/clip/roundRect 走 drawImage + 简单描边快速路径；500k Canvas2D mid-zoom 2.8→15.8 fps；发布 `v1.1.4`。
- **v1.1.5 · Canvas2D 采样点阵**：<2px 卡片按 1/8 采样绘制 1.5px 点阵（不再整片空白）；500k Canvas2D fit-all 48.3 fps / mid-zoom 20.3 fps / focused 159.7 fps / min-zoom 48.5 fps；发布 `v1.1.5`。
- **v1.1.6 · Canvas2D E2E 与 Tauri CSP**：E2E 支持 `LINEAGEFS_FORCE_CANVAS2D=1`，WebGPU 与 Canvas2D 回退均 50/50；Tauri `app.security.csp` 收紧为与页面 meta CSP 一致；发布 `v1.1.6`。
- **v1.1.7 · axe-core 无障碍审计**：新增 `npm run a11y`（axe-core WCAG 2A/2AA）；修复归档筛选 `role=tab` 缺少 `tablist` 父级（critical）；初始页与快捷键/导入/归档对话框 0 violations；发布 `v1.1.7`。
- **v1.1.8 · token 与 CI**：所有 POST 变更 API 要求 `X-LineageFS-Token`，错误响应脱敏 `<root>`；新增 Windows E2E 与 macOS CI；WebGPU 小卡片采样 LOD；500k/1M 压测记录；发布 `v1.1.8`。
- **v1.1.9 · 预览与桌面冒烟**：归档/还原 diff 预览（store/API/UI）、版本号统一 1.1.9、CI a11y strict + desktop-smoke、Canvas2D 内联投影/缓存渐变/密集采样（mid 16.5→32.6 fps）、归档错误路径上下文与确定性后缀；发布 `v1.1.9`。
- **v1.1.10 · 维护能力与安全纵深**：新增 doctor/compact/audit CLI、store/HTTP 归档审计与导出、Web 审计按钮/状态/详情；除 health 外全部 `/api/*` token（header/cookie/query），health 下发 HttpOnly cookie；归档预览焦点陷阱/键盘确认/归还、reduced-motion；Canvas2D <12px 平均色 LOD（500k mid 31.3→96.2 fps）；release 版本/tag/哈希/路径/doctor 校验、macOS daemon tests、本地一键同步脚本；E2E 60/60、a11y 0/0/0；发布 `v1.1.10`。
- **v1.2.1 · contentless FTS、自动 compact 与桌面/demo 解耦**：双 FTS5 表改 contentless 存储（旧 DB 自动迁移并 compact），真实语料 4202 文件 DB 147.3 MB → 97.4 MB（-33.9%）；`maybe_compact` 在扫描/根目录变更/rescan/reload/watcher/启动 diff 后按阈值自动回收；桌面壳检测 47820 被 demo/其他 daemon 占用时自动选择空闲端口启动自己的 daemon（桌面 `roots.json` + watcher）并导航窗口；sync 脚本为 47820 demo 启用 `demo-roots.json` 持久化与 watcher；`/api/roots`、`/api/health` 暴露 `persisted`/`roots_persisted`/`watching`，Web 在未持久化时显示警告；store 10 项测试（含旧 FTS 迁移）；E2E 67/67；发布 `v1.2.1`。
- **v1.2.0 · 真实目录引导、整理建议、soak 与发布加固**：桌面端首次启动引导/多根目录管理/原生文件夹选择/roots 持久化与 watcher 动态重配；检视器“从版本栈分离”纠错；整理建议（重复内容、可归档旧版本、命名建议，只读不改文件）；脏数据 + watcher soak 脚本与 CI；FTS5 64 KiB + trigram 子串/中文检索；归档完整备份包 CLI（export/verify/restore-bundle）；CycloneDX 1.5 SBOM、Linux/macOS CLI 包、UI/daemon/desktop 版本一致性；E2E 67/67；发布 `v1.2.0`。
- **v1.1.12 · 搜索竞态修复**：关闭搜索面板时取消在途 FTS 请求并忽略延迟响应，修复选中后结果面板被重新打开的问题；筛选头与结果列表分离渲染避免重绘丢点击；WebGPU/Canvas2D E2E 稳定 63/63；发布 `v1.1.12`。
- **v1.1.11 · 归档自愈、FTS5 与版本检查**：`doctor --fix` dry-run/apply 归档自愈（mark restored / restore original / quarantine residual）、`audit --verify-backup/--restore-backup` 备份校验与导入演练；SQLite FTS5 全文检索（BM25、摘要片段、命中字段、LIKE 回退、旧 DB 自动回填）与 `/api/search`、Web 搜索摘要/分组；状态栏版本徽章与桌面壳启动版本探测（纯本地）；发布校验新增压缩包一致性并修复便携 zip 缺 README；store 7 / daemon 17；E2E 63/63；发布 `v1.1.11`。

## 目录

```text
.
├─ Cargo.toml / Cargo.lock      ← Rust workspace 与依赖锁定
├─ crates/
│  ├─ lineagefs-core/           ← 分析、容器、分块、embedding、血缘、布局、缩略图
│  ├─ lineagefs-store/          ← SQLite WAL 图存储与归档事务
│  ├─ lineagefs-daemon/         ← CLI、扫描、watcher、引擎、HTTP/WS、集成测试
│  ├─ lineagefs-gpu/            ← BC7 图集、wgpu 渲染器、gpu_bench
│  └─ lineagefs-bridge/         ← 回环 WS bridge 与 PdfDecomp 集成
├─ packages/
│  ├─ lighttable-web/           ← Vite/TS/WebGPU 看片台与 e2e/run-e2e.mjs
│  └─ shell-desktop/src-tauri/  ← Tauri v2 桌面壳、图标、打包配置
├─ tests/bench_corpus/          ← 语料生成、accuracy gate、hash-tree
├─ benchmarks/                  ← 100k 实测 JSON/日志
├─ docs/                        ← 中文报告副本
├─ scripts/package_release.py   ← release 组装、便携 zip 与 SHA256SUMS（版本动态读取）
├─ scripts/validate_release.py  ← 发布前版本/SHA256/路径/doctor 校验
├─ scripts/sync_local_release.py ← 本地 release 一键同步与 47820 重启
├─ scripts/release_README.txt   ← 发布包 README 模板
├─ .github/workflows/           ← ci.yml、bench-100k.yml、release.yml
├─ .gitignore / .gitattributes / .editorconfig
├─ CHANGELOG.md
├─ LICENSE
└─ README.md
```

## 许可证

MIT © 2026 LineageFS。见 `LICENSE`。
