# LineageFS · 第二阶段 15 小时自主工作计划

> 目标：在 v1.0.0 已交付、标准仓库与 GitHub Release 已落盘的基础上，把 LineageFS 从“完整可演示”推进到“体验更顺手、数据闭环更完整、测试更密、规模更大”。
> 原则：不伪造结果；不扫描用户真实 Desktop/Documents/Downloads；不破坏物理文件零侵入、容器先解包、VRAM ≤384MB、100% 本地等硬约束；大语料与构建产物用完即清理；每项交付都要有真实命令输出或截图佐证。

## 0. 起点基线（2026-12-30）

- 仓库：`lineagefs/` → `xyykmkefke/lineagefs`（private），`main` / `v1.0.0` 指向 `1435e9e`；85+ 入库文件；docs/ 五份报告副本。
- Release：`https://github.com/xyykmkefke/lineagefs/releases/tag/v1.0.0`，12 个资产已上传，SHA256SUMS 139 条校验通过。
- 测试：core 24 / store 2 / gpu 4 / bridge 3 / daemon 4；accuracy 5/5；E2E 19 项。
- 基准：100k 冷扫描最佳 7.21s（连续 7.2–7.6s）；watcher 冷态首次 create 10.9–12.5ms、热态 0.11–10.3ms；真实 100k 看片台 112fps / 20MB，合成 100k 135fps / 20MB，demo 165fps / 20MB。
- 桌面：NSIS 5.0MB + MSI 7.1MB；NSIS/MSI 均安装并启动验证；错误页实测（截图 18）、MSI 安装窗口（截图 19）；截图共 19 张。
- 外部阻塞：GitHub Actions 因账户账单/额度被拒绝启动（非代码问题）；本地构建、测试、打包不受影响。

## 1. 15 小时时间块与任务清单

### A. 0–1.5h｜收口与计划（P0）
1. 写出本计划并落盘。
2. 确认 release demo 可访问（`127.0.0.1:47820`）、`release/SHA256SUMS.txt` 139 条通过。
3. 建立第二阶段验收清单（见第 3 节），后续滚动更新状态。

### B. 1.5–4h｜归档体验闭环（P0）
1. 归档事务详情面板：展开完整 `moves` 列表（原路径 → 归档路径、文件名、文件 ID、移动时间），不再只显示前 6 条。
2. 归档详情摘要：事务类型、状态、note、创建/还原时间、文件数、扩展名分布、占用空间提示。
3. 还原确认：点击“还原此事务”先出现确认条（列出文件数、目标目录、不可撤销提示），确认后才调用 `/api/restore`；取消不改变状态。
4. 归档历史筛选：全部 / committed / restored 切换；空态与错误态保留。
5. 复制单条归档路径、复制事务摘要（纯文本）。
6. E2E 覆盖：打开详情、筛选、取消还原、确认还原（用临时事务或只读断言）、无页面错误。
7. 截图：归档详情展开、还原确认条。

### C. 4–6h｜搜索与键盘效率（P0）
1. 搜索筛选 chips：全部 / 文档 / 表格 / 演示 / PDF / 代码 / 文本 / 图片 / 数据 / 其他（按 FileKind 归并）。
2. 搜索匹配增强：文件名、URI、扩展名、岛屿标题、关键词；结果计数与高亮匹配片段（安全转义）。
3. 键盘导航：↑/↓ 选择结果、Enter 打开、Esc 关闭；保持输入法友好。
4. 搜索历史/最近（可选，localStorage，清洗异常数据）。
5. 快捷键帮助浮层（`?`）：列出 F 适配、Space 预览、←/→ 版本、Shift/Alt 拖拽、/ 搜索、Esc 关闭。
6. E2E 覆盖筛选、键盘导航、帮助浮层；截图：搜索筛选、快捷键帮助。

### D. 6–8.5h｜拓扑导入闭环（P1）
1. 后端 `POST /api/import/topology`：校验拓扑 JSON 结构、拒绝空/非法数据、写入 store、重载引擎、广播 `graph_reloaded`；返回 files/islands/stacks/edges 统计。
2. 导入前备份/回滚策略：导入失败不破坏现有 DB；导入成功记录来源文件名与时间。
3. UI：顶栏“导入拓扑”按钮 → 文件选择/拖拽 JSON → 预览（文件数/岛屿数/边数）→ 确认导入 → 刷新看片台。
4. 单测/集成测试：合法拓扑往返、非法 JSON 400、空拓扑 400、导入后 `/api/meta?compact=1` 统计正确。
5. E2E：导出当前岛屿 → 导入对话框取消/确认 → 统计刷新；截图：导入预览。
6. 文档：API 与格式说明补入 README。

