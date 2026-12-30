# 项目上下文

> 这是 AI 助手快速恢复上下文的事实来源。只记录稳定、已确认的信息；临时推理和聊天过程不写入此处。

## 已确认事实

- 项目名称：`clip-kit`。
- 项目目标：基于 GPUI 的桌面剪贴板 GUI 程序。
- 当前版本：`0.2.0`。
- 当前状态：M0 全部模块 verified（MOD-001~MOD-004，MOD-004 E3 2026-12-20）；Post-M0 增量 MOD-005 自动粘贴（`docs/specs/31-auto-paste.md`，schema `auto-paste`/`default-paste-keybinding`/`paste-keybindings`）已实现并通过 `make verify`（114 tests）、`make test-gnome-isolated`、`make test-install-gnome`，独立评审修复 2 项，真机成功路径/目标关闭 `no_target`/图片粘贴/`auto-paste=false` 已验证，经用户正式验收为 `verified`（E5）；MOD-006 GUI 自动粘贴配置（面板「配置」浮层 + 协议 v2 扩展配置 D-Bus 方法，`IMP-018`/D21）实现与自动化门禁/独立评审修复完成（121 tests），待真实会话 Demo 与用户验收（`in_progress`）；M1 保持 draft，未开始实现。
- 本地与 CI 的统一命令定义在 `Makefile`。
- 跨模块/多阶段功能的规格位于 `docs/specs/`（M0 设计：GPUI 主面板 + 轻量 GNOME Shell 扩展，所有剪贴板读写只走扩展，无 `wl-copy`/`wl-paste`），研究备忘位于 `docs/research/`，架构决策见 `docs/adr/0002-gpui-gnome-extension-architecture.md`。
- 多模块项目的交付状态和证据位于 `docs/delivery/`，模块看板是该目录的 `README.md`。
- `.agents/skills/{spec,research,impl,delivery}/SKILL.md` 定义了从规格到交付的工作流。

## 架构边界

- 入口层只负责进程装配、应用初始化和退出；`src/main.rs` 装配核心 worker、`AppServer`、扩展 watcher 与 GPUI 运行时（`ui::runtime`），并保留 CLI `toggle`/单实例/信号优雅退出。
- UI 层基于 GPUI，位于 `src/ui/`：`state.rs`（纯 UI 状态机与内容分类/紧凑元数据/高亮辅助）、`input.rs`（SearchInput/IME）、`images.rs`（后台图片解码与 LRU）、`icons.rs`（内联 SVG 图标数据）、`panel.rs`（高密度等宽终端风 PanelView 渲染/键鼠交互/写回协调）、`runtime.rs`（事件转发/窗口生命周期/扩展操作线程与 CancelSet）。
- 当前已实现 `src/content.rs`（内容校验与脱敏）、`src/store.rs`（SQLite 历史与图片/缩略图）、`src/worker.rs`（核心 worker 与 WriteGuard）、`src/bridge.rs`（App D-Bus 服务、ExtensionClient、watcher/写回协调）、`src/spool.rs`（私有 runtime spool 通道）、`src/selection.rs`（过滤/选择状态机与 lowercase 缓存过滤）、`src/cli.rs`、`src/logging.rs`，以及生产扩展 `extension/clip-kit@local/`（含纯函数 `autopaste.js`：accelerator/keycode/WM_CLASS 解析）、安装/隔离测试脚本与 cua-kit Demo 脚本（`scripts/demo-seed.py`、`scripts/demo-ui-cua-kit.sh`）。
- 自动粘贴：扩展在 `SetClipboard` 成功后跟踪/恢复先前非面板焦点目标、严格校验焦点后惰性创建 Clutter 虚拟键盘注入粘贴快捷键；取消时零按键回退手动粘贴；不新增 D-Bus/协议/App 写回逻辑改动（`31-auto-paste.md`、99 D20）。
- 架构决策：GPUI 主面板 + 轻量 GNOME Shell 扩展，历史捕获/系统剪贴板写回与自回环抑制只走扩展、无 `wl-copy`/`wl-paste`（ADR-0002、`docs/specs/`；搜索框文本编辑快捷键口径见 `99-key-decisions.md` D15）。

## 当前非目标

