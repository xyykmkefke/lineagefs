# LineageFS 调研报告

## 1. 背景与目标

LineageFS 是一个本地优先的空间血缘文件系统：它不移动、不改写用户的原始文件，而是在 SQLite WAL 元数据层中为文件建立内容指纹、版本栈、显式引用、时间衍生、语义引力四类血缘关系，并把结果投影到一张可缩放、可悬停、可穿透预览的 WebGPU 光学看片台上。

核心目标：

1. **物理磁盘零侵入**：扫描、监听、预览、归档前均不修改原始文件；归档是显式事务，带回滚日志。
2. **容器先解包再 FastCDC**：docx/xlsx/pptx/epub/pdf 先解包为语义载荷，再计算内容定义分块，避免 ZIP/PDF 压缩字节导致版本栈失效。
3. **版本栈与四类血缘**：版本演化、显式引用、15 分钟时间衍生、本地 hashed embedding 语义引力；悬停时只点亮相关光弧。
4. **空间布局**：DBSCAN 岛屿、应力主元布局、保序局部排斥、Laguerre-Voronoi 加权疆域；已钉死/未碰撞岛屿质心稳定。
5. **WebGPU 光学看片台**：BC7 图集、4096² 宏观图集 + 256×512² 微观 LRU 池、384MB VRAM 硬上限、GPU 卷帘门 Diff。
6. **100k 文件基准**：冷启动 <8s、增量 <50ms、渲染 60fps/≤384MB、零破坏、质心 0px。

## 2. 规格拆解与模块映射

| 规格域 | 实现模块 | 关键文件 |
|---|---|---|
| 数据模型 / URI / 四类关系 | `lineagefs-core` | `model.rs`, `lineage.rs` |
| 容器解包（docx/xlsx/pptx/epub/pdf） | `lineagefs-core` | `container.rs` |
| FastCDC / MinHash / 版本栈 | `lineagefs-core` | `chunking.rs` |
| 本地 hashed embedding / 关键词 | `lineagefs-core` | `embedding.rs` |
| DBSCAN / 应力主元 / 排斥 / Voronoi | `lineagefs-core` | `layout.rs` |
| 缩略图 / PNG / 图集 tile | `lineagefs-core` | `thumbnail.rs` |
| SQLite WAL / 批量图 / 归档事务 | `lineagefs-store` | `lib.rs` |
| 扫描 / 监听 / 增量引擎 / HTTP+WS | `lineagefs-daemon` | `scanner.rs`, `watcher.rs`, `engine.rs`, `server.rs` |
| BC7 图集 / wgpu 31 渲染 / Diff | `lineagefs-gpu` | `atlas.rs`, `renderer.rs`, `bin/gpu_bench.rs` |
| 回环 Bridge / 认证 / patch / 归档 | `lineagefs-bridge` | `lib.rs`, `tests/bridge_ws.rs` |
| 光学看片台 Web UI | `packages/lighttable-web` | `main.ts`, `renderer.ts`, `quicklook.ts`, `diff.ts` |
| Tauri v2 桌面壳 | `packages/shell-desktop/src-tauri` | `main.rs`, `tauri.conf.json` |
| 100k 语料 / 准确率门 / hash-tree | `tests/bench_corpus` | `lib.rs`, `main.rs` |

## 3. 技术选型

