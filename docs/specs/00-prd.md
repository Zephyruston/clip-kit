# PRD — clip-kit GNOME 剪贴板历史面板

Status: stable v1 · Owner: clip-kit · Last updated: 2026-12-30

## 1. Problem

GNOME Wayland 没有类似 Windows `Win+V` 的剪贴板历史入口，且 mutter 有意不向普通 Wayland 客户端开放
后台剪贴板监听协议（`ext-data-control-v1` / `wlr-data-control` 均不可用，且不提供 `zwlr_layer_shell_v1`）。
现有参考项目 `clip-board` 的 PoC 证明：

- 纯 X11/Xwayland `XFixes` 监听是依赖 Xwayland 桥的 workaround，只解决捕获/写回，不解决 GNOME Wayland
  的全局热键、窗口定位与焦点；
- 将整个面板 UI 放进 GNOME Shell 扩展会绑定 GJS/Shell 版本、把大量 UI 逻辑放进 `gnome-shell` 进程；
- 真正稳定的路径是“Shell 扩展负责系统集成 + 独立桌面应用负责 UI/数据”。

用户需要的是：在 GNOME Wayland 上，复制内容后自动留存文本/图片历史，按下 `Super+V` 在当前焦点
显示器中央弹出 GPUI 面板，搜索并选中历史条目后写回系统剪贴板并关闭，随后默认自动粘贴到先前焦点窗口
（`auto-paste` 可关闭或取消时回退手动 `Ctrl+V`，见 [31-auto-paste.md](31-auto-paste.md)）。
并且 **完全脱离 `wl-copy`/`wl-paste`**：所有剪贴板读写只通过 GNOME Shell 扩展完成。

## 2. Vision

```text
复制任意文本/图片 ─▶ GNOME Shell 扩展捕获 ─▶ clip-kit 核心入库（去重/限额/缩略图）
                                                    │
Super+V ─▶ 扩展调 app Toggle ─▶ GPUI 面板打开并聚焦搜索框 ─▶ 选中条目
                                                                        │
                                            扩展写回剪贴板 + 关闭面板 ◀─┘
                                                    │
扩展恢复并校验目标焦点 ─▶ 虚拟键盘注入粘贴快捷键；历史不新增、不置顶
（auto-paste 关闭/取消时回退：用户在原应用 Ctrl+V 粘贴）
```

## 3. Goals

| # | Goal | Measure |
| -- | ---- | ------- |
| G1 | 剪贴板捕获 | 复制文本或图片后 ≤ 1 s 内入库并可在面板看到；重复内容不新增行，仅置顶/保持顺序 |
| G2 | 面板唤起与交互 | 已常驻进程下，`Super+V` 到面板可交互 P95 ≤ 700 ms；搜索、过滤、键盘导航与旧版功能对齐 |
| G3 | 写回与回环 | 选中条目经扩展写回剪贴板，面板关闭；默认自动粘贴到先前焦点窗口（可关闭/取消回退手动）；写回不产生重复历史、不改变条目顺序 |
| G4 | 完全脱离 wl-clipboard | 生产二进制与扩展不调用 `wl-copy`/`wl-paste`；历史捕获、系统剪贴板写回与自回环抑制只走扩展（面板搜索框文本编辑快捷键口径见 99 D15）；扩展不可用时明确提示而非回退 |
| G5 | 隐私与安全 | 日志/错误/通知不含剪贴板原文；数据目录 0700、文件 0600；外部输入在边界校验 |
| G6 | 本地安装 | 安装脚本幂等：安装扩展（schema 编译）与 XDG 自启动（不安装 D-Bus activation service）；检测旧 `clip-board` 冲突只告警；首次需注销重登提示 |

## 4. Non-goals

- 不做逐字符虚拟键盘输入或剪贴板文本合成；自动粘贴仅注入固定粘贴快捷键（可关闭，见 31 与 99 D20），
  不引入 `ydotool`/`wtype`/uinput/portal/root 权限。
