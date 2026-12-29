# LineageFS · 第二阶段验收报告

> 日期：2026-12-30
> 范围：在 v1.0.0（`1435e9e`）基础上执行第二阶段 15 小时自主工作计划，重点交付归档/搜索/导入体验闭环、watcher 稳定性修复、测试密度与发布刷新。
> 原则：所有数字来自本机真实命令输出；不扫描用户真实桌面/文档/下载目录；不修改原始 `demo_data`；测试写入均使用临时目录或临时 DB。

## 1. 结论摘要

- 第二阶段功能已提交并推送到 `main`：`a7c4f17`（后续清理与文档提交见仓库历史）。
- 归档体验闭环、搜索筛选/键盘导航、快捷键帮助、拓扑导入闭环全部落地，浏览器 E2E 从 19 项扩到 **42 项，42/42 通过**。
- 定位并修复归档/还原后的图漂移：根因是归档/还原物理移动文件时 watcher 立即投递事件，indexer 在 HTTP 处理函数注册抑制前就处理了事件；现在在 store 操作前设置 2.5 秒 `__all__` 抑制窗口，并在操作后按移动路径精确抑制。实测归档/还原后 `120 文件 / 4 岛屿 / 24 栈 / 430 边` 与栈 ID `1..24` 完全不变。
- 额外修复增量栈重建只写引擎不写 store 的问题：`apply_changes` 现在同步持久化 `StackChanges` 的版本演化边增删，避免 watcher 增量更新后重启/reload 丢失版本边。
- 清理编译警告：`cargo check --workspace` 零 warning；新增 `scripts/check.sh` 一键检查。
- 发布产物已刷新：新 daemon 含 `/api/import/topology` 与 watcher 抑制；Web dist 含第二阶段 UI；Tauri 安装包/便携 zip/校验和重新生成；发布标签 `v1.1.0` 与 GitHub Release 资产通过 API 手动更新（GitHub Actions 仍受账户账单阻塞，非代码问题）。
- 未完成/顺延：500k 合成压力测试、WebGPU 视口裁剪/LOD 原型、安全/无障碍审计、Tauri 关于/版本/关闭回收专项验证；已在计划表如实标注，不伪造结果。

## 2. 第二阶段交付清单

| # | 任务 | 状态 | 证据 |
|---|---|---|---|
| 1 | 第二阶段计划落盘 | ✅ | `LineageFS-第二阶段15小时自主工作计划.md`，仓库 `docs/` 副本 |
| 2 | 归档详情（完整 moves + 摘要） | ✅ | `screenshots/20-archive-detail.png`；E2E `archive-detail` / `archive-detail-toggle` |
| 3 | 归档还原确认条 | ✅ | `screenshots/21-archive-restore-confirm.png`；E2E `archive-restore-confirm` / `archive-restore-cancel` / `archive-restore-execute` |
| 4 | 归档历史状态筛选 | ✅ | E2E `archive-filters` / `archive-filter-restored` / `archive-filter-all` |
| 5 | 搜索 kind 筛选 chips | ✅ | `screenshots/22-search-filters.png`；E2E `search-filters`（7 chips）/ `search-filter-table` / `search-filter-empty` |
| 6 | 搜索结果计数/高亮/键盘导航 | ✅ | E2E `search-results` / `search-select` / `search-slash-focus` / `search-keyboard-active` / `search-keyboard-enter` |
| 7 | 快捷键帮助浮层（?） | ✅ | `screenshots/23-shortcut-help.png`；E2E `shortcut-help`（10 行）/ `shortcut-help-close` / `shortcut-help-button` |
| 8 | 拓扑导入 API + 校验 + 测试 | ✅ | store 新增 `validate_topology` / `import_topology`，daemon 新增 `POST /api/import/topology`；store 3 项、daemon 5 项测试通过 |
| 9 | 拓扑导入 UI 预览/确认 | ✅ | `screenshots/24-import-topology-preview.png`；E2E `import-dialog-open` / `import-preview` / `import-cancel` / `import-invalid-json`；临时 daemon 47821 实测确认导入：`120 文件 / 4 岛屿 / 24 栈 / 425 边` |
| 10 | E2E 扩至 30+ | ✅ | `npm run e2e`：**42 passed / 0 failed**（release demo 47820，WebGPU 165fps / 20MB） |
| 11 | 编译警告清理 | ✅ | `cargo check --workspace` 0 warning（core/store/daemon/bench-corpus 与 manifest） |
| 12 | 一键检查脚本 | ✅ | `scripts/check.sh`（check + 全量 Rust 测试 + accuracy + web build + 可选 E2E） |
| 13 | 500k 合成压力测试 | ⏳ 未执行 | 本阶段优先完成功能与稳定性；如实标注未做 |
| 14 | WebGPU 视口裁剪/LOD 评估 | ⏳ 未执行 | 现有 100k 指标保持 112–165fps / 20MB；500k/裁剪未做 |
| 15 | 安全/无障碍审计 | ⏳ 部分 | 仅做回归检查（回环绑定、token、无页面错误）；完整审计顺延 |
| 16 | 截图 20+ 与第二阶段报告 | ✅ | 截图共 24 张；本报告 + README/CHANGELOG 更新 |
| 17 | release 刷新 / v1.1.0 | ✅ | 新 daemon/Web dist/Tauri 安装包/便携 zip/SHA256SUMS；`v1.1.0` 标签与 Release 资产 |
| 18 | 清理与最终交接 | ✅ | 停止临时 daemon；清理临时目录与 `target`；release demo 运行于 47820；`git status` 干净 |

