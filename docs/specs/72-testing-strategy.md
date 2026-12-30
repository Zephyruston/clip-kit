# 72-testing-strategy: 测试金字塔、隔离夹具与真机清单

Status: stable v1 · Owner: clip-kit · Depends on: [00-prd.md](00-prd.md)、[10-data-model.md](10-data-model.md)、[12-gnome-integration.md](12-gnome-integration.md)、[30-ui.md](30-ui.md)、[31-auto-paste.md](31-auto-paste.md)、[70-security.md](70-security.md)

## 1. 原则

- 测试只用合成数据（`hello 中文 123`、`SECRET_MARKER_...`、生成的小 PNG），绝不读取或断言真实用户剪贴板内容。
- 生产路径绝不调用 `wl-copy`/`wl-paste`；测试可在隔离环境用 Xwayland `xsel` 作为外部剪贴板夹具，但 PATH 中放置
  失败 stub 的 `wl-copy`/`wl-paste` 断言生产二进制未调用它们。
- **GNOME 会话隔离红线（最高优先级）**：任何涉及 GNOME Shell/dconf/扩展的测试、spike 或临时脚本必须完全隔离：
  临时 `XDG_RUNTIME_DIR`/`XDG_CONFIG_HOME`/`XDG_DATA_HOME`/`XDG_CACHE_HOME` 必须在启动 `dbus-run-session` **外层**导出，
  并在该 session 内启动 headless `gnome-shell`、执行 `gsettings`/`dconf`。**禁止在真实会话（包括 `dbus-run-session` 外层）
  执行 `gsettings set`/`dconf write`**：即使设置了临时 `XDG_CONFIG_HOME`，`gsettings` 仍可能通过真实 session bus 命中真实
  `dconf-service`，覆盖真实 `enabled-extensions` 并停用用户全部扩展（2026-12-30 已发生并恢复的事故）。
  测试/实验前后必须比较真实 `~/.config/dconf/user` 哈希与真实 `org.gnome.shell enabled-extensions`；无法验证隔离不得运行；
  误改真实配置时立即恢复并明确报告用户。
- 不为了测试通过降低阈值/删断言；`make verify` 必须通过。

## 2. 单元测试（核心逻辑，无 GUI/无 D-Bus）

- `Content` 校验：空文本、trim、1 MB 边界、非法 UTF-8、MIME 白名单、图片 30 MB 边界、畸形图片、像素上限（构造
  header 声明的超大尺寸小文件验证拒绝而非 OOM）。
- `Content`/`Item` 的 `Debug` 脱敏：输出不含文本/字节标记。
- `Store`（临时数据目录）：schema 创建/权限（0700/0600）、插入/去重、`New`/`MovedTop`/`Suppressed`、
  pinned 排序与不淘汰、500 条上限淘汰及孤儿图片删除、删除/清空未置顶、图片缩略图生成尺寸 ≤320、
  损坏/缺失内容读取错误、未知 schema 版本拒绝。
- 过滤/搜索：大小写、中文、多行、图片 `W×H` 匹配、`KindFilter`、选中钳制与保留语义。
- 键盘/选择状态机（纯 Rust 状态转换，不依赖 GPUI 运行）：导航、Home/End/PageUp/PageDown/Alt+数字、删除/置顶后选中、
  清空两步确认 3s 超时、写回 in-flight 去抖。
- WriteGuard：write_id/hash/deadline 抑制、hint 匹配/不匹配、过期清理、队列上限 16。
- spool 路径校验：目录穿越、symlink、大小不符、非普通文件、超限、正常读写删除。
- 扩展自动粘贴纯函数（`gjs -m scripts/test_autopaste.js`，随 `make test-gnome-isolated` 执行）：accelerator
  解析（modifier 别名/大小写/字母数字/`Insert`/重复 modifier/空值/非法输入）、`WM_CLASS` class/instance
  大小写不敏感匹配与默认回退、evdev keycode 映射、按键序列 pressed/released 顺序。

## 3. 集成测试（进程内 / 临时目录）

- worker + store + channel：命令顺序、错误事件、Shutdown 退出、无 UI 线程阻塞（测试使用独立线程调用）。
- D-Bus 桥：zbus 服务在临时/隔离 session bus（`dbus-run-session`）上导出方法，验证 `GetProtocolVersion`、
  `Capture` 正常/非法参数、`Toggle` 唤醒、扩展 bus name 出现/消失状态。
