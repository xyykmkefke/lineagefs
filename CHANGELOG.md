# Changelog

本项目遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 风格；版本号对应 Git 标签。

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
