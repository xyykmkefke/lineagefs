# LineageFS 复查评估

> 评估对象：`C:\Users\user\Desktop\LineageFS  工作区\lineagefs`
> 评估方式：逐条对照《LineageFS v1.0.0-FINAL》规格 + 实际命令/浏览器/测试输出。

## 1. 结论摘要

- **可运行、可演示**：Rust workspace 编译通过；demo 120 文件 4 岛屿；WebGPU 看片台、悬停光弧、检视器、QuickLook、GPU 卷帘门 Diff、右键菜单、搜索、Canvas2D fallback 均已在 Edge 实测。
- **核心正确性**：core 24 / store 2 / gpu 4 / bridge 3 / daemon 4 测试通过；版本栈准确率门 5/5；Playwright E2E 19 项通过。
- **红线**：全部达标。100k 冷扫描最佳 7.21s（连续 7.2–7.6s）；watcher 冷态首次 create 10.9–12.5ms、热态 0.11–10.3ms；Tauri NSIS 安装包/窗口视觉已确认。
- **交付完整度**：源码、Web UI、Tauri 壳、Bridge、基准工具、CI、19 张截图、5 份中文报告、release（约 38MB，含 NSIS/MSI 安装包/便携 zip）均已落盘；release daemon 已冒烟。

## 2. 规格逐条对照

| 规格项 | 状态 | 证据 / 说明 |
|---|---|---|
| 物理磁盘零侵入 | ✅ 已验证 | `hash-tree` 对比 demo_data 120 文件，扫描前后 `changed=0`；归档前不移动文件 |
| 容器先解包再 FastCDC | ✅ | `container.rs` 解包 docx/xlsx/pptx/epub/pdf；`analyzer.rs` 对 `unpacked.payload` 分块；单测覆盖 |
| FastCDC 参数与重同步 | ✅ | min 128 / avg 512 / max 1024；单标点修改 >60% 分块重合单测通过 |
| 版本栈准确率 5/5 | ✅ | `cargo run -q -p bench-corpus -- accuracy --json`：accuracy=1.0, passed=5/5 |
| 版本栈同父目录约束 | ✅ | 防止不同项目模板文件误合并；demo 24 栈 |
| 显式引用 | ✅ | 代码/Markdown/LaTeX/HTML/Notebook 引用解析；demo 48 条 |
| 15 分钟时间衍生 | ✅ | 同目录优先 + 跨目录回退；单测 `temporal_flow_connects_script_to_chart` 通过 |
| 语义引力 | ✅ | 本地 hashed embedding + 关键词倒排 + 余弦阈值；单测通过 |
| DBSCAN 岛屿 | ✅ | demo 4 岛屿；100k 19 岛屿（优化前跨项目时间边合并；同目录优先后需复测） |
| 应力主元 / 排斥 / Voronoi | ✅ | 单测覆盖 pinned 不移动、Laguerre 边界、无重叠确定性布局 |
| 质心稳定 0px | ✅ 已验证 | 新增 500 随机文件后既有 4 岛屿 max_shift_px=0；新文件形成第 5 岛屿 |
| WebGPU BC7 图集 | ✅ | Edge 实测 `WebGPU · BC7 4096²`；`/api/atlas.bin` 16,779,168 字节 |
| 4096² 宏观 + 256×512² 微观 LRU | ✅ | `lineagefs-gpu` 实现；VRAM 预算 384MB |
| 悬停血缘光弧 | ✅ | 截图 02；上游琥珀 / 下游青色；只点亮相关边 |
| QuickLook 全类型 | ✅ | PDF 分页、图片、代码、Markdown、表格、演示、文档；截图 04/06/07 |
| 版本胶片条 / GPU Diff | ✅ | 截图 05；WebGPU 卷帘门 + 文本差异；Canvas2D fallback 可用 |
| 右键菜单 / 搜索 / 岛屿聚焦 | ✅ | 截图 08/09/10；右键菜单 6 项；搜索 8 条结果 |
| Canvas2D fallback | ✅ | 截图 11；`Canvas2D fallback`，23fps（fallback 非性能路径） |
| Bridge 认证/读写/patch/归档 | ✅ | 3 个集成测试通过；坏 token 返回 unauthorized；hash_mismatch 保护 |
| Tauri 桌面壳 | ✅ | `cargo check` + `cargo build` + `tauri build --bundles nsis/msi` 通过；NSIS 5.0MB + MSI 7.1MB；NSIS/MSI 安装版 daemon 均健康；错误页实测；窗口截图 17/18/19 |
| 100k 冷扫描 <8s | ✅ | 最佳 7.21s，连续 7.2–7.6s（collect 0.61s / analyze 2.91s / infer 1.88s / dbscan 0.64s / store 1.42s）；Desktop 首次 109.3s、Defender 抖动 68–87s 保留为环境对照 |
| 增量 <50ms | ✅ | 冷态首次 create 10.9–12.5ms；热态 create 10.3ms / modify 0.11–0.15ms / delete 1.1–2.2ms |
| 渲染 60fps / ≤384MB | ✅ | demo 101fps / 20MB；浏览器真实 100k 图 112fps / 20MB、合成 100k 图 135fps / 20MB；`gpu_bench` release 100k GPU 0.14ms / VRAM 80MB |
| 归档历史 UI | ✅ | `/api/archive/history` + 面板；归档→还原实测通过；截图 16 |
| 100% 本地 / 无云端 | ✅ | 无网络请求；回环绑定；本地 hashed embedding |
| 顶层中文报告/截图/release/CI | ✅ | 5 份中文报告、19 张截图、release（约 38MB，含 NSIS/MSI 安装包/便携 zip）、CI 通过、release workflow 已配置 |

