# LineageFS 交接全案 v1.0.0

> 工作区：`C:\Users\user\Desktop\LineageFS  工作区`
> 项目目录：`lineagefs/`
> 规格：用户提供的《LineageFS v1.0.0-FINAL》
> 工作区形式参考：`C:\Users\user\Desktop\PdfDecomp 工作区`

## 1. 一句话定位

LineageFS 是一个**本地优先、物理磁盘零侵入**的空间血缘文件系统：Rust 守护进程扫描并监听目录，SQLite WAL 保存内容指纹/版本栈/四类血缘/岛屿布局，WebGPU 光学看片台把文件投影成可缩放、可悬停点亮血缘光弧、可穿透预览与 GPU 卷帘门 Diff 的卡片星图，Tauri v2 桌面壳负责一键启动。

## 2. 交付物清单

### 2.1 顶层中文文档

- `LineageFS-交接全案-v1.0.0.md`（本文件）
- `LineageFS-构建验收报告.md`
- `LineageFS-复查评估.md`
- `LineageFS-调研报告.md`
- `LineageFS-15小时自主工作计划.md`

### 2.2 项目目录

```text
lineagefs/
├─ Cargo.toml / Cargo.lock
├─ README.md
├─ .github/workflows/ci.yml
├─ crates/
│  ├─ lineagefs-core/      # 模型、容器解包、FastCDC、MinHash、embedding、血缘、布局、缩略图
│  ├─ lineagefs-store/     # SQLite WAL、批量图、增量 upsert、拓扑导出、归档/还原事务
│  ├─ lineagefs-daemon/    # scan/serve/export/archive/restore、rayon 扫描、notify watcher、axum HTTP+WS
│  ├─ lineagefs-gpu/       # BC7 图集、4096² 宏观 + 256×512² 微观 LRU、wgpu 31 headless、gpu_bench
│  └─ lineagefs-bridge/    # 回环 WebSocket Bridge、token 认证、resolve/read/patch/archive/restore
├─ packages/
│  ├─ lighttable-web/      # Vite + TS + WebGPU 光学看片台（Canvas2D fallback）
│  └─ shell-desktop/src-tauri/  # Tauri v2 桌面壳
├─ tests/bench_corpus/     # 100k 混合语料、demo、accuracy gate、hash-tree
├─ demo_data/              # 120 文件 4 主题 demo 语料
├─ demo.db                 # demo SQLite WAL 数据库
└─ benchmarks/             # 基准 JSON（如 100k-scan.json）
```

### 2.3 截图

`screenshots/` 下已产出：

1. `01-lighttable-overview.png` — 光学看片台总览（4 岛屿 / 120 文件）
2. `02-hover-lineage-arcs.png` — 悬停卡片点亮上游琥珀 / 下游青色光弧 + 版本胶片条
3. `03-inspector-selected.png` — 选中卡片后的光学检视器
4. `04-quicklook.png` — QuickLook 表格预览（xlsx）
5. `05-gpu-wipe-diff.png` — WebGPU 卷帘门 Diff + 文本差异
6. `06-quicklook-pdf.png` — PDF 分页文本层预览
7. `07-quicklook-image.png` — 图片预览
8. `08-search.png` — 搜索下拉
9. `09-context-menu.png` — 右键菜单 + 悬停光弧
10. `10-island-focus.png` — 岛屿聚焦与检视器
11. `11-canvas2d-fallback.png` — 无 WebGPU 时 Canvas2D fallback

## 3. 快速开始

### 3.1 环境

- Windows 10/11（当前验证环境：LAPTOP-VRFR4Q81，32 逻辑核，RTX 4060，Edge + WebGPU）
- Rust stable（`cargo` 在 PATH）
- Node.js 20+（当前 Node 24）
- WebView2（Tauri 桌面壳）

### 3.2 构建与测试

```bash
cd "C:\Users\user\Desktop\LineageFS  工作区\lineagefs"
cargo check --workspace
cargo test -p lineagefs-core -p lineagefs-store --lib
cargo test -p lineagefs-gpu --lib -- --nocapture
cargo test -p lineagefs-bridge --test bridge_ws
cargo run -q -p bench-corpus -- accuracy --json
```

### 3.3 Demo 运行

