# 规格索引

本目录是 clip-kit 的编号规格集（GNOME 垂直切片 / M0）。编号即阅读与构建顺序；规格拥有意图，交付状态以
`../delivery/README.md` 看板为准。

## 文件

| 文件 | 类型 | 用途 |
| ---- | ---- | ---- |
| [00-prd.md](00-prd.md) | PRD | 问题、愿景、目标/非目标、用户、成功指标、命名约定 |
| [10-data-model.md](10-data-model.md) | 数据模型 | Content/HistoryItem/过滤状态/WriteGuard、扩展↔app 协议 v2 |
| [11-runtime-core.md](11-runtime-core.md) | 组件设计 | 进程/线程模型、单实例与 CLI、SQLite schema/权限、worker、日志 |
| [12-gnome-integration.md](12-gnome-integration.md) | 集成设计 | 薄 GNOME Shell 扩展职责、D-Bus、spool 交接、安装/自启/失败语义 |
| [30-ui.md](30-ui.md) | UI 设计 | GPUI 窗口配置、布局、输入框/IME、键盘/鼠标、生命周期、性能预算 |
| [31-auto-paste.md](31-auto-paste.md) | 功能设计 | 扩展内自动粘贴、目标窗口跟踪、焦点校验、快捷键配置与失败回退 |
| [70-security.md](70-security.md) | 横切 | 隐私/威胁模型、日志脱敏、输入校验、文件权限、测试安全要求 |
| [72-testing-strategy.md](72-testing-strategy.md) | 横切 | 单测/集成/隔离 headless GNOME E2E/cua-kit/真机清单/CI |
| [90-roadmap.md](90-roadmap.md) | 路线图 | M0 范围、模块依赖、退出标准、交付验收规则；M1 draft |
| [91-impl-plan.md](91-impl-plan.md) | 实施计划 | Phase 0–5 任务表、Spec/Module 映射、退出标准 |
| [93-improvements-review.md](93-improvements-review.md) | 延期清单 | 阶段外问题与开放项 |
| [99-key-decisions.md](99-key-decisions.md) | 决策记录 | D1–D21 关键决策与理由 |
| [feature-template.md](feature-template.md) | 模板 | 小功能规格模板（保留） |

相关：研究证据在 [`../research/README.md`](../research/README.md)，架构决策在
[`../adr/0002-gpui-gnome-extension-architecture.md`](../adr/0002-gpui-gnome-extension-architecture.md)，
交付看板在 [`../delivery/README.md`](../delivery/README.md)。

## 阅读顺序

1. `00-prd.md` → 目标与非目标。
2. `10-data-model.md` → 数据与协议形状。
3. `11-runtime-core.md` → 进程/存储/worker。
4. `12-gnome-integration.md` → 扩展与 spool/D-Bus/安装。
5. `30-ui.md` → GPUI 面板交互。
6. `31-auto-paste.md` → 自动粘贴与焦点校验（扩展内实现，真实会话 Demo 见交付看板）。
7. `70-security.md`、`72-testing-strategy.md` → 横切约束。
8. `90-roadmap.md`、`91-impl-plan.md` → 里程碑/阶段/退出标准。
9. `99-key-decisions.md`、ADR 与研究备忘 → 为什么。

## 构建顺序图

```text
Phase 0 research spikes (done)
   ├─ spike-gpui-wayland-window
   └─ spike-gnome-extension-bridge
            │
            ▼
Phase 1 工程骨架/依赖/CI
            │
            ▼
Phase 2 MOD-001 core-history-store ── Demo 验收停点
            │
   ┌────────┴────────┐
   ▼                 ▼
Phase 3 MOD-002      Phase 4 MOD-003
gnome-extension-     gpui-panel-ui
bridge               (Demo 验收停点)
   └────────┬────────┘
            ▼
Phase 5 MOD-004 app-integration-setup ── 真机 Demo 验收 → M0 verified
```