- 模板未预装数据库、网络服务、鉴权、RPC 或特定云厂商 SDK。
- 未预设微服务拆分或 HTTP API；在需求出现前保持本地单进程桌面应用模型。
- M0 不接入数据库/网络服务/鉴权/RPC/云厂商 SDK；不引入 `wl-copy`/`wl-paste` 依赖。

## 已知扩展点

- 新界面或交互：先更新功能规格，再实现视图与测试。
- 新外部依赖：明确生命周期、平台权限、失败语义和可观测性。
- 新架构决策：复制 ADR 模板并记录备选方案、后果和回滚方式。

## 变更记录

维护最近且仍有上下文价值的变更；不要把它写成逐提交镜像。

- 初始模板：建立工程骨架、健康检查、测试、容器化和 AI 协作规范。
- 清理模板：移除 HTTP 服务、OpenAPI、容器及 Web 配置相关内容，调整为剪贴板 GUI 工程骨架。
- 2026-12-19：完成 Phase 0 两份 research spike；确定 GNOME 垂直切片架构（GPUI 主 UI + 轻量 Shell 扩展 + D-Bus/spool）；产出并确认 M0 规格集、ADR-0002 与 MOD-001~004 交付卡片。
- 2026-12-19：Phase 1 骨架 + Phase 2 MOD-001 实现完成并通过 `make verify` 与独立评审修复；MOD-001 经用户 E3 接受为 verified。
- 2026-12-19：Phase 3 MOD-002（生产 GNOME 扩展、spool/D-Bus bridge、安装脚本、隔离 headless 测试、GPUI probe 夹具）实现完成，通过隔离测试与独立评审修复，进入 Demo 待验收。
- 2026-12-19：用户 E3 接受 MOD-002 并授权继续 MOD-003，同时决定保持现状不恢复 D-Bus activation（IMP-009 closed）。
- 2026-12-19：Phase 4 MOD-003（GPUI 面板 UI：窗口生命周期、SearchInput/IME、虚拟列表、过滤/导航/置顶/删除/两步清空、缩略图/大图预览 LRU、失焦 debounce、写回取消/超时协调、cua-kit Demo 脚本）实现完成，通过 `make verify`（82 tests）、`make security`、`make test-gnome-isolated`、`make test-install-gnome`、cua-kit Demo 与独立评审修复，进入 Demo 待验收。
- 2026-12-19：用户 E3 接受 MOD-003 并授权继续 MOD-004；当前所有 M0 模块中 MOD-001/002/003 verified，MOD-004 ready 待新会话开始。
- 2026-12-19：Phase 5 / MOD-004 实现、门禁与独立评审修复完成：修复扩展捕获 spool 竞态、`disable()` in-flight `SetClipboard` 回复/清理、焦点显示器跟踪与 clamp、spool 属主/runtime 校验；Store `O_NOFOLLOW`/fstat/目录/DB symlink 边界与孤儿日志；增加单实例前置探测与 `ArmWriteGuard` 写回护盾刷新；CLI/隔离/安装测试补强；同步规格（D15 搜索框快捷键口径、去除 D-Bus activation service 旧表述）与 93（IMP-008 真实 Demo 残余 open、新增 IMP-014/015）；`make verify`（87 tests）、`make security`、`make test-gnome-isolated`、`make test-install-gnome` 通过；等待用户配合注销重登执行真机 Demo。
- 2026-12-20：MOD-004 真机安装与 Demo 执行完成：真实环境 dry-run/安装/停用旧 clip-board、两次注销重登、物理 `Super+Shift+V` 居中/关闭、fcitx5 中文搜索、文本/图片/标记捕获、过滤/导航/置顶/删除/两步清空/悬停预览、Enter/点击/Alt+数字写回与 `Ctrl+V` 粘贴、自写回抑制、失焦关闭、扩展离线与停止 app 提示、日志/权限/spool 检查全部通过；真机期间修复扩展 frame rect 0×0 居中重试与 UI 悬停覆盖层点击转发（88 tests）；最终门禁通过，MOD-004 进入 `demoable + pending` 等待用户验收。
- 2026-12-20：用户 E3 审阅 MOD-004 真机 Demo 并明确接受；MOD-004 更新为 verified，M0（MOD-001~MOD-004）验收完成；M1 保持 draft。
- 2026-12-20：收尾 `93-improvements-review.md` 遗留项：IMP-001 对齐 GPUI v0.3.0 上游 apt 依赖列表（本地 `make verify` 通过；真实 GitHub Actions 首次运行后确认通过，IMP-001 closed）；IMP-002 记录 zbus 5.19/6.7 长期共存理由（99 D16）；IMP-003 CI security job 改用 `cargo-audit` CLI 并收敛权限；IMP-013 启用 `gpui` dev-dependency feature `test-support`，新增 7 个 `PanelView` 组件级测试（`make verify` 95 tests 通过）。
- 2026-12-20：关闭 93 其余 P3 遗留项：IMP-005 图片读取保留 hash/header 校验去掉重复解码；IMP-007 扩展 spool 改用 `GLib.open(O_NOFOLLOW)` + fd 元数据 + `GioUnix.InputStream` 并补隔离测试；IMP-014 `row_meta` 随列表刷新裁剪 + 组件测试；IMP-015 信号改为事件驱动退出并移除 50 ms 轮询；同步 11/12/70 规格，`make verify`（97 tests）/`make test-gnome-isolated` 通过。
- 2026-12-20：按用户选定的设计候选 E 重绘面板 UI 为高密度等宽（终端风）：窗口 480×620、30px 统一行高、22/46/1fr/96/44 列网格、类型标签（TXT/IMG/URL/MAIL/CMD/CODE，按 id 缓存）与快选序号、紧凑元数据列（`1L·40B·8m`/`1200x800·now`）、搜索匹配高亮、`[清空]/[esc]` 头部与 3 秒倒计时条、悬停/选中显示置顶/删除 SVG 图标（移除单独粘贴按钮，点击行写回）、TUI 风格图片预览卡（按悬停行上下半区贴底/贴顶）、状态栏计数与快捷键提示；系统等宽字体栈解析（JetBrains Mono/Noto Sans Mono 等 + CJK 回退）；同步 `30-ui.md`、README 与 cua-kit Demo 脚本坐标；`make verify`（99 tests）通过，隔离环境截图验证过列表/搜索高亮/悬停预览；随后修复真机反馈的列表滚动问题（GPUI 首次布局因宽度变化丢弃 uniform size hint，导致未测量行高度为 0、下箭头越过首屏后选中项跑出视口且滚轮只能滚动约一屏）：改为按统一 `ROW_HEIGHT` 计算滚动锚点，并在首次布局后重新写入 uniform hint 且恢复锚点（补回归测试 `panel_repeated_down_at_end_keeps_last_row_selected_and_visible`、`panel_wheel_scroll_uses_uniform_row_heights`）；`make verify`（101 tests）通过并更新安装重启（PID 180572）。
- 2026-12-20：按用户要求将全局唤起快捷键从 `Super+Shift+V` 统一改为 `Super+V`：扩展 schema 默认值改为 `['<Super>v']`，安装脚本冲突告警/提示与 `scripts/test-install-gnome.sh`（新增 schema 默认值断言）同步，更新 README/规格/交付文档当前口径（历史真机证据保留原 `Super+Shift+V` 记录）；`make test-install-gnome`、`make test-gnome-isolated` 通过，重新安装并重载扩展，真实会话注入 `super+v` 可打开面板。
- 2026-12-20：按真机复验反馈完善图片悬停预览：`PreviewLayout` 按原图宽高比自适应卡片尺寸（外框最大宽 420px、图片区最大高 340px、最小卡片宽 220px），并按悬停行上/下可用空间选边与收缩，确保不遮挡悬停行与操作按钮；新增 2 个布局单测与 1 个悬停组件测试，同步 `30-ui.md`、MOD-003 证据；`make verify`（104 tests）通过；用户确认真实会话视觉复验通过（MOD-003 E6），并确认物理 `Super+V` 复验通过（MOD-004 E5）。
- 2026-12-20：旧项目 `clip-board` 扩展方案文档蒸馏到 `docs/research/study-legacy-clip-board.md`（GNOME 剪贴板机制与坑、方案一/二演进、隔离测试方法、E2E 诊断）；研究索引已同步。
- 2026-12-20：修复 GNOME 窗口列表中 clip-kit 无图标、无程序名：`PanelView::new` 设置窗口标题 `clip-kit`；新增 `assets/icons/org.clipkit.ClipKit.svg`；安装脚本写入 `~/.local/share/applications/org.clipkit.ClipKit.desktop`、安装 hicolor 图标并刷新图标缓存，卸载同步清理；补 `panel_sets_wayland_window_title` 单测与安装脚本断言，同步 `30-ui.md`/`12-gnome-integration.md`/README；`make verify`（105 tests）、`make test-install-gnome`、`make test-gnome-isolated` 通过；真实会话重装并重启进程后截图确认窗口列表显示琥珀色剪贴板图标与 `clip-kit` 名称（MOD-003 E7、MOD-004 E6）。
- 2026-12-20：开源发布到公开 GitHub 仓库 `Zephyruston/clip-kit`（单提交历史，历史中的本机路径/扩展列表等已脱敏）；首次 GitHub Actions run `50611552979` 通过：verify job 在 `ubuntu-latest` 安装 apt 依赖并通过 `make check`/`fmt-check`/`lint`/`test`/`build`，security job 通过 `cargo audit`/`cargo deny`；CI action 固定为 `actions/checkout@v7.0.1`、`Swatinem/rust-cache@v2.9.3`、`taiki-e/install-action@v2.91.5`、`EmbarkStudios/cargo-deny-action@v2.1.5`、`dtolnay/rust-toolchain@stable`；93 IMP-001 关闭。
- 2026-12-21：清空按钮作用域改为跟随当前过滤区（全部/文本/图片，按钮文案与成功 toast 同步；仅清未置顶项、忽略搜索关键词，切换过滤区/搜索词取消确认）；新增 `Ctrl+点击`/`Shift+点击` 多选与 `DeleteMany` 单事务批量删除，`Esc` 在多选时先取消多选，列表行显示 `●` 多选标记、状态栏显示已选数；同步 `30-ui.md`、`11-runtime-core.md`、`99-key-decisions.md` D17、README 与单测/组件测试。
- 2026-12-25：新增长文本悬停预览：多行或行预览被截断的文本行悬停时显示 TUI 风格覆盖卡（保留换行的原文摘录，最多 1200 字符/32 行，正文最多 18 行 324px，超出标记 `已截断`），按可用空间放在悬停行上/下不遮挡行与操作按钮，点击覆盖层等价点击该行；短单行文本不触发；同步 `30-ui.md`、README 与状态/布局/面板组件测试。
- 2026-12-25：新增本地迭代更新脚本 `scripts/update-local.sh` / `make update-local`：构建 release 二进制、调用 `scripts/install-gnome.sh` 刷新本地安装，并优雅停止旧 `clip-kit` 进程后通过 systemd 用户瞬态单元 `clip-kit-local.service`（无 systemd 回退 `gtk-launch`）启动新版本；支持 `--no-build` 与 `--dry-run`；同步 README 与 MOD-004 证据。注意正常登录启动仍由 XDG autostart 负责，瞬态单元仅用于当前会话更新重启。
- 2026-12-25：新增 GNOME 顶栏系统托盘图标：扩展 `enable()` 在 status area 右侧添加原生 `PanelMenu.Button`（图标 `extension/clip-kit@local/icons/clip-kit-symbolic.svg`，缺失回退 `edit-paste-symbolic`），左键复用 `_callAppToggle()` 触发 app `Toggle`，与 `Super+V` 相同 `NO_AUTO_START`/失败通知；`disable()` 销毁指示器；不依赖 AppIndicator/StatusNotifier 扩展（99 D18）。隔离测试新增 `tray_indicator_added` 断言与安装脚本图标文件断言；同步 `12-gnome-integration.md`、99 D18、README 与 MOD-004 E8。注意 GNOME Shell 缓存已导入扩展模块，更新扩展后需注销重登（仅 disable/enable 不会加载新代码）。
- 2026-12-25：依赖更新与适配：应用直接依赖升级到 `zbus 6.8.0`（关闭默认 feature，启用 `default-rt`/`proxy`/`service`/`tracing`；兼容更新 `libc 0.2.192`、`thiserror 2.0.24`），`src/bridge.rs`、`src/ui/runtime.rs` 测试与 `tests/gnome_bridge.rs` 改为 async API + 专用线程 `zbus::block_on`，保持同步桥接口与线程/channel 边界；`Cargo.lock` 仍含 `gpui_platform` 依赖链传递的 zbus 5.19（99 D16 更新、93 IMP-002 记录）。`make verify`、`make test-gnome-isolated` 通过。
- 2026-12-25：配置 cargo-dist 0.32.0 发布流水线：新增 `dist-workspace.toml`（`x86_64-unknown-linux-gnu`、`shell` installer、`install-path = "~/.local/bin"`、`github-build-setup = "../build-setup.yml"`、`github-action-commits` 固定 `actions/checkout@v7.0.1`）、`.github/build-setup.yml`（Linux GUI apt 依赖，放在 `workflows/` 外避免被 GitHub 当作无效 workflow）与由 `dist generate` 生成的 `.github/workflows/release.yml`；`Cargo.toml` 增加 `repository`、`[package.metadata.dist] dist = true` 与 `[profile.dist]`，并通过 `include` 把 `extension`、`assets`、`install-gnome.sh` 打进 release tar.xz；`scripts/install-gnome.sh` 兼容仓库 `scripts/` 与解压根目录并回退查找同目录 `clip-kit`；README 增加 Releases 与安装脚本链接。首个 tag `v0.1.0` 发布成功（Release workflow 全绿，附件齐全）；`dist_preflight.py` 通过。
- 2026-12-25：分发策略定为 tar.xz 归档 + 用户态安装脚本（`scripts/install-gnome.sh`）为主；Fedora RPM/COPR 作为后续意见保留（可打包扩展文件但启用仍需用户执行 `gnome-extensions enable clip-kit@local`，且与 GNOME Shell 51 耦合），记录于 99 D19 与 README「发布与分发」。
- 2026-12-25：发布流程固化到 `AGENTS.md`「发布流程（cargo-dist）」与 README「发布与分发」：版本/tag 步骤、tag 不复用、GNOME Shell 版本耦合、仅 x86_64 Linux/glibc 2.35、apt 依赖漂移处理、改 dist 配置后必须 `dist generate` 并提交，以及 `.github/build-setup.yml` 不得放回 `.github/workflows/`。
- 2026-12-30：确立并强化「GNOME 会话隔离红线」（`AGENTS.md` 最高优先级、`72-testing-strategy.md §1/§4`、`70-security.md §6`、`study-legacy-clip-board.md §3.3`）：任何涉及 GNOME Shell/扩展/`gsettings`/`dconf` 的测试、spike 或临时脚本，必须在 `dbus-run-session` 外层导出临时 `XDG_*`，并只在 session 内启动 headless shell 与执行 `gsettings`/`dconf`；禁止修改真实会话 `enabled-extensions` 等全局配置，前后校验真实 `~/.config/dconf/user` 哈希与 `enabled-extensions` 不变；一次扩展虚拟输入 spike 曾误改真实 `enabled-extensions`（已恢复并清理临时文件，未完成验证），后续实验必须先满足隔离校验。
- 2026-12-30：按 `31-auto-paste.md` 实现 MOD-005 自动粘贴：schema 新增 `auto-paste`（默认 true）/`default-paste-keybinding`（`<Control>v`）/`paste-keybindings`（终端默认规则）；扩展新增 `autopaste.js` 纯函数、目标窗口跟踪与 `ActivatePanel` 前捕获、pending/generation 协调器、焦点恢复/有界校验/稳定等待/同步复核、惰性 Clutter 虚拟键盘 evdev 注入、取消清理与 `auto_paste` 日志枚举；`disable()` 清理定时器/pending/设备引用；不新增 D-Bus/协议/App 写回逻辑改动。测试新增 `scripts/test_autopaste.js`（31 项 GJS 断言，随 `make test-gnome-isolated` 执行）、隔离 headless schema/无目标跳过断言与安装脚本 schema 断言；`make verify`（113 tests）、`make test-gnome-isolated`、`make test-install-gnome` 通过；同步 00/10/11/12/30/31/70/72/99/README/context 与 MOD-005 看板；真实会话 Demo（31 §9.1）待在用户确认下按备份/恢复流程执行。
- 2026-12-30：真实会话复验发现 `Alt+1..9` 快选写回时物理 Alt 仍按下，扩展注入 `Ctrl+V` 叠成 `Ctrl+Alt+V` 导致目标未粘贴；曾尝试扩展侧 `get_compositor_modifiers()` 检测，但 GNOME 51 隔离探测该值恒为 `0x40`（MOD4_MASK）并误取消全部注入（`modifier_held`），已移除该检测。改为面板 UI 在 `Alt+1..9` 且 `window.modifiers().modified()` 时暂存待写回条目，待 `on_modifiers_changed` 修饰键释放后再发起写回（新增组件测试 `panel_quick_select_waits_for_modifiers_release`，`make verify` 113 tests 通过）；已重新安装扩展/二进制。用户注销重登后真机复验正常：kitty/Firefox/WeChat 与 Enter/点击/`Alt+1..9` 均 `ok=true reason=injected`，无 JS 错误；`auto-paste=false` 也验证无 auto_paste 行。2026-12-30 夜深暂停剩余真机取消场景测试，遗留事项（`invalid_shortcut`/`clipboard_changed`/目标关闭最小化/`focus_mismatch`/disable pending/真机写回失败/图片粘贴/取消日志隐私、独立评审与正式验收）已记录于 `MOD-005 §7` 与 `93 IMP-016/017`；MOD-005 保持 `in_progress`。
- 2026-12-30：用户追加优化需求：希望在 clip-kit GUI 内直接点击修改 auto-paste 配置（开关与快捷键），替代仅能 `gsettings --schemadir ... set`；需先设计 app↔extension 配置接口（可能涉及协议变更/新 D-Bus 方法），已记录到 `93-improvements-review.md` IMP-018、`31-auto-paste.md §5.1` 与 `MOD-005 §7`，暂未实现。
- 2026-12-30：MOD-005 收尾与验收：隔离 headless 新增四条取消路径、真机目标关闭 `no_target` 验证、独立评审修复 2 项、用户确认图片粘贴与 `auto-paste=false` 均入库（MOD-005 E3/E4）；`make verify`（114 tests）、`make test-gnome-isolated`、`make test-install-gnome` 通过；用户确认接受 MOD-005 并标记 `verified`（Demo 验收 accepted，E5），`93 IMP-016/017` closed，`IMP-018` GUI 配置优化保持 open。
- 2026-12-30：发布 0.2.0 前依赖安全更新：为修复 RUSTSEC-2026-0724/0740/0741，直接依赖 `zbus` 6.8.0 → 6.11.0（gpui 传递链 zbus 5.19.0 → 5.19.2、zvariant 5.15.1 → 5.15.2）；`cargo audit` 无漏洞（仅剩 unmaintained 警告），`make security` 通过；`make verify`/`make test-gnome-isolated` 复验。
- 2026-12-30：按 IMP-018/D21 实现 MOD-006 GUI 自动粘贴配置：扩展 D-Bus 新增 `GetAutoPasteConfig`/`SetAutoPasteConfig`（协议 `PROTOCOL_VERSION = 2`），扩展继续拥有 schema 并由 `autopaste.js` 纯函数校验默认快捷键与 `WM_CLASS|accelerator`（长度/控制字符/`;`/`|` 限制），非法输入不落盘并返回错误枚举；面板头部新增 `[配置]` 打开设置浮层，可切换 `auto-paste`，快捷键通过按键录制录入（点击录制框直接按组合键，显示 `Ctrl+V`/`Shift+Insert` 等友好形式，底层存 accelerator），按应用规则以列表逐行新增/重录/删除（`WM_CLASS` 输入 + 录制框）；支持加载/保存/重试/离线禁用、固定错误文案与 `request_id` 防过期结果，浮层打开时列表快捷键被抑制，`Esc` 优先取消录制否则仅关闭浮层；补 GJS、Rust 组件/桥接、隔离 headless（协议 v2 与配置读写/拒绝不写 schema）测试与文档同步；独立评审 1 P1 + 3 P2 + 1 P3 全部修复；`make verify`（121 tests）、`make test-gnome-isolated`、`make test-install-gnome` 通过；随后按用户反馈修复长文本溢出/水平滚动与快捷键录制体验（点击录制框直接按组合键、按应用规则列表增删改），并用 cua-kit + 私有 bus/模拟扩展/隔离 XDG 自动化验证配置浮层（录制/添加/删除/保存持久化/裸键错误提示/Esc 取消/离线禁用，真实 dconf 与 enabled-extensions 零改动）；MOD-006 经用户验收为 `verified`（E8，IMP-018 关闭）；M1 保持 draft，未开始实现。