- **Rust + Tokio + Rayon**：扫描与容器分析并行；守护进程单进程同时提供 HTTP、WebSocket、Bridge 与静态资源。
- **SQLite WAL + rusqlite bundled**：单文件元数据库，事务批量替换图；WAL 支持读写并发；归档事务日志与移动记录可回滚。
- **FastCDC（min 128 / avg 512 / max 1024）**：在解包后的语义载荷上分块；参数调小以保证单标点修改仍有 >60% 分块重合。
- **MinHash + LSH**：32×u64 签名，8 条 LSH key；用于小文档/重编辑文档的版本栈兜底。
- **本地 hashed embedding（64 维）**：无模型、无网络、确定性；配合关键词倒排与余弦阈值做语义引力。
- **DBSCAN + 目录兜底**：血缘边权重构建邻接；目录邻居（每目录最多 8 个）保证 100k 文件不会退化为 100k 个单点岛屿。
- **应力主元 + 保序局部排斥 + Laguerre-Voronoi**：岛屿质心布局；已钉死岛屿不参与移动；边界多边形用于光学疆域。
- **wgpu 31 + texture-compressor BC7**：4096² 宏观图集（最多 4096 tile），256 张 512² 微观 LRU 池；VRAM 预算 384MB；headless 渲染器用于基准。
- **axum + tower-http**：`/api/*`、`/ws`、静态 `dist`；回环绑定 127.0.0.1；WebSocket token 认证。
- **Vite + TypeScript + WebGPU**：卡片实例化、岛屿/光弧 overlay、GPU 卷帘门 Diff；无 WebGPU 时 Canvas2D fallback。
- **Tauri v2**：桌面壳启动 daemon，窗口加载 `http://127.0.0.1:47820`，退出时回收子进程。

## 4. 关键设计决策

1. **版本栈同父目录约束**：同名模板文件（`analysis.py`、`README.md`）在不同项目目录中不合并，避免跨项目误折叠；准确率门仍 5/5。
2. **语义引力只对文档类生效**：Document/Text/Pdf/Presentation/Ebook 参与语义边；code/spreadsheet/data 模板不参与，减少模板噪声。
3. **时间衍生同目录优先**：同一目录内的时间/扩展名流向优先；仅当目标没有同目录前驱时才跨目录回退（如 `scripts/plot.py -> output/chart.png`），避免 100k 项目被跨项目时间边合并成一个岛屿。
4. **URI 内容哈希不强制唯一**：`lineagefs://file/<blake3>` 是内容地址；100k 语料中相同模板内容会产生相同 URI，因此 `files.uri` 去掉 UNIQUE，保留 `absolute_path` 唯一与 `blake3_hash` 索引。
5. **归档是显式事务**：旧版本移动到 `.lineage_archive/<stack>/`，写入 `archive_transactions` / `archive_moves`；`restore_archive` 按逆序回滚；归档前挂载目录 SHA-256 变更数为 0。
6. **VRAM 硬上限**：宏观 16MB + 微观 64MB + 渲染目标/缓冲约 4MB，远低于 384MB；UI 状态栏实时显示。
7. **桌面壳加载 daemon URL**：Web UI 与 API/WS 同源，避免 Tauri 资源协议下的跨域与相对路径问题；daemon 由壳启动并在窗口销毁时回收。

## 5. 风险与限制

- **Windows Defender 实时扫描**：100k 小文件冷扫描的 `read`/`meta` CPU 计时远高于代码本身；早期实测 121–155s，优化后最佳 7.21s（连续 7.2–7.6s）已低于 8s，但 Defender 抖动时 analyze 仍可到 59s；建议在受控环境复测。
- **100k 浏览器渲染**：demo 120 文件 101fps / 20MB；100k 实例的浏览器帧率与 VRAM 尚未完整实测，`gpu_bench` release 结果需补录。
- **Tauri 打包**：`cargo check`、`cargo build`、`tauri build --bundles nsis` 均已通过；NSIS 安装包已静默安装并启动验证，窗口截图见 `screenshots/17-tauri-installed-window.png`；后续可补 MSI/自动更新。
- **Bridge 安全**：token 在 URL query 中传递，仅绑定回环；生产环境可改为首包认证或本地 IPC。
- **跨平台**：当前主要在 Windows 验证；Linux/macOS 的路径规范化、Tauri 依赖与文件监听行为需 CI 覆盖。
- **语义质量**：本地 hashed embedding 是轻量方案，不等价于神经 embedding；对长文档语义召回有限，但满足 100% 本地与确定性要求。

## 6. 参考

- 工作区形式参考：`C:\Users\user\Desktop\PdfDecomp 工作区`（顶层中文报告 + 项目子目录 + screenshots）。
- 规格：用户提供的《LineageFS v1.0.0-FINAL》。
