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
| 版本 | v1.0.0（发布标签 `v1.0.0`；Cargo/npm/Tauri 包版本 `0.1.0`，安装包文件名沿用 `0.1.0`） |
| 仓库位置 | 工作区子目录 `lineagefs/`（本文件所在目录即仓库根目录） |
| 远端 | `origin` → `https://github.com/xyykmkefke/lineagefs.git`（private） |
| 状态 | 已完成构建、100k 基准、浏览器 E2E、daemon 集成测试与桌面安装包验收 |
| 交付形态 | Rust workspace + WebGPU 单页看片台 + Tauri v2 桌面壳；全部本地运行，无云端调用 |
| 平台 | Windows x86_64（NSIS/MSI 安装包与便携 zip）；Rust/Web 代码可在 Linux CI 检查 |
| 许可证 | MIT（见 `LICENSE`） |
| 工作区文档 | 顶层 `../LineageFS-*.md` 五份中文报告与 `../screenshots/` 19 张截图；`docs/` 内为仓库内副本 |

## 交付物

### 核心 Rust workspace

| 路径 | 说明 |
| --- | --- |
| `crates/lineagefs-core` | 数据模型、容器解包（docx/xlsx/pptx/epub/pdf 先解包再 FastCDC）、FastCDC、MinHash、本地哈希 embedding、版本栈推断、显式引用、时间衍生、语义引力、DBSCAN 岛屿、压力主序化布局、Laguerre–Voronoi 边界、缩略图、过滤规则 |
| `crates/lineagefs-store` | SQLite WAL schema、全量图替换、增量 upsert、拓扑导出、显式归档/还原事务日志与 `list_archive_transactions` |
| `crates/lineagefs-daemon` | `scan` / `serve` / `export` / `archive` / `restore` CLI；rayon 并行扫描、剪枝 `notify` watcher、增量图引擎、axum HTTP + WebSocket + 静态看片台 |
| `crates/lineagefs-gpu` | BC7 图集构建、4096² 宏图集 + 256×512² 微图 LRU 池、384 MB VRAM 硬上限、wgpu 31 无头渲染器、GPU wipe diff、timestamp queries、`gpu_bench` |
| `crates/lineagefs-bridge` | 回环 WebSocket bridge，token 鉴权；`resolve_uri`、`read_chunk`、`apply_patch`（`new_version`/`in_place`，`replace`/`append`）、拓扑导出、归档/还原、PdfDecomp URL 构造 |

### Web 看片台与桌面壳

| 路径 | 说明 |
| --- | --- |
| `packages/lighttable-web` | Vite + TypeScript + WebGPU 光学看片台（Canvas2D 回退）：悬停血缘弧、检查器、QuickLook（PDF/图片/代码/Markdown/表格/演示/文档）、版本胶片、GPU wipe diff、搜索、右键菜单、小地图、岛屿聚焦、归档历史/还原、PdfDecomp 深链 |
| `packages/lighttable-web/e2e/run-e2e.mjs` | 可重复 Playwright E2E（19 项），覆盖加载、WebGPU、fps/VRAM、7 类 QuickLook、搜索、右键菜单、岛屿聚焦、归档历史与无页面错误 |
| `packages/shell-desktop/src-tauri` | Tauri v2 桌面壳：启动并守护 daemon、加载看片台；daemon 启动失败时显示中文错误页；打包资源含 web dist、daemon、demo_data |
| `tests/bench_corpus` | 混合语料生成器（100k/120 demo）、版本栈准确率门、SHA-256 目录树工具 |
| `benchmarks/` | 100k 冷扫描实测 JSON/日志（Desktop 首次、重跑、优化最佳、优化最终） |
| `scripts/package_release.py` | 组装 `release/`（二进制、NSIS/MSI、便携 zip、README/docs）、生成 `SHA256SUMS.txt`；路径可通过 `LINEAGEFS_WORKSPACE` / `LINEAGEFS_RELEASE_DIR` 覆盖 |
| `scripts/release_README.txt` | 发布包 README 模板，打包时复制为 `release/README.txt` |
| `.github/workflows/` | `ci.yml`（Rust/Web/Tauri 检查与 daemon tests）、`bench-100k.yml`（手动 100k 基准）、`release.yml`（tag 触发 Windows NSIS/MSI 构建并发布 GitHub Release） |

### 工作区发布物（仓库外）

- `../release/` 约 38 MB：`lineagefs-daemon.exe`、`lineagefs-desktop.exe`（release 8.5 MB）、`LineageFS_0.1.0_x64-setup.exe`（NSIS 5.0 MB）、`LineageFS_0.1.0_x64_en-US.msi`（7.1 MB）、`LineageFS-portable-win64.zip`（6.9 MB）、`lighttable-web-dist.zip`、`demo_data.zip`、`demo.db`、`docs/`、`LICENSE`、`CHANGELOG.md`、`SHA256SUMS.txt`（139 条校验全部通过）。
- `../screenshots/` 19 张：扫描、WebGPU 看片台、100k 真实/合成图、归档历史、Tauri 安装窗口、daemon 启动失败错误页、MSI 安装窗口等。
- 顶层五份中文报告：交接全案、构建验收报告、复查评估、调研报告、15 小时自主工作计划；仓库内 `docs/` 保存副本。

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

仅回环地址。

