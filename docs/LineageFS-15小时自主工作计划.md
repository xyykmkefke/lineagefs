# LineageFS · 接下来 15 小时自主工作计划

> 目标：在 `C:\Users\user\Desktop\LineageFS  工作区` 内把 LineageFS 从“可运行”推进到“可验收、可演示、可交接”。
> 原则：先保红线与真实数据，再做体验与扩展；所有基准如实记录，不伪造；C 盘语料与构建产物测完即清理；不自动扫描用户真实 Desktop/Documents/Downloads。

## 0. 最终基线（已实测）

- Rust workspace 可编译；core 24 tests、store 2 tests、gpu 4 tests、bridge 3 integration tests 通过；accuracy gate 5/5。
- Demo：120 文件 / 4 岛屿 / 24 版本栈 / 436 边（工作区 demo_data；release demo_data 430 边）；WebGPU BC7 4096² 图集、悬停血缘光弧、检视器、QuickLook、GPU 卷帘门 Diff 已在 Edge 实测。
- 100k 语料：100020 文件 / 19 岛屿 / 20038 栈 / 393167 边；优化后最佳 7.21s，连续 7.2–7.6s；Desktop 首次 109.3s 作为环境对照。
- 浏览器 100k：真实 100k 图 Edge WebGPU 加载 2.65s、全景 112fps / 8.9ms、聚焦 149fps / 6.7ms、VRAM 20MB；合成 100k 图 135fps / 20MB。
- 红线状态：全部达标。100k 冷扫描最佳 7.21s；watcher 冷态首次 create 10.9–12.5ms、热态 0.11–10.3ms；Tauri NSIS 安装包与窗口视觉已确认。
- 已交付：顶层中文报告 5 份、截图 19 张、release（约 38MB，含 NSIS/MSI 安装包/便携 zip）、CI、README；归档历史 UI 与 PdfDecomp 深链已验证。

## 1. 时间块与任务清单

### A. 0–2h｜100k 基准与性能红线（P0）
1. 完成 100k 冷扫描阶段计时：collect / analyze / infer / dbscan / layout / store。
2. 优化 collect（快速递归遍历）、analyze（减少重复 metadata/open）、semantic（复用关键词）、store（批量索引/同步策略）。
3. 记录最终 100k 冷扫描真实耗时；若仍受 Windows Defender 限制，给出分阶段数据与可复现命令。
4. 增量延迟实测：带 watcher 启动 daemon，写入/修改/删除文件，记录 WS `graph_delta` 到达时间；目标 <50ms。
5. 质心稳定性：新增 500 随机文件，比较既有未碰撞/未锁定岛屿质心偏移，目标 0.0px。
6. 零侵入：`hash-tree` 对比归档前挂载目录 SHA-256，变更数必须为 0。
7. 10 万节点渲染：`gpu_bench` release + 浏览器 100k 实例帧率/VRAM 记录；目标 60fps、≤384MB。
8. 清理 `bench_100k`、`bench_100k.db` 与 release 临时产物，保留基准 JSON 报告。

### B. 2–4h｜Web UI 完整度（P1）
1. QuickLook 全类型验证：PDF 分页、CSV/XLSX 表格、代码高亮、Markdown、图片、音视频、二进制空态。
2. 版本胶片条：←/→ 翻版本、点击 chip、GPU Diff 滑块与文本差异。
3. 交互补齐：右键菜单（预览/打开/钉死/归档/导出/复制 URI/PdfDecomp）、搜索下拉、岛屿列表聚焦、minimap 点击跳转。
4. 拖拽钉死：Shift+拖卡片、Alt+拖岛屿；验证 `/api/move`、`/api/move_island` 与 WS 广播。
5. WS 增量：新增/修改/删除文件后 UI 卡片、岛屿、统计、版本条实时更新。
6. Canvas2D fallback 验证（禁用 WebGPU 启动 Edge），保证无 WebGPU 也能看片。
7. 截图集：总览、悬停光弧、检视器、QuickLook、GPU Diff、搜索、右键菜单、岛屿聚焦、100k 视图。

### C. 4–6h｜Tauri 桌面壳（P1）
1. `cargo check` / `cargo build` Tauri v2 壳；修复配置、图标、capability、资源路径。
2. 启动时自动拉起 daemon（端口探测、root/db/web-dist 解析、退出时回收子进程）。
3. 桌面窗口加载 `http://127.0.0.1:47820`，验证窗口标题、尺寸、最小尺寸、WebGPU 可用。
4. 打包配置检查：`tauri build` 或至少 `cargo tauri` 等价产物；记录未完成项。
5. 桌面壳冒烟：启动后 `/api/health` 正常、关闭窗口 daemon 退出。