```bash
cargo run -q -p bench-corpus -- demo --out demo_data
cargo run -q -p lineagefs-daemon -- scan --root demo_data --db demo.db --json
cargo run -q -p lineagefs-daemon -- serve \
  --root demo_data --db demo.db \
  --bind 127.0.0.1:47820 \
  --web-dist packages/lighttable-web/dist
# 浏览器打开 http://127.0.0.1:47820/
```

### 3.4 Web UI 开发

```bash
cd packages/lighttable-web
npm install
npm run dev      # Vite 5173，代理 /api 与 /ws 到 127.0.0.1:47820
npm run build    # 产出 dist/，由 daemon 静态托管
```

### 3.5 Tauri 桌面壳

```bash
cd packages/shell-desktop/src-tauri
cargo check
cargo build
# 运行 target/debug/lineagefs-desktop.exe；壳会探测 47820，必要时拉起 daemon
```

环境变量：

- `LINEAGEFS_PORT`：daemon 端口，默认 47820
- `LINEAGEFS_ROOT`：挂载根目录；未设置时优先使用工作区 `demo_data`，否则 `~/LineageFS`
- `LINEAGEFS_DB`：SQLite 路径；默认应用数据目录 `lineagefs.db`
- `LINEAGEFS_WEB_DIST`：Web UI dist 路径
- `LINEAGEFS_DAEMON_BIN`：daemon 可执行文件路径

## 4. 架构

```mermaid
flowchart LR
  subgraph Disk[物理磁盘 · 只读]
    R[挂载根目录] --> W[notify watcher]
    R --> S[rayon 扫描器]
  end
  S --> A[analyze_file]
  A --> C[容器解包 docx/xlsx/pptx/epub/pdf]
  C --> F[FastCDC 分块]
  A --> E[本地 hashed embedding + MinHash + 关键词]
  F --> G[GraphEngine 增量/冷构建]
  E --> G
  G --> I[版本栈 / 显式引用 / 时间衍生 / 语义引力]
  I --> D[DBSCAN 岛屿]
  D --> L[应力主元 + 排斥 + Laguerre-Voronoi]
  L --> DB[(SQLite WAL)]
  DB --> API[axum HTTP + WS]
  API --> UI[WebGPU 光学看片台]
  API --> BR[回环 Bridge]
  BR --> PD[PdfDecomp]
  UI --> TA[Tauri v2 桌面壳]
```

### 4.1 数据流

1. `scan`：收集路径 → 并行 `analyze_file` → `GraphEngine::build_from_analyses` → `infer_all` → `dbscan_islands` → `layout_files_in_islands` → `update_boundaries` → `store.replace_graph`。
2. `serve`：加载 SQLite → 启动 watcher / indexer 线程 / axum / Bridge；首次无 DB 时冷扫描。
3. watcher：`notify` 200ms 合并、leading-edge 立即投递、溢出触发 Rescan；indexer 调用 `apply_changes` 做增量栈/边/岛屿更新，写 SQLite，广播 `graph_delta`。
4. Web UI：加载 `/api/meta` + `/api/instances.bin` + `/api/atlas.bin`；WS 接收增量；悬停按需 `/api/lineage/{id}`；QuickLook 按需 `/api/quicklook/{id}`；Diff 按需 `/api/quicklook` + WebGPU wipe。

## 5. 数据模型

### 5.1 文件节点

`FileNode` 关键字段：

- `id: u64` 内部 ID
- `uri: lineagefs://file/<blake3_hash>` 内容地址
- `absolute_path` 物理路径（唯一）
- `file_name` / `extension` / `kind`
- `size_bytes` / `created_at_ms` / `modified_at_ms`
- `cdc_chunk_hashes: Vec<u64>` 解包后 FastCDC 分块哈希
- `version_stack_id` / `island_id`
- `pos_x` / `pos_y` / `is_pinned`
- `blake3_hash` / `archived`

> 注意：`uri` 不强制唯一。相同模板内容在不同路径会产生相同内容 URI；`absolute_path` 唯一，`blake3_hash` 建索引。Bridge `resolve_uri` 按 hash 返回首个匹配文件。

### 5.2 版本栈

`VersionStack { id, member_file_ids, head_file_id, stem_title }`。成员按 `(modified_at_ms, id)` 排序，最后一个是 HEAD。

版本栈合并规则：

1. 同扩展名 + 归一化 stem + **同父目录**；
2. 解包后 FastCDC 分块重合度 > 阈值（同父目录、同扩展名）；
3. MinHash LSH 兜底（同父目录、同扩展名、相似度 > 阈值）。