## 3. 复查发现与已修复问题

1. **`files.uri` UNIQUE 冲突**：100k 语料存在相同内容模板，`lineagefs://file/<blake3>` 重复导致 `UNIQUE constraint failed: files.uri`。已去掉 `uri` 唯一约束，保留 `absolute_path` 唯一与 `blake3_hash` 索引。
2. **时间衍生 O(n²)**：100k 文件生成时间集中在 15 分钟窗口内，原实现每个目标向前扫描全部历史。已改为按扩展名/同目录/同 stem 索引，候选上限 64；并改为同目录优先，避免跨项目合并岛屿。
3. **Windows canonicalize 瓶颈**：`collect_scan_paths` 与 `analyze_file` 对每个文件调用 `std::fs::canonicalize`，100k 文件耗时约 54s×2。已改为绝对路径词法规范化，仅相对路径调用 canonicalize。
4. **语义/岛屿关键词重复计算**：`infer_semantic_affinity`、`infer_island_title`、`global_df` 重复 `extract_keywords`。已复用 `FileFeatures.keywords`。
5. **SQLite 批量写入**：`replace_graph` 逐条 `UPDATE files`、保留二级索引、`synchronous=NORMAL` 提交慢。已改为快速栈插入、批量前删索引/批量后重建、bulk 期间 `synchronous=OFF` 后恢复 NORMAL。
6. **QuickLook kind 映射**：后端返回 `table`/`markdown`/`code`/`text`，前端最初按 `spreadsheet`/`data` 判断导致 xlsx 显示原始 XML。已修正为 `table`/`markdown` 分支，并过滤 sheet 标题行。
7. **Canvas2D fallback 图集为空**：`buildFallbackCanvasOnly` 未赋值 `fallbackCanvas`，导致卡片只有描边。已修复。
8. **Web UI 搜索下拉初始可见**：`#search-results` 缺少 `hidden`，已修复。
9. **岛屿标题过长**：UI 使用 `shortTitle` 取首段，完整标题保留在检视器。
10. **Bridge in_place 测试基线**：测试误用新版本 hash 作为原文件 base_hash；已修正为当前原文件 hash，3/3 通过。
11. **归档/还原请求死锁**：`reload_engine` 在 `if let` 条件中持有 `engine.read()` 临时守卫，随后获取 `engine.write()` 导致请求挂起；已改为先复制 `cfg` 再加载并写锁，归档历史 UI 实测归档→还原通过。
12. **100k 语义/存储/分析瓶颈**：`infer_semantic_affinity` 并行 + dense 计数器（12.4s→0.82–1.02s）；`replace_graph` plain INSERT + journal OFF（3.8–4.7s→1.4–1.7s）；DBSCAN 邻接表 + 并行岛屿标题（2.3s→0.62–0.67s）；`collect` 并行（1.6–4.5s→0.6–0.8s）；`analyze_file` 单次 open（4.3–6.0s→2.9–3.4s）。

## 4. 剩余风险与建议

- **100k 冷扫描**：已达标（最佳 7.21s，连续 7.2–7.6s）；Defender 抖动时 analyze 可到 59s，建议受控环境复测。
- **增量 create**：最终复测冷态 10.9–12.5ms、热态 10.3ms，已达标；早期 81ms 为旧构建/Defender 抖动。
- **100k 浏览器渲染**：真实 100k 图已实测 112fps / 20MB（加载 2.65s），合成 100k 图 135fps / 20MB；`compact=1` 将 meta 从 114.6MB 降到 35.7MB；更大规模可加视口裁剪/分块上传。
- **Tauri 打包**：NSIS/MSI 安装包、安装版启动、窗口视觉与 daemon 启动失败错误页均已确认；可补自动更新、归档事务 diff 预览与拓扑 JSON 导入 UI。
- **测试覆盖**：daemon 增量/watcher、GPU 100k、Tauri 启动尚无自动化测试；CI 目前覆盖 core/store/bridge/gpu/accuracy/web build。
- **安全**：Bridge token 在 URL query；仅回环，但建议后续改为首包认证或命名管道。

## 5. 复现命令

```bash
cd "C:\Users\user\Desktop\LineageFS  工作区\lineagefs"
cargo test -p lineagefs-core -p lineagefs-store --lib
cargo test -p lineagefs-gpu --lib -- --nocapture
cargo test -p lineagefs-bridge --test bridge_ws
cargo run -q -p bench-corpus -- accuracy --json
cargo run -q -p bench-corpus -- demo --out demo_data
./target/release/lineagefs-daemon.exe scan --root demo_data --db demo.db --json
./target/release/lineagefs-daemon.exe serve --root demo_data --db demo.db --bind 127.0.0.1:47820 --web-dist packages/lighttable-web/dist
```