- `GET /api/health`：文件/岛屿/栈/边计数、bridge token 与 ws 地址。
- `GET /api/meta`（`?compact=1` 省略边列表并返回 `edge_count`）。
- `GET /api/instances.bin`、`/api/islands`、`/api/lineage/{id}`、`/api/stack/{id}`。
- `GET /api/quicklook/{id}`、`/api/thumbnail/{id}`、`/api/raw/{id}`（Range）、`/api/atlas.bin`。
- `GET /api/archive/history`、`/api/export/topology`、`/api/pdfdecomp/{id}`。
- `POST /api/export`、`/api/archive`、`/api/restore`、`/api/pin`、`/api/move`、`/api/move_island`、`/api/rescan`、`/api/open`。
- `WS /ws?token=...`：`hello`、`graph_delta`、`graph_reloaded`、`file_moved`、`island_moved`、`pin_updated`、`rescan_started`、`rescan_complete`、`index_error`。

## 验收记录

| 检查项 | 结果 |
| --- | --- |
| Rust 单元/集成测试 | core 24 / store 2 / gpu 4 / bridge 3 通过；daemon 集成测试 4 项通过（增量 create-modify-delete、watcher leading-edge、compact meta、archive history） |
| 版本栈准确率门 | `accuracy=1.0`，5/5 通过 |
| 浏览器 E2E | `npm run e2e` 19/19 通过：加载、WebGPU、fps、VRAM、7 类 QuickLook、搜索、右键菜单、岛屿聚焦、归档历史、无页面错误 |
| 100k 冷扫描 | 最佳 7.21 s（连续 7.2–7.6 s）：100,020 文件 / 19 岛屿 / 20,038 栈 / 393,167 边 / errors 0 |
| 100k 浏览器视图 | 真实 100k 图 112 fps fit-all / 149 fps focused / 20 MB VRAM；合成 100k 图 135 fps / 20 MB；demo 165 fps / 20 MB |
| watcher 增量 <50 ms | 最终 release daemon：冷态首次 create 10.9–12.5 ms；热态 create 10.3 ms / modify 0.11–0.15 ms / delete 1.1–2.2 ms |
| 零侵入 | `demo_data` 120 文件扫描前后 SHA-256 变更 0 |
| 归档/还原 | 归档历史 API/UI、事务还原、`reload_engine` 死锁修复均已验证 |
| Tauri 桌面壳 | `cargo check` + `tauri build --bundles nsis` / `msi` 通过；NSIS 5.0 MB + MSI 7.1 MB；NSIS 已静默安装并启动（120/4/24/436）；MSI 已静默安装并启动，安装版 daemon 健康（120/4/24/435，WebGPU 82fps / 20MB）；daemon 启动失败错误页已实测（`screenshots/18-tauri-error-page.png`）；安装窗口截图 `screenshots/17`、`screenshots/19` |
| 发布校验 | `release/SHA256SUMS.txt` 139 条全部通过 `sha256sum -c` |
| 本地演示 | release daemon 运行于 `http://127.0.0.1:47820/`（120 文件 / 4 岛屿 / 24 栈 / 430 边） |

复现命令见[快速开始](#快速开始)；完整验收细节见 `docs/LineageFS-构建验收报告.md` 与 `docs/LineageFS-交接全案-v1.0.0.md`。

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
- 看片台当前针对 100k 规模；>100k 的视口裁剪/实例 LOD 与 500k–1M 压测尚未实现。
- 桌面壳暂无自动更新/版本检查；归档事务 diff 预览与拓扑 JSON 导入 UI 未实现。
- CI 在 Linux 上对 Tauri 做 `cargo check`（使用占位资源）；Windows 安装包构建需本地执行。
- 发布二进制与安装包位于工作区 `../release/`，不随源码仓库提交。

## 迭代记录

- **v1.0.0 · 核心与存储**：完成 analyzer、容器解包、FastCDC、MinHash、embedding、版本栈、显式/时间/语义血缘、DBSCAN、布局、SQLite WAL store 与归档事务日志。
- **v1.0.0 · daemon 与增量**：实现 `scan`/`serve`/`export`/`archive`/`restore`、rayon 扫描、剪枝 watcher、增量图引擎、axum HTTP/WS、compact meta、归档历史 API；修复 `reload_engine` 死锁。
- **v1.0.0 · 100k 优化**：collect/analyze/infer/dbscan/store 全链路优化，冷扫描 109.3 s → 7.21 s；保留 Defender 对照与阶段耗时。
- **v1.0.0 · WebGPU 与桌面**：BC7 图集、384 MB VRAM 上限、真实/合成 100k 浏览器视图、QuickLook、版本胶片、wipe diff、归档历史 UI、PdfDecomp 深链；Tauri 壳、NSIS/MSI、错误页、安装版启动验证。
- **v1.0.0 · 测试与交付**：daemon 集成测试 4 项、store 归档测试、bridge WS 测试、Playwright E2E 19 项、CI 与手动 100k workflow、MIT LICENSE、CHANGELOG、139 条发布校验。
- **v1.0.0 · 仓库规范化**：参照 `A Room of One's Cipher` 工作区建立标准 git 仓库：完整 README/CHANGELOG、`.gitignore`/`.gitattributes`/`.editorconfig`、`docs/` 报告副本、私有 GitHub 远端 `xyykmkefke/lineagefs`、`v1.0.0` 标签。
- **v1.0.0 · 发布收口**：实测 Tauri daemon 启动失败错误页（修复 `word-break` 断词，截图 18）与 MSI 静默安装/启动（截图 19）；打包脚本同步 NSIS/MSI/README 并重建便携 zip；新增 tag 触发的 `release.yml`。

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
├─ docs/                        ← 五份中文报告副本
├─ scripts/package_release.py   ← release 组装、便携 zip 与 SHA256SUMS
├─ scripts/release_README.txt   ← 发布包 README 模板
├─ .github/workflows/           ← ci.yml、bench-100k.yml、release.yml
├─ .gitignore / .gitattributes / .editorconfig
├─ CHANGELOG.md
├─ LICENSE
└─ README.md
```

## 许可证

MIT © 2026 LineageFS。见 `LICENSE`。