同父目录约束用于防止不同项目的 `analysis.py`、`README.md` 等模板文件被误折叠。

### 5.3 四类血缘

| 类型 | 规则 | 置信度 |
|---|---|---|
| `version_evolution` | 版本栈相邻成员 | 0.95–0.99 |
| `explicit_reference` | 代码/Markdown/LaTeX/HTML/Notebook 中显式路径引用 | 0.95 |
| `temporal_derivation` | 15 分钟窗口 + 扩展名流向 + 同 stem；同目录优先，无同目录前驱时跨目录回退 | 0.75 |
| `semantic_affinity` | 本地 64 维 hashed embedding 余弦 + 关键词倒排；仅文档类 | 0.55–0.9 |

### 5.4 岛屿与布局

- `dbscan_islands`：血缘边权重构建邻接；目录邻居（每目录最多 8 个）兜底；`min_pts=3`。
- `stress_majorization`：岛屿质心应力布局；pinned 岛屿不移动。
- `resolve_overlaps`：保序局部排斥。
- `laguerre_voronoi`：加权疆域边界多边形。
- `layout_files_in_islands`：岛屿内 phyllotaxis + 空间哈希防重叠；pinned 卡片优先。

## 6. SQLite WAL 与归档

- `Store::open`：`journal_mode=WAL`、`synchronous=NORMAL`、`foreign_keys=ON`、`mmap_size=256MB`。
- 表：`files`、`file_features`、`version_stacks`、`version_stack_members`、`lineage_edges`、`islands`、`archive_transactions`、`archive_moves`、`thumbnails`、`meta`。
- `replace_graph`：冷扫描批量替换；批量前删除二级索引、`synchronous=OFF`，批量后重建索引并恢复 `NORMAL`。
- 归档：`archive_old_versions(stack_id)` 把旧版本移动到 `.lineage_archive/<stem>/`，写事务与移动记录；`restore_archive(tx_id)` 逆序移回；失败自动回滚已移动文件。
- 零侵入：扫描/监听/预览不修改原始文件；归档前挂载目录 SHA-256 变更数为 0。

## 7. 守护进程 API

### 7.1 HTTP

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/health` | 健康、统计、ws_token、bridge 信息 |
| GET | `/api/meta` | files / islands / stacks / edges / stats |
| GET | `/api/instances.bin` | GPU 卡片实例二进制（48 字节/实例，可按 bbox 过滤） |
| GET | `/api/islands` | 岛屿列表 |
| GET | `/api/lineage/{id}` | 文件 + 上游/下游邻居 |
| GET | `/api/stack/{id}` | 版本栈详情 |
| GET | `/api/quicklook/{id}` | 类型化预览数据（text/pages/rows/url/kind） |
| GET | `/api/thumbnail/{id}?size=` | PNG 缩略图（缓存） |
| GET | `/api/raw/{id}` | 原始文件（支持 Range） |
| GET | `/api/atlas.bin` | BC7 图集（32 头 + tile 表 + 16MB BC7） |
| GET | `/api/export/topology?island_id=` | 导出拓扑 JSON |
| GET | `/api/pdfdecomp/{id}` | PdfDecomp 深链 URL + bridge token |
| POST | `/api/export` | `{island_id?, out_path?}` |
| POST | `/api/archive` | `{stack_id}` |
| POST | `/api/restore` | `{transaction_id}` |
| POST | `/api/pin` | `{file_id?|island_id?, pinned}` |
| POST | `/api/move` | `{file_id, x, y}`（钉死） |
| POST | `/api/move_island` | `{island_id, x, y}`（钉死） |
| POST | `/api/rescan` | 触发局部差量校验 |
| POST | `/api/open` | `{file_id}` 调用系统默认应用 |

### 7.2 WebSocket

`ws://127.0.0.1:47820/ws?token=<ws_token>`。连接后服务端发 `hello`；事件：

- `graph_delta`：`upserted_files` / `removed_file_ids` / `upserted_islands` / `removed_island_ids` / `upserted_stacks` / `removed_stack_ids` / `added_edges` / `removed_edge_ids` / `duration_ms`
- `graph_reloaded`：归档/还原后重载
- `file_moved` / `island_moved` / `pin_updated`
- `rescan_started` / `rescan_complete` / `index_error` / `lagged`