## 3. 关键修复：归档/还原后图漂移

### 现象

在启用 watcher 的 release daemon 上通过 HTTP 执行归档/还原后：

- 归档后健康计数从 `120/24/429` 变为 `119/23/411`；
- 还原后变为 `120/24/412`，且版本栈 ID 从 `[1,2,3,...]` 漂移为 `[2,4,5,...]`；
- 临时 no-watch daemon 上相同操作保持 `120/24/425` 不变。

### 根因

1. `archive_old_versions` / `restore_archive` 在 store 内同步执行 `std::fs::rename`，notify 立刻投递路径事件；indexer 线程可能在 HTTP handler 返回并注册抑制之前就处理了事件。
2. 早期抑制只按移动路径注册，且注册发生在 store 操作之后，存在竞态窗口。
3. 增量栈重建 `rebuild_stacks_for` 产出的版本演化边增删未持久化到 store（`StackChanges` 的 `removed_edge_ids` / `added_edges` 字段从未被读取），watcher 增量处理会进一步放大漂移。

### 修复

- HTTP `archive_stack` / `restore_archive` 在调用 store **之前** 注册 `__all__` 2.5 秒抑制窗口；操作完成后保留按 `original_path` / `archived_path` 精确抑制。
- `process_paths` 处理前清理过期抑制并过滤命中路径；`__all__` 窗口内直接丢弃 watcher 批次。
- `apply_changes` 同步持久化 `stack_changes` 的版本边删除与插入。
- `reload_engine` 重载后清空缩略图/图集缓存。

### 复测结果

使用新 release daemon，在全新临时副本（启用 watcher）执行 `POST /api/archive` → 1.5s → `POST /api/restore` → 1.5s：

| 阶段 | files | islands | stacks | edges | archived |
|---|---:|---:|---:|---:|---:|
| before | 120 | 4 | 24 | 429 | 0 |
| after archive | 120 | 4 | 24 | 429 | 1 |
| after restore | 120 | 4 | 24 | 429 | 0 |

栈 ID：`[1,2,3,4,5,6,7,8]` 前后完全一致（`stacks same True`）。

随后在干净 release demo 上运行完整 E2E（含归档→确认还原）：结束状态 `120 / 4 / 24 / 430`，栈 ID `[1..24]` 完整不变。

## 4. 功能与测试证据

### 4.1 Rust 测试

| 命令 | 结果 |
|---|---|
| `cargo check --workspace` | 通过，0 warning |
| `cargo test -p lineagefs-core -p lineagefs-store --lib` | core 24 passed；store 3 passed（新增 `topology_import_roundtrip_and_validation`） |
| `cargo test -p lineagefs-daemon --tests` | 5 passed（incremental 2 + server_api 3；新增 `import_topology_replaces_graph_and_validates`） |
| `cargo test -p lineagefs-gpu --lib` | 4 passed |
| `cargo test -p lineagefs-bridge --test bridge_ws` | 3 passed |
| `cargo run -q -p bench-corpus -- accuracy --json` | 5/5，`accuracy=1.0` |

### 4.2 浏览器 E2E（release demo 47820）

`cd packages/lighttable-web && npm run e2e`：

- **42 passed / 0 failed**，`no-page-errors` 通过。
- 加载：120 文件 / 4 岛屿 / 24 栈；WebGPU 165.0 fps / VRAM 20MB。
- 7 类 QuickLook 全部通过。
- 搜索：8 结果、筛选 chips 7 个、筛选表格、空结果提示、`/` 聚焦、↑/↓ 与 Enter 选择。
- 快捷键帮助：10 行、打开/关闭/侧栏按钮。
- 拓扑导出：120 节点 / 430 边；导入对话框打开、预览、取消、非法 JSON 错误提示。
- 归档：历史面板、3 个筛选、详情展开（1 条 move + 6 项摘要）、还原确认、取消、确认还原（120 文件）、已还原筛选、Esc 关闭。
- 结束状态：`120 文件 / 4 岛屿 / 24 栈 / 430 边`，无漂移。

