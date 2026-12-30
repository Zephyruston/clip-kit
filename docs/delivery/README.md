# 交付跟踪

本目录追踪多模块项目的当前交付状态、Demo 和验收证据。

- 当前状态、Demo 验收、依赖、阻塞和下一步以本文件的模块看板为准。
- 模块范围、Demo 契约、验收条件和证据历史以 `modules/MOD-NNN-*.md` 为准。
- 项目目标与里程碑以 `../specs/00-prd.md`、`../specs/90-roadmap.md` 为准。
- 规划与实施任务见 `../specs/91-impl-plan.md`。

## 状态

`draft → ready → in_progress → demoable → verified`

- `draft`：意图已识别，但范围、依赖、阻塞性未知尚未解决。
- `ready`：范围、依赖、Demo 和验收条件完整，可以开始实现。
- `in_progress`：实现已开始，尚无有效 Demo 证据。
- `demoable`：约定 Demo 已实际得到预期结果，并有证据记录；首次进入时必须停止并等待用户验收。
- `verified`：用户已接受 Demo，且全部验收条件、相关质量门禁和适用的独立评审均有证据。

`blocked` 不是状态。阻塞写入看板和模块证据日志，不覆盖当前成熟度。

“Demo 验收”独立记录为 `— / pending / accepted / changes_requested`。每个模块 Demo 后设为 `pending` 并立即停止；
只有用户明确接受并授权继续后才可恢复工作。Phase/M0 批量指令不能豁免。

## 当前焦点

- 当前里程碑：M0 — GNOME Wayland 垂直切片，功能对齐旧 `clip-board`，所有剪贴板读写只走 GNOME 扩展，无 `wl-copy`/`wl-paste`（已完成，MOD-001~MOD-004 verified）；Post-M0 增量 MOD-005 自动粘贴与 MOD-006 GUI 自动粘贴配置均已验收（verified，E5/E8；IMP-018 关闭）。
- 当前用户可见目标：`Super+V` 唤起 GPUI 面板，捕获/搜索/过滤/置顶/删除/清空/图片预览/写回完整可用；写回后默认自动粘贴并可配置/回退。
- 当前工作范围：MOD-005 auto-paste 与 MOD-006 GUI 自动粘贴配置均已由用户验收为 `verified`（MOD-006 E8，`IMP-018` 关闭）；M1 保持 draft，未开始实现。
- 研究证据：`../research/spike-gpui-wayland-window.md`、`../research/spike-gnome-extension-bridge.md`。
- 架构决策：`../adr/0002-gpui-gnome-extension-architecture.md`。

## 模块看板

| ID | 模块 | 里程碑 | 状态 | Demo 验收 | 阻塞 | 下一步 | 卡片 |
| -- | ---- | ------ | ---- | --------- | ---- | ------ | ---- |
| MOD-001 | core-history-store | M0 | verified | accepted | 无 | 已完成（E2 Demo / E3 用户接受） | [MOD-001](modules/MOD-001-core-history-store.md) |
| MOD-002 | gnome-extension-bridge | M0 | verified | accepted | 无 | 已完成（E2 Demo / E3 用户接受）；IMP-009 保持现状不恢复 D-Bus activation | [MOD-002](modules/MOD-002-gnome-extension-bridge.md) |
| MOD-003 | gpui-panel-ui | M0 | verified | accepted | 无 | 已完成（E2 Demo / E3 用户接受）；2026-12-20 按设计候选 E 重绘高密度等宽 UI 并修复列表滚动/选中可见性（E4）；同日按真机复验反馈放大图片悬停预览并改为按原图比例/可用空间自适应布局（E5，`make verify` 104 tests），真实会话视觉复验已由用户确认通过（E6）；2026-12-21 按过滤区清空与 Ctrl/Shift 多选批量删除（E8，`make verify` 110 tests，真实会话验收通过） | [MOD-003](modules/MOD-003-gpui-panel-ui.md) |
| MOD-004 | app-integration-setup | M0 | verified | accepted | 无 | 已完成（E2 真机 Demo / E3 用户接受）；2026-12-20 快捷键统一改为 `Super+V`（E4），物理热键复验已由用户确认通过（E5）；M1 保持 draft | [MOD-004](modules/MOD-004-app-integration-setup.md) |
| MOD-005 | auto-paste | Post-M0 | verified | accepted | 无 | 已完成（E5 用户接受）；自动化门禁（E1）、真实会话成功路径（E2）、隔离取消路径与独立评审修复（E3）、图片粘贴/`auto-paste=false` 确认（E4）；GUI 内配置优化另行设计（`IMP-018`） | [MOD-005](modules/MOD-005-auto-paste.md) |
| MOD-006 | auto-paste-config-ui | Post-M0 | verified | accepted | 无 | 已完成（E8 用户确认）：扩展配置 D-Bus（协议 v2）+ 面板「配置」浮层（开关/按键录制/按应用列表/离线/错误状态）；cua-kit 自动化（E7）；`IMP-018` 关闭 | [MOD-006](modules/MOD-006-auto-paste-config-ui.md) |

模块 ID 使用 `MOD-NNN`，永久稳定、不复用。卡片文件名为 `modules/MOD-NNN-<lower-kebab-slug>.md`。

## 依赖图

```text
MOD-001 core-history-store
   ├──▶ MOD-002 gnome-extension-bridge ──┐
   └──▶ MOD-003 gpui-panel-ui ───────────┴──▶ MOD-004 app-integration-setup
                                                  └──▶ MOD-005 auto-paste
                                                          └──▶ MOD-006 auto-paste-config-ui
```

## 更新规则

1. 状态或 Demo 验收变化必须同时更新本表和对应模块的证据日志。
2. 进入 `demoable` 前记录真实命令或操作、预期结果、实际结果、日期和来源。
3. 每次 Demo 后将验收设为 `pending` 并停止；Agent 不得自行验收或继续下一模块。
4. 用户接受、要求修改和授权继续均追加证据；修改后重新 Demo、重新验收。
5. 进入 `verified` 前核对用户 Demo 验收、所有 AC、相关质量门禁和适用的独立评审。
6. 代码存在不等于 Demo 已运行；Demo 已运行不等于用户已验收或模块已验证。
7. 实质范围变化先回到 spec；新能力优先创建新模块，不重写旧模块历史。
8. 证据不记录秘密、令牌、隐私数据或无关的完整日志。

详细流程见 `.agents/skills/delivery/SKILL.md`。