## 8. WebGPU 光学看片台

### 8.1 渲染

- 背景管线：全屏三角形，径向渐变 + 自适应网格 + 暗角。
- 卡片管线：实例化 6 顶点四边形；48 字节实例（pos/size/uv_rect/stack_depth/highlight/file_id）；圆角 SDF；按 highlight 着色（hover 琥珀、ancestor 琥珀、descendant 青色、selected 品红）；版本栈深度显示琥珀边。
- Overlay 管线：岛屿多边形填充/描边 + 悬停血缘贝塞尔光弧（上游琥珀、下游青色）+ 箭头/端点。
- 图集：`/api/atlas.bin` 的 BC7 4096² 图集；不支持 BC7 时程序化 RGBA 1024² fallback。
- VRAM：宏观 16MB + 微观池 64MB + 缓冲约 4MB；状态栏显示 `VRAM xx / 384 MB`。
- Canvas2D fallback：无 WebGPU 时用 2D canvas 绘制背景/卡片/overlay，保证可看片。

### 8.2 交互

- 滚轮以光标为中心缩放；拖拽平移；`F` 适配全图。
- 悬停卡片：点亮血缘光弧、tooltip、底部版本胶片条；按需拉取 `/api/lineage/{id}`。
- 点击卡片：检视器显示路径/大小/类型/岛屿/版本栈/上下游/关键词/操作。
- `Space`：打开/关闭 QuickLook；`←/→` 翻版本；`Esc` 关闭。
- 双击卡片：QuickLook；双击岛屿：聚焦。
- 右键卡片/岛屿：预览、打开、定位、钉死/解除、归档旧版本、GPU Diff、导出拓扑、复制 URI、PdfDecomp。
- `Shift`+拖卡片：移动并钉死（`/api/move`）；`Alt`+拖岛屿：移动并钉死（`/api/move_island`）。
- 搜索：按文件名/URI/扩展名过滤，回车或点击定位。
- 岛屿列表：点击选中并聚焦；minimap 点击跳转。
- QuickLook：PDF 分页、表格、代码高亮、Markdown、图片、音视频、二进制空态；版本胶片条；GPU 卷帘门 Diff + 文本差异。

## 9. Bridge 协议

回环 WebSocket `ws://127.0.0.1:<port>/bridge`，首包必须 `{"type":"auth","token":"..."}`，5 秒超时；失败返回 `unauthorized` 并关闭。

请求类型：

- `ping` → `pong`
- `subscribe` → `subscribed`；之后推送 `file_changed` / `archive_updated`
- `resolve_uri {uri}` → `file_info`
- `read_chunk {uri, offset, length}` → `chunk {data_base64, eof}`（最大 1MiB）
- `apply_patch {uri, base_hash, patch_base64, save_mode, patch_mode, new_name?}`：
  - `save_mode`: `new_version`（默认，生成 `_vN` 文件）或 `in_place`
  - `patch_mode`: `replace`（默认）或 `append`
  - `base_hash` 不匹配返回 `hash_mismatch`
  - 目标路径必须在挂载根内
- `export_topology {island_id?}` → `topology`
- `archive_stack {stack_id}` → `archive_result`
- `restore_transaction {transaction_id}` → `restore_result`

集成测试：`crates/lineagefs-bridge/tests/bridge_ws.rs`（坏 token、resolve/read/patch 三种模式、hash_mismatch、topology、subscribe 事件、archive/restore）。

## 10. Tauri 桌面壳

- `tauri.conf.json`：`productName=LineageFS`、`identifier=ai.lineagefs.desktop`、窗口 1440×900、最小 1100×700、`url=http://127.0.0.1:47820`、`frontendDist=../../lighttable-web/dist`。
- `main.rs`：启动时探测 127.0.0.1:47820；未监听则解析 daemon 可执行文件、root、db、web-dist 并 spawn；窗口销毁时 kill 子进程。
- 路径解析：环境变量优先；否则从当前 exe/cwd 向上查找 `target/release|debug/lineagefs-daemon.exe`、`demo_data`、`packages/lighttable-web/dist`；最后回退 `~/LineageFS` 与资源目录。
- 图标：`icons/32x32.png`、`128x128.png`、`128x128@2x.png`、`icon.ico`。
- 状态：`cargo check`、`cargo build`、`tauri build --bundles nsis` / `msi` 通过；NSIS 5.0MB + MSI 7.1MB 已产出；NSIS 已静默安装并启动（120/4/24/436，截图 17）；MSI 已静默安装并启动（120/4/24/435，WebGPU 82fps/20MB，截图 19）；daemon 启动失败错误页已实测（截图 18）；另产出 `release/LineageFS-portable-win64.zip`（126 项）。

