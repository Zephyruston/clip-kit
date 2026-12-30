# 90-roadmap: 里程碑与退出标准

Status: stable v1 · Owner: clip-kit · Last updated: 2026-12-19

## 1. 里程碑总览

| 里程碑 | 用户可见目标 | 范围 | 状态 |
| ------ | ------------ | ---- | ---- |
| M0 | 在 GNOME Wayland 上获得完整剪贴板历史体验（与旧 `clip-board` 功能对齐），全部剪贴板读写走 GNOME 扩展 | MOD-001 ~ MOD-004 | verified（MOD-001~004 全部 verified；MOD-004 经用户 E3 接受；真实会话验收完成） |
| M1 | 扩展到其他 Linux 桌面与分发形态 | Wayland data-control backend（KDE/wlroots/niri/COSMIC）、X11 backend、layer-shell 浮层、Flatpak/系统打包、extensions.gnome.org 评估 | draft（其间 Post-M0 增量 MOD-005 自动粘贴与 MOD-006 GUI 配置按模块看板交付） |

## 2. M0 范围（当前里程碑）

用户可观察结果：

- 运行安装脚本并按提示注销重登一次后，`Super+V` 在当前焦点显示器中央打开 GPUI 面板；
- 复制文本/图片自动进入历史；面板支持搜索、全部/文本/图片过滤、置顶、删除、两步清空、完整键盘导航（含 Alt+1..9）、
  缩略图与大图预览、失焦自动关闭；
- Enter/点击/Alt+数字写回系统剪贴板并关闭面板，默认自动粘贴到先前焦点窗口（`auto-paste` 可关闭/取消时回退手动 `Ctrl+V`）；写回不新增历史、不重排；
- 应用常驻后台、独立自启动、单实例；扩展不可用时界面明确提示，不回退 `wl-copy`/`wl-paste`；
- 数据保存在 `~/.local/share/clip-kit/`（0700/0600），不触碰旧 `clip-board` 数据/配置。

模块与依赖：

```text
MOD-001 core-history-store
   ├──▶ MOD-002 gnome-extension-bridge
   │        └──▶ MOD-004 app-integration-setup
   └──▶ MOD-003 gpui-panel-ui ──┘
```

| 模块 | 交付内容 | 依赖 |
| ---- | -------- | ---- |
| MOD-001 | 数据模型、SQLite 存储、图片/缩略图、worker、核心单测 | — |
| MOD-002 | 薄 GNOME 扩展、app D-Bus 服务、spool 传输、写回/抑制、安装脚本 | MOD-001 |
| MOD-003 | GPUI 面板全部交互与图片展示、焦点生命周期 | MOD-001 |
| MOD-004 | 唤起/定位/CLI/自启动端到端、离线状态、真机 Demo 与文档收尾 | MOD-001、MOD-002、MOD-003 |

## 3. M0 退出标准

- 四个模块均达到 `verified`：用户已验收各自 Demo；AC 有证据；独立评审有效问题已修复或记录到 `93-improvements-review.md`。
- `make verify` 通过；如有依赖/许可证变化，`make security` 通过或说明原因。
- 真机清单（`72-testing-strategy.md §5`）通过，包括真实物理 `Super+V`、中文 IME 搜索、文本+截图捕获、
  写回 `Ctrl+V`、失焦关闭、扩展离线提示、旧配置冲突只告警。
- 生产二进制/扩展无 `wl-copy`/`wl-paste` 调用，日志无内容泄露。
- 规格、ADR、`docs/ai/context.md`、README 与实际行为同步。

## 4. 交付与验收规则

- 按 `docs/delivery/README.md` 看板逐模块推进；每个模块进入 `demoable` 后 Demo 验收设为 `pending` 并立即暂停，
  必须由用户明确接受并授权继续，Agent 不得代验收或越过停点。
- 默认前一个模块 `verified` 后再开始下一个模块；M0 批量指令不豁免逐模块验收。
- M1 内容保持 draft，待 M0 验收后重新评估规格与优先级。