- 不做网络同步、账号、云存储、遥测。
- M0 不支持非 GNOME 桌面（KDE/wlroots/X11 会话）；仅保留 backend 边界，后续里程碑接入。
- M0 不处理富文本 `text/html`、文件 URI 列表；仅纯文本与 PNG/JPEG 图片。
- M0 不迁移旧 `clip-board` 数据；不改动旧项目的扩展、自启动与快捷键配置（只告警）。
- 不发布到 extensions.gnome.org，不做 Flatpak/系统级打包。
- 不做通用配置 UI、主题切换、多语言切换框架；M0 固定中文字符串与深色外观；Post-M0 MOD-006 仅提供自动粘贴配置浮层（开关与快捷键）。
- 不做密码管理器应用级感知以外的内容过滤（见 `70-security.md`）。

## 5. Users

- 主要用户：Fedora/Ubuntu 等 GNOME Wayland 桌面用户，频繁复制文本/截图，需要可搜索的本地历史。
- 次要用户：希望本地安装脚本一键配置的用户（接受首次注销重登加载扩展）。
- 反用户：期望无需扩展的纯单二进制方案、或需要在 KDE/wlroots 上直接使用的用户（M0 明确不覆盖）。

## 6. Success metrics

- M0 真实会话验收清单全部通过（见 `docs/delivery/modules/MOD-004-*.md` Demo 契约）。
- 500 条历史下搜索/滚动无明显卡顿，列表仅渲染可见行。
- 自动化：核心单测、隔离 headless GNOME Shell 集成测试、GPUI UI 状态测试全部通过；`make verify` 通过。
- 隐私检查：测试用标记文本不出现在任何日志/输出中；`rg` 确认生产代码无 `wl-copy`/`wl-paste` 调用。

## 7. Naming conventions (binding)

| 项目 | 约定 |
| ---- | ---- |
| crate / binary / lib | `clip-kit` / `clip-kit` / `clip_kit` |
| 应用 app_id | `org.clipkit.ClipKit` |
| GNOME 扩展 UUID / schema | `clip-kit@local` / `org.gnome.shell.extensions.clip-kit`（key `toggle-panel`、`auto-paste`、`default-paste-keybinding`、`paste-keybindings`） |
| App D-Bus | bus `org.clipkit.ClipKit`，对象 `/org/clipkit/ClipKit`，接口 `org.clipkit.ClipKit` |
| Extension D-Bus | bus `org.clipkit.ClipKit.Extension`，对象 `/org/clipkit/ClipKit/Extension`，接口同名 |
| 数据目录 | `$XDG_DATA_HOME/clip-kit/`（`history.db`、`images/`） |
| 运行时目录 | `$XDG_RUNTIME_DIR/clip-kit/`（`spool/`） |
| 协议版本 | `PROTOCOL_VERSION = 2` |

## 8. 关联文档

- 数据形状：[10-data-model.md](10-data-model.md)
- 运行时与存储：[11-runtime-core.md](11-runtime-core.md)
- GNOME 集成：[12-gnome-integration.md](12-gnome-integration.md)
- GPUI 面板：[30-ui.md](30-ui.md)
- 自动粘贴：[31-auto-paste.md](31-auto-paste.md)
- 安全、测试、路线图与计划：[70-security.md](70-security.md)、[72-testing-strategy.md](72-testing-strategy.md)、
  [90-roadmap.md](90-roadmap.md)、[91-impl-plan.md](91-impl-plan.md)、[99-key-decisions.md](99-key-decisions.md)
- 研究证据：[docs/research/spike-gpui-wayland-window.md](../research/spike-gpui-wayland-window.md)、
  [docs/research/spike-gnome-extension-bridge.md](../research/spike-gnome-extension-bridge.md)
- 架构决策：[docs/adr/0002-gpui-gnome-extension-architecture.md](../adr/0002-gpui-gnome-extension-architecture.md)