## 11. 基准与验收

### 11.1 已实测

| 项目 | 结果 |
|---|---|
| core tests | 23 passed |
| store tests | 2 passed（含 archive/restore roundtrip） |
| gpu tests | 4 passed（RTX 4060 Vulkan，BC7=true，timestamp=true） |
| bridge tests | 3 passed |
| accuracy gate | accuracy=1.0，5/5 |
| demo scan | 120 files / 4 islands / 24 stacks / 436 edges / 39ms（工作区 demo_data 最终实测） |
| demo WebGPU | 101 fps / 9.9ms / VRAM 20MB / BC7 4096² |
| 100k scan | ✅ 优化后最佳 7.21s，连续 7.2–7.6s（collect 0.61s / analyze 2.91s / infer 1.88s / dbscan 0.64s / store 1.42s）；Desktop 首次 109.3s；Defender 抖动时 analyze 可到 59s |
| watcher | 冷态首次 create 10.9–12.5ms；热态 create 10.3ms / modify 0.11–0.15ms / delete 1.1–2.2ms；全部 <50ms |
| 零侵入 | demo_data 120 文件 SHA-256 变更 0 |
| 质心稳定 | 新增 500 文件后既有 4 岛屿 max_shift_px=0 |
| 100k GPU | release `gpu_bench`：GPU 0.140ms/帧、CPU 0.918ms、p95 1.07ms、VRAM 80MB（1920×1080，RTX 4060 Vulkan，BC7） |
| 100k 浏览器 | 真实 100k 图（100,020 文件/19 岛屿/20,038 栈/393,167 边）Edge WebGPU BC7 4096²：加载 2.65s、全景 112fps/8.9ms、聚焦 149fps/6.7ms、VRAM 20MB；合成 100k 图 135fps/20MB；截图 12–15 |
| 归档历史 UI | `GET /api/archive/history` + 顶栏“归档历史”面板；归档→还原实测通过；截图 16 |
| Tauri 安装包 | NSIS 5.0MB + MSI 7.1MB；NSIS/MSI 均安装 + 启动通过；错误页实测；截图 17/18/19；便携 zip 6.9MB |

### 11.2 未达红线

- **100k 冷扫描 <8s 已达标**：最佳 7.21s、连续 7.2–7.6s；Desktop 首次 109.3s 与 Defender 抖动 run 68–87s 仍保留为环境对照。`analyze` 受 Defender 影响在 2.9–59s 间波动，建议受控环境复测。详见《LineageFS-构建验收报告.md》。

## 12. 已知限制与后续建议

1. **Windows Defender / 小文件 I/O**：优化后 7.21s 达标，但 Defender 抖动时 analyze 仍可到 59s；验收时建议受控环境复测。
2. **增量 create 延迟**：最终复测冷态 10.9–12.5ms、热态 10.3ms，已达标；后续可继续合并事务以支持更大图谱。
3. **100k 浏览器渲染**：合成 100k 图已实测 135fps / 20MB；真实 100k 扫描语料（393k 边）已通过 `compact=1` 省略边列表，浏览器加载复测见验收报告。后续可加视口裁剪/分块上传/实例 LOD 以支持更大规模。
4. **Tauri 打包**：NSIS/MSI 安装包、安装版启动、窗口视觉、daemon 启动失败错误页均已确认；后续可补自动更新/版本检查、归档事务 diff 预览与拓扑 JSON 导入 UI。
5. **Bridge 安全**：token 在 URL query；仅回环，建议后续改首包认证/本地 IPC。
6. **跨平台**：Windows 验证为主；Linux/macOS 需 CI 覆盖路径规范化、Tauri 依赖与 watcher。
7. **语义质量**：本地 hashed embedding 轻量、确定性、无网络；长文档语义召回有限。

## 13. 交接检查清单

