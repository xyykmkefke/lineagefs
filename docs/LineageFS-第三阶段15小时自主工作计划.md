# LineageFS 第三阶段 15 小时自主工作计划

> 起始状态：`v1.1.9` 已发布（12 个 CI 资产，main CI 6/6 全绿）；本地 `release/` 仍为 v1.1.8 产物，47820 demo 已停止；v1.1.9 资产下载在暂停时取消。
> 原则：100% 本地、零云端调用；不修改原始物理文件；VRAM ≤384 MB；不扫描用户真实 Desktop/Documents/Downloads；每个交付项必须有测试/实跑证据，不伪造结果。

> 执行状态（v1.2.1 已发布）：第三阶段 Block 0–8 已完成（v1.1.10 发布）；后续迭代 v1.1.11（归档自愈/备份恢复演练、FTS5、本地版本检查、发布加固）、v1.1.12（搜索异步竞态修复）与 v1.2.0（桌面端真实目录引导与多根管理、版本栈纠错与整理建议、脏数据/watcher soak、FTS5 64 KiB + trigram、归档完整备份包、CycloneDX SBOM 与 Linux/macOS CLI 发布资产）已发布；v1.2.1 完成 contentless FTS5（真实语料 DB 147.3 MB → 97.4 MB）、自动 compact、桌面壳与 47820 demo daemon 解耦、demo-roots.json 持久化与 watcher；main CI 6/6、Release 15 资产、本地 release 同步与发布产物复验通过。签名/公证接入说明见 `LineageFS-发布签名与更新说明.md`。人工 Narrator 听测为可选（本项目以视觉操作为主）。

## 时间块与任务清单

### Block 0（0–0.5h）恢复暂停点：本地 release 同步到 v1.1.9
- [ ] 重试下载 `v1.1.9` 的 12 个 CI 资产（显式 Windows 路径，网络重置时重试）。
- [ ] 同步 `release/`：新二进制、1.1.9 NSIS/MSI、portable zip、web dist、demo_data（保留 zip 时间戳）、README/CHANGELOG/LICENSE。
- [ ] 重扫本地 `demo.db`，更新 `SHA256SUMS.txt`，`sha256sum -c` 全部通过。
- [ ] 重启 `http://127.0.0.1:47820/`（v1.1.9 release daemon + CI web dist），健康 `120/4/24/436`。
- [ ] 用发布产物在临时端口复测 E2E 54/54（WebGPU + Canvas2D）与 a11y（0 violations / 0 AX failures）。
- [ ] 清理暂停遗留临时文件与下载目录。

### Block 1（0.5–2.5h）后端维护能力：`doctor` / `compact` / 归档审计导出
- [ ] `lineagefs-daemon doctor --root ... --db ... --web-dist ...`：JSON 输出 DB 完整性（`PRAGMA integrity_check`）、文件/岛屿/栈/边统计、挂载根可读性、归档事务孤儿路径检查、web dist 是否存在、版本号；错误码区分 fatal/warn。
- [ ] `lineagefs-daemon compact --db ...`：WAL checkpoint(TRUNCATE) + `VACUUM`，报告前后 DB 字节数；可 `--json`。
- [ ] store 层新增 `audit_archive()`：检查 committed 事务的归档文件是否存在、原路径是否被占用、restored 事务残留；返回结构化问题列表。
- [ ] 新增 `GET /api/archive/export?format=json|markdown`（只读）：导出全部归档事务（含 moves、摘要、统计），供审计/备份；markdown 供人读。
- [ ] 单元/集成测试：store audit 测试、daemon doctor/compact/export 测试、CLI 参数解析测试。
- [ ] README API/CLI 文档更新。

### Block 2（2.5–4.5h）归档审计与 UI 增强
- [ ] Web 归档历史面板新增“导出审计”按钮：下载 JSON / 复制 Markdown 摘要（走新 API）；toast 提示。
- [ ] 归档事务详情显示“审计状态”（正常 / 归档缺失 / 原路径占用），与 `/api/archive/export` 或 `/api/archive/audit` 对齐；高风险事务在还原按钮上给出提示。
- [ ] E2E 新增断言：归档审计导出按钮/内容、事务详情审计状态；总数增至 56+。
- [ ] a11y 审计覆盖新增控件。