- 写回链路（mock 扩展 D-Bus 服务）：app 写 spool → 调用 `SetClipboard` → 返回 true/false/超时 → UI 事件正确；
  确认失败/超时后 spool 清理、无历史变化。
- 扩展脚本语法/逻辑：在隔离 headless GNOME Shell 中加载真实 `extension/clip-kit@local/`（见 §4）。

## 4. 隔离 headless GNOME Shell 端到端（CI 可运行，参考 spike 夹具）

方法：外层临时 XDG + `dbus-run-session` → `gnome-shell --wayland --headless --virtual-monitor 1280x800`
→ 临时 `XDG_DATA_HOME` 安装真实扩展 + 编译 schema + 在 **`dbus-run-session` 内**设置 enabled-extensions → 启动被测 `clip-kit`（测试用临时
`XDG_DATA_HOME` 数据目录、`WAYLAND_DISPLAY=wayland-0`）。禁止在 `dbus-run-session` 外执行任何 `gsettings set`/`dconf write`；
运行前先保存真实 dconf 哈希与 enabled-extensions 基线，运行后校验未变化。

用例：

| # | 用例 | 断言 |
| - | ---- | ---- |
| E1 | 扩展加载与握手 | app 观察到扩展在线；`GetInfo.protocol == 2`；keybinding `_allowedKeybindings['toggle-panel'] == 3` |
| E2 | 捕获文本 | Xwayland `xsel`（夹具）写入中文/多行合成文本 → 扩展 spool → app 入库；日志/DB 条目正确；无内容日志 |
| E3 | 捕获图片 | 夹具写 PNG/JPEG（经扩展或 Xwayland 客户端）→ 入库、尺寸/缩略图文件存在且权限正确 |
| E4 | 去重与顺序 | 连续捕获 A、B、A → 顺序 A、B 按规则去重/移动，不重复 |
| E5 | 写回与自写回抑制 | 选中间条目写回：扩展被调用、剪贴板可读回（xsel 测试夹具）、历史条数与顺序不变、新增 0 条 |
| E6 | 唤起/激活/定位 | app 打开窗口后扩展 `ActivatePanel` 找到 `wm_class==org.clipkit.ClipKit` 并激活；`move_frame` 将窗口移到预期坐标；关闭后再次 Toggle 正常 |
| E7 | 扩展 OFF | 禁用/停止扩展（或 bus name 消失）→ app 显示离线状态、写回失败提示、无 wl-copy 回退调用 |
| E8 | spool 清理 | 成功/失败/取消后 spool 目录无残留；畸形 spool 被拒绝 |
| E9 | 启动/退出 | 单实例：第二个 `clip-kit toggle` 转发后退出；退出后无残留线程/临时文件 |
| E10 | 隔离校验 | 测试前后真实 dconf 哈希与真实 enabled-extensions 不变；真实扩展目录未被改动 |
| E11 | schema/安装脚本默认值 | `test-install-gnome.sh` 断言 `auto-paste=true`、`default-paste-keybinding='<Control>v'` 与 `paste-keybindings` 终端默认规则；隔离测试断言 schema 三键默认值 |
| E12 | 自动粘贴回退 | `auto-paste=true` 无历史焦点目标时 `SetClipboard` 仍成功、只记 `auto_paste ... reason=no_target`、无崩溃/无注入；`auto-paste=false` 下现有 E1–E10 全部通过 |
| E13 | 自动粘贴取消路径（隔离） | 隔离临时 XDG/schema 下验证 `invalid_shortcut`（非法快捷键）、pending 期间 `DisableExtension`（`disabled`）、外部 `xsel` 写剪贴板（`clipboard_changed`）、再次 `ActivatePanel`（`panel_opened`）均零注入且日志仅含枚举元信息 |
| E14 | 自动粘贴日志隐私（隔离） | 上述合成标记内容均不出现在 shell/probe/zenity/test/service 日志；`auto_paste` 行只含 `write_id`/`ok`/`reason` |
| E15 | 面板快选修饰键（组件） | `Alt+1..9` 在修饰键未释放时暂存，释放后才写回；其它写回/搜索/过滤/多选 Esc 路径会取消待写回项，不产生过期写回 |
| E16 | 配置 D-Bus 接口（隔离） | 隔离临时 XDG 下 `GetAutoPasteConfig` 返回默认三键；`SetAutoPasteConfig` 合法值落 schema 并可回读；非法默认快捷键/非法绑定返回 `invalid_shortcut`/`invalid_bindings` 且 schema 不变；GJS 纯函数测试覆盖绑定校验/规范化 |
| E17 | 面板配置浮层（组件） | 头部 `[配置]` 加载/展示/开关/保存/取消；离线禁用且不查询扩展；加载失败可重试；保存校验失败保留草稿并显示固定错误；快捷键录制（组合键映射/裸键提示/Esc 取消）、按应用新增/重录/删除；浮层打开时列表 Enter/Delete 不触发写回/删除，Esc 先关浮层再关面板 |