### 4.3 截图

第二阶段新增 5 张（共 24 张，位于 `../screenshots/`）：

- `20-archive-detail.png`：归档详情展开，完整 moves 与摘要/扩展名分布。
- `21-archive-restore-confirm.png`：还原确认条（取消/确认）。
- `22-search-filters.png`：搜索 kind 筛选 chips 与结果计数/高亮。
- `23-shortcut-help.png`：快捷键帮助浮层。
- `24-import-topology-preview.png`：拓扑导入预览（120 文件 / 4 岛屿 / 24 栈 / 425 边）。

### 4.4 拓扑导入实测

- 临时 daemon 47821（no-watch）导入合法拓扑成功：`已导入拓扑：120 文件 / 4 岛屿 / 24 栈 / 425 边`。
- 单元/集成测试覆盖：合法往返、非法格式版本、悬空边目标、空拓扑、导入替换现有图并校验计数。
- Web 对话框覆盖：文件选择、预览 6 项摘要、警告、取消、无效 JSON 错误提示、确认导入、刷新 + fitAll。

## 5. 发布产物与校验

- 新 release daemon：`release/lineagefs-daemon.exe`（含 `/api/import/topology`、64MB body limit、watcher 抑制、版本边持久化修复）。
- 新 Web dist：`release/lighttable-web-dist/`（第二阶段 UI）与 `release/lighttable-web-dist.zip`。
- Tauri：重新构建 `lineagefs-desktop.exe`、NSIS `LineageFS_0.1.0_x64-setup.exe`、MSI `LineageFS_0.1.0_x64_en-US.msi`，资源含新 daemon 与 dist。
- `release/LineageFS-portable-win64.zip`、`release/SHA256SUMS.txt` 重新生成；`sha256sum -c` 全部通过。
- 干净 demo：`release/demo.db` 重新扫描为 `120 文件 / 4 岛屿 / 24 栈 / 430 边`，无归档残留；release demo 运行于 `http://127.0.0.1:47820/`。
- GitHub Release `v1.1.0`：`https://github.com/xyykmkefke/lineagefs/releases/tag/v1.1.0`（资产由 GitHub API 手动上传，Actions 账单阻塞见下）。

## 6. 阻塞与未完成项

- **GitHub Actions 账单阻塞**：账户近期付款失败/额度不足导致 workflow 无法启动（注解：`The job was not started because recent account payments have failed or your spending limit needs to be increased`）。`ci.yml` / `release.yml` 代码已就绪，账单恢复后可重新触发；本次发布资产通过本地构建 + GitHub API 手动上传。
- **500k 合成压力测试**：未执行；现有 100k 指标（真实图 112 fps / 20MB，合成 100k 135 fps / 20MB，demo 165 fps / 20MB）保持不变。
- **WebGPU 视口裁剪/实例 LOD**：未实现；当前面向 100k 规模，>100k 性能未验证。
- **安全/无障碍审计**：仅回归验证回环绑定、token 鉴权、无页面错误；系统化审计（路径越界/软链接/CSP/ARIA/focus trap）顺延。
- **Tauri 关于/版本/关闭回收 daemon 专项验证**：代码已有窗口销毁时 kill 子进程逻辑；本阶段未做独立安装版专项验证。

## 7. 复现命令

```bash
cd lineagefs
bash scripts/check.sh                      # check + Rust 测试 + accuracy + web build + 可选 E2E
cd packages/lighttable-web && npm run e2e   # 需 daemon 在 127.0.0.1:47820 或 LINEAGEFS_URL
cd ../..
python scripts/package_release.py           # 组装 release 并刷新 SHA256SUMS
cd release && sha256sum -c SHA256SUMS.txt   # 校验发布包
```

## 8. 交接状态

- `main` 已推送到 `xyykmkefke/lineagefs`；`v1.0.0` 保留指向 `1435e9e`，`v1.1.0` 指向第二阶段收口提交。
- release demo 使用干净 DB 运行在 47820；临时 daemon 与测试目录已清理。
- 下一步建议：账单恢复后触发 CI/Release workflow 复核；继续 500k 压测与视口裁剪/LOD；补安全/无障碍与 Tauri 关闭回收专项测试。