### D. 6–8h｜测试与质量（P2）
1. 补齐 Rust 单测：增量 `apply_changes`、watcher 合并、layout 质心稳定、archive/restore、bridge 错误码。
2. 清理编译警告：unused imports/variables/deps；保持 `cargo check --workspace` 干净。
3. 错误路径：损坏容器、权限拒绝、超大文件、空目录、重复内容 URI、归档冲突。
4. 性能回归脚本：`scripts/bench.sh` / `scripts/e2e.mjs` 一键复现。
5. 安全：回环绑定、token 认证、路径越界、CSP、无云端外联检查。

### E. 8–10h｜文档、截图、release（P0）
1. 顶层中文《LineageFS-交接全案-v1.0.0.md》：定位、架构、数据模型、四类血缘、布局、GPU、Bridge、桌面壳、API、运行方式、限制。
2. 顶层中文《LineageFS-构建验收报告.md》：逐条对照规格红线，贴真实命令输出与基准 JSON；未达标项明确标注原因与复现方式。
3. `screenshots/` 整理命名与图注；`release/` 放可分发产物（daemon、web dist、Tauri 安装包/可执行、示例 DB、校验和）。
4. `.github/workflows/ci.yml`：Rust fmt/check/test、web build、bench accuracy gate。
5. README / LICENSE / 版本号统一。

### F. 10–12h｜增强与演示（P2）
1. 100k 浏览器视图：加载 100k 实例、缩放/平移、悬停命中、VRAM 统计；必要时增加按视口裁剪/实例分块。
2. 导出/导入拓扑 JSON 的 UI 闭环；归档事务历史面板（查看/还原）。
3. PdfDecomp 深链：`/api/pdfdecomp/{id}` 返回 URL，UI 打开并复制 bridge token；补充协议文档。
4. 视觉打磨：岛屿标签避让、卡片高亮、加载骨架、空态、快捷键帮助浮层。
5. 可选：Windows 安装包/绿色版 zip；应用图标与启动画面。

### G. 12–15h｜缓冲、复验与交接（P0）
1. 全量复跑：core/store/gpu/bridge tests、accuracy gate、web build、Tauri check、100k 基准、E2E 截图。
2. 清理临时文件与 C 盘占用；确认 `demo_data` 未被修改（hash-tree）。
3. 更新验收报告中的最终数字；整理“已知限制/下一步”。
4. 交付清单核对：顶层报告、screenshots、release、CI、源码目录结构。
5. 最终汇报：已完成/未完成/阻塞项，给出可复现命令。

## 2. 每 2 分钟汇报模板

- 当前任务 / 正在运行的命令或操作 id
- 最近 2 分钟产出（文件、测试、基准数字）
- 是否卡住（进程/磁盘/网络/权限）
- 下一步 2 分钟动作

## 3. 验收红线对照表（滚动更新）

| 红线 | 目标 | 当前 | 状态 |
|---|---|---|---|
| 100k 冷扫描 | <8s | 最佳 7.21s；连续 7.2–7.6s；Defender 抖动时 analyze 可到 59s | 达标 |
| 增量延迟 | <50ms | 冷态首次 create 10.9–12.5ms；热态 create 10.3ms / modify 0.11–0.15ms / delete 1.1–2.2ms | 达标 |
| 质心偏移 | 0.0px | 新增 500 文件后既有 4 岛屿 0.0px | 达标 |
| 零侵入 | SHA-256 变更 0 | demo_data 120 文件 changed=0 | 达标 |
| GPU 渲染 | 60fps / ≤384MB | demo 101fps / 20MB；真实 100k 112fps / 20MB；headless 0.14ms / 80MB | 达标 |
| 版本栈准确率 | 5/5 | 5/5 | 达标 |
| Bridge 测试 | 认证/读写/patch/archive | 3/3 | 达标 |
| Web UI | WebGPU + fallback + 截图 | WebGPU + fallback + 归档历史 + 19 张截图 | 达标 |
| Tauri 壳 | 可构建/可启动 | NSIS 5.0MB + MSI 7.1MB + NSIS/MSI 安装版启动 + 错误页实测 + 窗口截图 17/18/19 | 达标 |
| 文档/release/CI | 完整 | 5 份报告 + release + CI | 达标 |