真实物理 `Super+V` 和真实 fcitx5 物理输入无法在 headless 覆盖，列入 §5 真机清单。

## 5. GPUI UI 测试与真机演示（cua-kit / shot_portal）

- UI 状态与动作可用 GPUI `TestApp`/`TestAppContext`（feature `test-support`，dev-dependency）覆盖关键视图交互
  （如输入、过滤、选中、打开/关闭）；不可用部分抽出纯状态机单测（§2）。
- 使用 `cua-kit` 进行真实会话 Demo：
  - `cua-kit app launch` 隔离启动（临时 `XDG_*`、seed 合成数据目录）→ 截图目检 → `key`/`click`/`type` 驱动；
  - 验证窗口透明圆角、中文渲染、搜索/过滤/导航/置顶/删除/清空、图片缩略图/预览；
  - IME：`fcitx5-remote -o` 后输入拼音、空格提交（测试后恢复原 fcitx5 状态）验证 preedit/commit；
  - 测试结束 `stop`/`cleanup`，不留下测试进程。
- 真机手工验收（由用户操作，见 `docs/delivery/modules/MOD-004-*.md`）：
  1. 运行 `scripts/install-gnome.sh`，按提示注销重登；
  2. 物理按 `Super+V` 打开/关闭；焦点屏居中；输入中文搜索；复制文本/截图自动入库；
  3. 选中写回后在其它应用 `Ctrl+V` 粘贴；历史不新增不重排；
  4. 自动粘贴（见 31 §9.1，需用户配合真实会话，先备份/恢复配置并遵守隔离红线）：文本输入框点击/Enter/Alt+数字直接
     粘贴且剪贴板仍为该项、历史不变；终端按 `WM_CLASS` 配置 `Shift+Ctrl+V`；`auto-paste=false` 恢复手动 `Ctrl+V`；
     目标关闭/焦点被抢走时不注入；待粘贴期间外部复制不注入；写回失败面板不关且无注入；图片粘贴；日志无内容/标题；
     扩展 disable 后无延迟注入；
  5. 面板「配置」浮层（MOD-006）：开关/默认快捷键/按应用规则编辑保存后 `gsettings` 值与写回行为一致；非法快捷键或绑定保存报错且不写 schema；扩展离线时不可保存；Esc 只关闭浮层；
  6. 失焦自动关闭；多显示器（如有）；扩展禁用时界面提示；
  7. 旧 `clip-board` 冲突检测只告警不改配置。

## 6. 质量门禁与 CI

- 本地/CI 统一命令：`make verify`（`check` + `fmt-check` + `lint`（`-D warnings`）+ `test` + `build`）；
  依赖/许可证变化时运行 `make security`（`cargo audit` + `cargo deny check`）。
- GitHub `ubuntu-latest` 的 GPUI 构建需要安装系统开发包；CI 已配置 apt 依赖并在真实 GitHub Actions 实测通过
  （2026-12-20，run `50611552979`；包括 Wayland/X11/xkbcommon/fontconfig/EGL/freetype 等 GPUI 构建所需包，以实际构建错误为准）。
- 依赖使用 `cargo add` 写入最新兼容版本并提交 `Cargo.lock`；禁止 `unwrap`/`expect` 处理可恢复错误的 lint 审查在
  clippy 与独立评审中检查。
- 隐私门禁：单测/集成测试用标记文本扫描所有捕获输出；`rg` 检查生产代码无 `wl-copy`/`wl-paste` 调用。

## 7. 跨引用

- 安全要求：[70-security.md](70-security.md)
- 协议/存储：[10-data-model.md](10-data-model.md)、[11-runtime-core.md](11-runtime-core.md)、[12-gnome-integration.md](12-gnome-integration.md)
- UI 行为：[30-ui.md](30-ui.md)；交付验收：[docs/delivery/README.md](../delivery/README.md)