### E. 8.5–10.5h｜测试密度与代码质量（P0/P1）
1. E2E 从 19 项扩到 30+：归档详情、搜索筛选/键盘、快捷键帮助、导入预览、QuickLook 边界、空结果、错误 toast、归档还原确认。
2. Rust 测试补充：core 容器/路径边界、store 归档/导入事务、daemon 导入 API、bridge 错误路径。
3. 清理编译警告：daemon/server.rs 未使用 import、engine 未使用字段/依赖；保持 `cargo check --workspace` 尽量干净。
4. 新增 `scripts/check.sh`（或跨平台 Node 脚本）一键跑 core/store/daemon/bridge/accuracy/build/E2E；README 记录。
5. 错误路径检查：损坏 JSON、超大文件、空目录、权限拒绝、重复导入、归档冲突。

### F. 10.5–12h｜规模与渲染性能（P1，可裁剪）
1. 合成 500k 实例压力测试（浏览器注入或 benchmark 脚本），记录加载时间、fps、VRAM；不强求 60fps，如实记录。
2. WebGPU 视口裁剪/实例 LOD 评估与原型：按相机可见范围裁剪、缩小时降级绘制；保证 100k 既有指标不退化。
3. Canvas2D fallback 视口裁剪已有，补 100k/500k 对比数据。
4. 将结果写入性能表与已知限制；未达标明确标注。

### G. 12–13h｜安全、健壮性与桌面细节（P1/P2）
1. 安全审计：仅回环绑定、token 鉴权、路径越界/软链接、CORS/CSP、错误信息不泄露绝对路径。
2. Tauri：关于/版本信息浮层或菜单；版本号读取；错误页可重试（Ctrl+R 已提示）；确认关闭窗口回收 daemon 子进程。
3. Bridge/PdfDecomp：文档补充协议示例与失败返回；错误路径测试。
4. 无障碍与响应式：搜索 chips 键盘可达、modal focus、aria-label、窄屏不溢出。

### H. 13–14h｜文档、截图与发布（P0）
1. 新增/更新截图 20–24：归档详情、还原确认、搜索筛选、快捷键帮助、导入预览、500k 压测。
2. README/CHANGELOG 更新；新增《LineageFS-第二阶段验收报告.md》记录每项真实结果。
3. 若功能与构建稳定：重编 daemon/web/Tauri，刷新 `release/` 与 139+ 校验；必要时发 `v1.1.0` 标签与 GitHub Release（Actions 账单未恢复时手动 API 上传）。
4. 复跑 E2E、Rust 测试、release 校验、demo 健康。

### I. 14–15h｜缓冲、清理与交接（P0）
1. 清理 `lineagefs/target`、Tauri target、临时语料；检查 C 盘剩余。
2. 确认 release demo 运行、`git status` 干净、远端同步。
3. 汇报：完成/未完成/阻塞（含 GitHub Actions 账单）、下一步建议、复现命令。

## 2. 执行约定

- 每完成一个任务块，立即跑最小验证（`npm run build`、`npm run e2e`、对应 `cargo test`），不把失败留到最后。
- 涉及后端变更才重建 daemon；只改 Web 时用 `npm run build` + 复制到 `release/lighttable-web-dist` 验证，不无谓重编 Rust。
- 新增 UI 必须补 E2E 断言与至少一张截图；所有文案中文、无外部请求、无云端调用。
- 不修改原始 `demo_data`；需要写入的测试用临时目录/临时 DB。
- 不主动提交/推送/发 Release，除非本阶段功能稳定且验证通过；提交保持小步、语义清晰。
- 外部阻塞（GitHub Actions 账单）单独记录，不把其失败归因于代码。

## 3. 第二阶段验收清单（滚动更新）

