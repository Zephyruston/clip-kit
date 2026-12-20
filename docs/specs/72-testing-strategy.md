# 72-testing-strategy: 测试金字塔、隔离夹具与真机清单

Status: stable v1 · Owner: clip-kit · Depends on: [00-prd.md](00-prd.md)、[10-data-model.md](10-data-model.md)、[12-gnome-integration.md](12-gnome-integration.md)、[30-ui.md](30-ui.md)、[70-security.md](70-security.md)

## 1. 原则

- 测试只用合成数据（`hello 中文 123`、`SECRET_MARKER_...`、生成的小 PNG），绝不读取或断言真实用户剪贴板内容。
- 生产路径绝不调用 `wl-copy`/`wl-paste`；测试可在隔离环境用 Xwayland `xsel` 作为外部剪贴板夹具，但 PATH 中放置
  失败 stub 的 `wl-copy`/`wl-paste` 断言生产二进制未调用它们。
- 任何涉及 GNOME Shell/dconf 的测试必须完全隔离：临时 `XDG_RUNTIME_DIR`/`XDG_CONFIG_HOME`/`XDG_DATA_HOME`/`XDG_CACHE_HOME`
  在启动 `dbus-run-session` **外层**导出，测试前后比较真实 `~/.config/dconf/user` 哈希与真实 `org.gnome.shell enabled-extensions`。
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

## 3. 集成测试（进程内 / 临时目录）

- worker + store + channel：命令顺序、错误事件、Shutdown 退出、无 UI 线程阻塞（测试使用独立线程调用）。
- D-Bus 桥：zbus 服务在临时/隔离 session bus（`dbus-run-session`）上导出方法，验证 `GetProtocolVersion`、
  `Capture` 正常/非法参数、`Toggle` 唤醒、扩展 bus name 出现/消失状态。
- 写回链路（mock 扩展 D-Bus 服务）：app 写 spool → 调用 `SetClipboard` → 返回 true/false/超时 → UI 事件正确；
  确认失败/超时后 spool 清理、无历史变化。
- 扩展脚本语法/逻辑：在隔离 headless GNOME Shell 中加载真实 `extension/clip-kit@local/`（见 §4）。

## 4. 隔离 headless GNOME Shell 端到端（CI 可运行，参考 spike 夹具）

方法：外层临时 XDG + `dbus-run-session` → `gnome-shell --wayland --headless --virtual-monitor 1280x800`
→ 临时 `XDG_DATA_HOME` 安装真实扩展 + 编译 schema + 设置 enabled-extensions → 启动被测 `clip-kit`（测试用临时
`XDG_DATA_HOME` 数据目录、`WAYLAND_DISPLAY=wayland-0`）。

用例：

| # | 用例 | 断言 |
| - | ---- | ---- |
| E1 | 扩展加载与握手 | app 观察到扩展在线；`GetInfo.protocol == 1`；keybinding `_allowedKeybindings['toggle-panel'] == 3` |
| E2 | 捕获文本 | Xwayland `xsel`（夹具）写入中文/多行合成文本 → 扩展 spool → app 入库；日志/DB 条目正确；无内容日志 |
| E3 | 捕获图片 | 夹具写 PNG/JPEG（经扩展或 Xwayland 客户端）→ 入库、尺寸/缩略图文件存在且权限正确 |
| E4 | 去重与顺序 | 连续捕获 A、B、A → 顺序 A、B 按规则去重/移动，不重复 |
| E5 | 写回与自写回抑制 | 选中间条目写回：扩展被调用、剪贴板可读回（xsel 测试夹具）、历史条数与顺序不变、新增 0 条 |
| E6 | 唤起/激活/定位 | app 打开窗口后扩展 `ActivatePanel` 找到 `wm_class==org.clipkit.ClipKit` 并激活；`move_frame` 将窗口移到预期坐标；关闭后再次 Toggle 正常 |
| E7 | 扩展 OFF | 禁用/停止扩展（或 bus name 消失）→ app 显示离线状态、写回失败提示、无 wl-copy 回退调用 |
| E8 | spool 清理 | 成功/失败/取消后 spool 目录无残留；畸形 spool 被拒绝 |
| E9 | 启动/退出 | 单实例：第二个 `clip-kit toggle` 转发后退出；退出后无残留线程/临时文件 |
| E10 | 隔离校验 | 测试前后真实 dconf 哈希与真实 enabled-extensions 不变；真实扩展目录未被改动 |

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
  4. 失焦自动关闭；多显示器（如有）；扩展禁用时界面提示；
  5. 旧 `clip-board` 冲突检测只告警不改配置。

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