### Block 3（4.5–6.5h）安全纵深：GET 读接口 token 化（cookie/header/query）
- [ ] daemon：`/api/health` 响应设置 `HttpOnly; SameSite=Strict` 会话 cookie（`lineagefs_token`），并继续返回 `ws_token`；除 `/api/health` 与静态资源外，所有 `/api/*` GET 与 POST 均校验 token（header `X-LineageFS-Token`、cookie、或 `?token=` 三者其一，常量时间比较）；WebSocket 仍校验 `?token=`。
- [ ] 前端 `api.ts`：`getHealth` 后 cookie 自动生效；`postJson` 保留 header；`<img src>`/raw/thumbnail/QuickLook URL 自动带 cookie，无需改 URL；E2E/bench 通过页面加载自动获得 cookie。
- [ ] 测试：server_api 增加无 token GET 401、cookie 200、header 200、query 200、health 放行并 Set-Cookie；E2E 直连 POST/GET 带 token；README 安全模型更新。
- [ ] 兼容：`/api/health`、`/api/meta` 等只读接口默认受保护；Tauri/Edge 同源 cookie 正常；`scripts/check.sh` 的 health curl 仍 200。

### Block 4（6.5–8.5h）无障碍与交互补强
- [ ] 归档预览对话框焦点陷阱/焦点归还 E2E 断言；E2E 总数 58+。
- [ ] `prefers-reduced-motion: reduce`：CSS 关闭 toast/过渡动画；Camera 动画在 reduced-motion 下直接到位；E2E 新增 `prefers-reduced-motion` 模式断言。
- [ ] 搜索结果/归档审计状态 aria-live 播报检查；人工无障碍清单同步新增项。
- [ ] 键盘快捷键：归档预览 `Enter` 确认（焦点在确认按钮时自然触发）、`Esc` 取消；检查无焦点丢失。

### Block 5（8.5–10.5h）性能优化与压测
- [ ] Canvas2D：评估更激进 dense LOD（<12px 1/2、<6px 1/4）或 tile 缓存/批量绘制；500k 同机对照，目标 mid-zoom ≥40 fps，不破坏 demo/E2E 视觉与断言。
- [ ] WebGPU：`updateCulling` 单遍计数 + 复写缓冲，或按需缓存；500k/1M 压测复测不退化（fit/min 保持 ≥100 fps 目标）。
- [ ] 记录压测 JSON 与报告数据。

### Block 6（10.5–12.5h）CI / 发布加固
- [ ] release workflow 增加发布前检查：`sha256sum -c` 校验、二进制扫描（拒绝 `Users.ASUS` 等本地路径）、`lineagefs-daemon --version` 校验；Windows 安装包名与版本一致。
- [ ] macOS job 扩展：除 `cargo check --workspace` 外跑 core/store/daemon tests（若跨平台稳定）。
- [ ] CI 增加 `doctor`/`compact`/审计测试运行（rust job 已覆盖 `--tests`，确认新测试纳入）。
- [ ] 本地新增 `scripts/sync_local_release.py`（下载/同步/重扫/校验/重启 47820 的一键脚本），替代手工步骤并写入 README。

### Block 7（12.5–14h）文档、报告与 v1.1.10 发布
- [ ] 更新 README、CHANGELOG、`scripts/release_README.txt`、第三阶段验收报告。
- [ ] 全量验证：`scripts/check.sh`（含 E2E 54+/58+）、a11y strict、Canvas2D/WebGPU 压测、`cargo check --workspace`、daemon/store/core/gpu/bridge 测试、`npm ci --dry-run`。
- [ ] 提交（filter-repo mailmap 清邮箱）→ 推 main → 等 CI 全绿 → 打 tag `v1.1.10` → 等 release 12 资产 → 本地 release 同步到 v1.1.10 → 重启 47820 并验证。
- [ ] 清理 `~/.capy/work/` 临时目录（保留 prepublic backup bundle 与 mailmap）。

### Block 8（14–15h）缓冲与复盘
- [ ] 修复 CI/发布/测试中发现的问题；补漏测试。
- [ ] 输出最终交付摘要、已知限制、下一步建议；更新人工无障碍清单状态。

## 交付标准

- 每个代码任务：`cargo test` 或 `npm run build` + E2E/a11y 实际通过；不弱化既有断言（仅允许为 headless 环境设置明确环境变量）。
- 发布任务：main CI 全绿 + Release workflow 成功 + 本地 `release/SHA256SUMS.txt` 全通过 + 47820 健康检查 + 发布产物 E2E 复验。
- 文档任务：README/CHANGELOG/验收报告/发布 README 一致，不包含本地真实用户名路径或密钥。