| # | 任务 | 优先级 | 状态 | 证据 |
|---|---|---|---|---|
| 1 | 第二阶段计划落盘 | P0 | ✅ | 本文件 |
| 2 | 归档详情（完整 moves + 摘要） | P0 | ✅ | `screenshots/20-archive-detail.png`；E2E `archive-detail` / `archive-detail-toggle` |
| 3 | 归档还原确认条 | P0 | ✅ | `screenshots/21-archive-restore-confirm.png`；E2E confirm/cancel/execute |
| 4 | 归档历史状态筛选 | P0 | ✅ | E2E `archive-filters` / `archive-filter-restored` / `archive-filter-all` |
| 5 | 搜索 kind 筛选 chips | P0 | ✅ | `screenshots/22-search-filters.png`；E2E `search-filters`（7 chips） |
| 6 | 搜索结果计数/高亮/键盘导航 | P0 | ✅ | E2E `search-results` / `search-select` / `search-slash-focus` / `search-keyboard-*` |
| 7 | 快捷键帮助浮层（?） | P1 | ✅ | `screenshots/23-shortcut-help.png`；E2E `shortcut-help*`（10 行） |
| 8 | 拓扑导入 API + 校验 + 测试 | P1 | ✅ | store 3 项 / daemon 5 项测试通过；`POST /api/import/topology` |
| 9 | 拓扑导入 UI 预览/确认 | P1 | ✅ | `screenshots/24-import-topology-preview.png`；E2E preview/cancel/invalid-json；临时 daemon 47821 确认导入 |
| 10 | E2E 扩至 30+ | P0 | ✅ | `npm run e2e`：42 passed / 0 failed |
| 11 | 编译警告清理 | P1 | ✅ | `cargo check --workspace` 0 warning |
| 12 | 一键检查脚本 | P1 | ✅ | `scripts/check.sh` |
| 13 | 500k 合成压力测试 | P1 | ✅ 补充完成 | `e2e/bench-500k.mjs`：500k 实例 fit 86.8 / mid 140.9 / focused 159.8 fps；详见《第二阶段补充验收报告》 |
| 14 | WebGPU 视口裁剪/LOD 评估 | P2 | ✅ 补充完成 | CPU 视口裁剪 + 亚像素 LOD 保护；mid/focused 约 1.66×/1.57×，fit 不退化 |
| 15 | 安全/无障碍审计 | P1 | ✅ 补充完成 | 移除 permissive CORS、Host/Origin 守卫、导入/归档/还原/缩略图路径校验；ARIA + 焦点陷阱 + 7 项 E2E；详见补充报告 |
| 16 | 截图 20+ 与第二阶段报告 | P0 | ✅ | 截图共 24 张；`LineageFS-第二阶段验收报告.md` |
| 17 | release 刷新 / v1.1.0（可选） | P1 | ✅ | 新 daemon/dist/Tauri 安装包/便携 zip/SHA256SUMS；`v1.1.0` 标签与 Release |
| 18 | 清理与最终交接 | P0 | ✅ | 临时 daemon/目录清理；release demo 47820 运行；git 干净；v1.1.1 刷新 |

## 4. 已知风险与应对

- **GitHub Actions 账单阻塞**：CI/Release workflow 可能继续被拒绝启动；本地验证照常进行，发布用 GitHub API 手动上传资产，待账单恢复后再触发 workflow。
- **Rust 重编耗时**：target 已清理，首次编译约 2–4 分钟；尽量合并后端改动后一次重编，Web 改动不触发 Rust 构建。
- **100k/500k 浏览器压测内存**：Edge headless 注入 500k 实例可能占用 1–2GB；测完关闭浏览器，不写入磁盘。
- **磁盘空间**：C 盘约 35GB；测完清理 `target` 与临时语料；不生成 100k 磁盘语料，除非必要且测后删除。
- **工作区路径含双空格**：脚本统一用 `Path(__file__)` 或显式 `C:/...`，避免 Git Bash 路径转换问题。


## 5. 执行结果与偏差说明（2026-12-30 收口）

- 已完成并验证：归档详情/确认还原/状态筛选、搜索筛选/键盘/高亮、快捷键帮助、拓扑导入 store+daemon+Web 闭环、watcher 归档/还原抑制修复、版本边增量持久化修复、零警告、`scripts/check.sh`、E2E 42 项、24 张截图、第二阶段验收报告、release 刷新与 `v1.1.0`。
- 额外发现并修复：归档/还原物理移动触发 watcher 的竞态（在 store 操作前注册 2.5s `__all__` 抑制）；`apply_changes` 未持久化版本演化边增删（`StackChanges` 字段未使用）。
- 未执行/顺延：500k 合成压力测试、WebGPU 视口裁剪/LOD、完整安全/无障碍审计、Tauri 关于/版本/关闭回收专项验证；原因与现状见《LineageFS-第二阶段验收报告.md》第 6 节。
- 外部阻塞：GitHub Actions 因账户账单/额度被拒绝启动；本次 release 资产通过本地构建 + GitHub API 手动上传，账单恢复后应重新触发 CI/Release workflow 复核。
- 详细证据、复测数字与复现命令见《LineageFS-第二阶段验收报告.md》。


## 6. 补充收口（v1.1.1，2026-12-30）

- 安全加固：移除 `CorsLayer::permissive()`，新增回环 Host/Origin 守卫中间件；非回环 Host/Origin 返回 403；拓扑导入拒绝挂载根外路径；`raw`/`thumbnail`/`open`/`atlas`/`archive`/`restore` 增加规范化路径校验；Windows 打开文件改用 `explorer`。
- 无障碍：补齐 ARIA 语义/`aria-live`，三个浮层实现打开聚焦、Tab 焦点循环、关闭归还；E2E 新增 7 项无障碍断言，总数 49/49。
- Tauri 关闭回收：release 桌面壳临时端口 47823 启动后关闭窗口，桌面壳与子 daemon 均退出、端口释放，仅保留 47820 release demo。
- 500k 压测与裁剪：新增 `e2e/bench-500k.mjs`；WebGPU CPU 视口裁剪使 mid-zoom 85.1→140.9 fps、focused 101.6→159.8 fps，fit-all 基本持平（82.8→86.8 fps）。
- 详细证据、残余风险与复现命令见《LineageFS-第二阶段补充验收报告.md》。