- [x] Rust workspace 可编译
- [x] core/store/gpu/bridge/daemon 测试通过（core 24 / store 2 / gpu 4 / bridge 3 / daemon 4）
- [x] accuracy gate 5/5
- [x] demo 120 文件 4 岛屿
- [x] WebGPU 看片台 + 悬停光弧 + 检视器 + QuickLook + GPU Diff
- [x] 右键菜单 / 搜索 / 岛屿聚焦 / Canvas2D fallback / 归档历史与还原
- [x] 零侵入 hash-tree 变更 0
- [x] Bridge 认证/读写/patch/归档集成测试
- [x] Tauri `cargo check`
- [x] 顶层中文报告 + 截图 + CI + README
- [x] 100k 冷扫描 <8s（最佳 7.21s，连续 7.2–7.6s；Desktop 首次 109.3s 作为环境对照保留）
- [x] watcher <50ms（冷态首次 create 10.9–12.5ms；热态 create 10.3ms / modify 0.11–0.15ms / delete 1.1–2.2ms）
- [x] 质心 0px 最终复测（500 文件新增后既有 4 岛屿 0.0px）
- [x] 100k GPU headless（GPU 0.140ms/帧、CPU 0.918ms、VRAM 80MB）；浏览器真实 100k 图 112fps / 20MB、合成 100k 图 135fps / 20MB（截图 12–15）
- [x] Tauri `cargo check` + `cargo build` + `tauri build --bundles nsis/msi` + 安装版启动 + 错误页实测 + 窗口截图 17/18/19
- [x] release 产物与 SHA256SUMS（约 38MB，139 条；含 daemon、release 桌面壳、NSIS/MSI 安装包、便携 zip）
- [x] 标准 git 仓库：`lineagefs/` 独立仓库、私有远端 `xyykmkefke/lineagefs`、`main` 分支、`v1.0.0` 标签

## 14. 复现命令速查

```bash
cd "C:\Users\user\Desktop\LineageFS  工作区\lineagefs"

# 测试
cargo test -p lineagefs-core -p lineagefs-store --lib
cargo test -p lineagefs-gpu --lib -- --nocapture
cargo test -p lineagefs-bridge --test bridge_ws
cargo run -q -p bench-corpus -- accuracy --json

# demo
cargo run -q -p bench-corpus -- demo --out demo_data
./target/release/lineagefs-daemon.exe scan --root demo_data --db demo.db --json
./target/release/lineagefs-daemon.exe serve --root demo_data --db demo.db --bind 127.0.0.1:47820 --web-dist packages/lighttable-web/dist
# 服务既有 DB 快照（不做启动 diff）：追加 --no-diff --no-watch

# 100k（注意 C 盘空间，测完清理）
./target/release/bench-corpus.exe generate --out bench_100k --count 100000 --json
./target/release/lineagefs-daemon.exe scan --root bench_100k --db bench_100k.db --json
./target/release/bench-corpus.exe hash-tree --root demo_data --out hash_before.json

# Web
cd packages/lighttable-web && npm install && npm run build

# Tauri
cd packages/shell-desktop/src-tauri && cargo check
npx --yes @tauri-apps/cli@2.13.1 build --bundles nsis
```


## 15. 仓库与版本控制

- 仓库位置：`lineagefs/`（工作区子目录即 git 仓库根；顶层报告、截图与 `release/` 保留在仓库外）。
- 远端：`origin` → `https://github.com/xyykmkefke/lineagefs.git`（private，默认分支 `main`）。
- 标签：`v1.0.0`（annotated tag，指向最新 `main`）。
- 仓库结构：Rust workspace（5 crates + bench-corpus）、Web 看片台、Tauri 桌面壳、`docs/` 五份报告副本、`benchmarks/`、`.github/workflows/`、`scripts/package_release.py`、README/CHANGELOG/LICENSE/.gitignore/.gitattributes/.editorconfig。
- 提交历史：按模块拆分的线性提交（workspace 初始化 → core → store → gpu → bridge → daemon → web → desktop → bench → ci → docs → release 脚本同步 → 交接文档）。
- 入库文件：85 个；`target/`、`node_modules/`、`dist/`、`demo_data/`、`*.db`、日志（除 `benchmarks/*.log`）等已忽略。
- 发布目录 `release/` 由 `python scripts/package_release.py` 生成，脚本已改为相对路径定位并同步 LICENSE/CHANGELOG/docs，`SHA256SUMS.txt` 139 条校验通过。
