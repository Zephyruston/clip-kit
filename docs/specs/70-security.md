# 70-security: 隐私、边界校验与失败隔离

Status: stable v1 · Owner: clip-kit · Depends on: [10-data-model.md](10-data-model.md)、[11-runtime-core.md](11-runtime-core.md)、[12-gnome-integration.md](12-gnome-integration.md)、[31-auto-paste.md](31-auto-paste.md)

## 1. Threat model 与数据分级

剪贴板历史属于**高敏感本地数据**（可能含密码、令牌、私人文本、截图）。威胁模型覆盖：

| 威胁 | 缓解 |
| ---- | ---- |
| 日志/崩溃输出泄露内容 | 日志只记元数据；`Content` 的 `Debug` 脱敏；错误类型不携带原文；通知/控制台不输出内容 |
| 同机其他用户读取数据 | 数据目录 0700、文件 0600；不写 `/tmp` 固定路径；spool 位于 `$XDG_RUNTIME_DIR/clip-kit/spool`（0700/0600） |
| 恶意剪贴板内容（超大/畸形图片解压炸弹/非 UTF-8） | 边界大小限制 + MIME allowlist + 图片像素上限 + `image` 解码错误拒绝；文本 UTF-8 校验 |
| 路径穿越/symlink 攻击 spool | 只接受 spool 目录直接子文件；Rust 使用 `O_NOFOLLOW`，扩展使用 `GLib.open(O_NOFOLLOW)` + fd 元数据校验；canonicalize 后校验父目录；要求普通文件且大小精确匹配 |
| 写回回环导致重复/重排 | `write_id` + 3 s hash 窗口抑制；扩展 tag hint；不把写回当作新捕获 |
| gnome-shell 稳定性 | 扩展所有入口 try/catch、异步代际取消、大小限制、不阻塞 Shell 主线程（大文件异步 IO） |
| 同一 UID 的恶意进程调用 D-Bus | 校验所有参数与路径；不信任 payload；session bus 同用户视为边界；不接受任意路径 |
| 密码管理器内容被记录 | 检测 `x-kde-passwordManagerHint` 等提示 MIME 时跳过捕获（未知提示记 debug 元信息，不记内容） |
| 意外执行外部剪贴板工具 | 生产代码禁止调用 `wl-copy`/`wl-paste`；测试加 PATH stub 断言未调用 |
| 自动粘贴向错误窗口注入 | 仅向记录且经存活/非面板/未最小化/当前焦点严格匹配校验的先前目标窗口注入；任何不满足/外部剪贴板变化/disable/异常即取消且零按键；可 `auto-paste=false` 完全关闭 |
| 自动粘贴配置被篡改/非法输入 | 配置仍由扩展 schema 拥有；App 只能通过 `SetAutoPasteConfig` 提交，扩展按白名单语法校验 accelerator 与 `WM_CLASS|accelerator` 后才写入，失败不落 schema；日志只记 ok/错误枚举，不记录配置值/错误原文 |
| 输入注入被滥用为文本/按键合成 | 仅注入用户配置的粘贴快捷键（modifier/ASCII 字母数字/Insert allowlist），不使用剪贴板内容作为按键输入，不逐字符合成文本，不引入 root/uinput/ydotool/portal；虚拟设备惰性创建、disable 丢弃引用 |

非目标（M0）：磁盘加密、屏幕锁定时暂停捕获（GNOME 锁定会话结束/可后续加）、防同 UID 恶意软件读取本地数据文件、
远程攻击面（无网络/无监听 TCP）。

## 2. 日志与错误输出规则

- 允许记录：事件名、kind（text/image）、字符数/字节数、条目 id、耗时、结果枚举、扩展在线状态、协议版本号、
  spool basename（不含原文）、错误类别。
- 禁止记录：文本原文、文本片段、查询字符串、图片字节/哈希以外的内容派生信息（hash 可记录为短前缀用于去重调试？M0 不记录）、
  spool 文件内容、系统剪贴板内容、窗口标题（可能含用户内容）、原始异常消息；自动粘贴只记录事件名、
  `write_id`、`ok` 与枚举 `reason`。
- `Content`、`Item` 不派生默认 `Debug`；手写 `Debug` 脱敏实现并加单测（断言输出不含原文标记）。
- `tracing` 过滤：默认 `info`；`zbus`/`trace` 内部模块 `warn`；不得因 debug 日志开启而输出内容（代码中根本没有内容格式化点）。

## 3. 输入校验矩阵

| 边界 | 校验 |
| ---- | ---- |
| 扩展捕获 MIME | 扩展优先请求 text/plain;charset=utf-8 > UTF8_STRING > text/plain（不请求旧式 `TEXT`）并归一化为 text/plain;charset=utf-8；D-Bus `Capture` 边界 allowlist 为 text/plain;charset=utf-8、text/plain、UTF8_STRING、TEXT（均按 UTF-8 校验）；image/png、image/jpeg；其他忽略 |
| 文本 | UTF-8 有效、trim 后非空、≤ 1 MB |
| 图片 | ≤ 30 MB、decodable、宽高 >0、`w*h ≤ 100_000_000`、MIME 仅 png/jpeg |
| D-Bus `Capture`/`SetClipboard` | mime allowlist、size ≤ 上限、size > 0、spool 路径校验（§1 表）、实际文件大小 == size |
| 历史操作 id | 不存在返回操作失败（UI toast），不 panic |
| CLI 参数 | 仅已知子命令；未知参数打印用法并退出 2 |
| SQLite schema | 未知 `user_version` 拒绝启动（不降级/覆盖数据） |
| 扩展 schema/设置 | 仅使用预期 key（`toggle-panel`、`auto-paste`、`default-paste-keybinding`、`paste-keybindings`）；accelerator 按允许的 modifier/ASCII 字母数字/Insert 解析，非法/空值拒绝注入；不执行外部命令 |

## 4. 文件与资源权限

- `$XDG_DATA_HOME/clip-kit`：0700；DB 与图片文件 0600；临时文件 0600 + 原子 rename。
- `$XDG_RUNTIME_DIR/clip-kit` 与 `spool`：0700；spool 文件 `O_CREAT|O_EXCL|O_WRONLY|O_NOFOLLOW`，0600；
  读取使用 `O_NOFOLLOW`（Rust）/ `GLib.open(O_NOFOLLOW)` + fd 元数据（扩展）+ 属主/大小校验；处理完立即 unlink；启动/启用时清理 > 1 小时残留（含 Gio `.goutputstream-*`
  临时文件）；拒绝缺失/非目录/symlink/属主不符的 runtime 目录。
- 自启动文件位于用户配置目录（`~/.config/autostart/clip-kit.desktop`）；M0 不安装 D-Bus activation service（见 `12-gnome-integration.md §6` 与 `93-improvements-review.md` IMP-009）；安装脚本不写系统目录、不需要 root。
- 写回/捕获请求失败时确保临时文件删除（RAII guard / 显式清理路径，含错误分支）。

## 5. 自启动/安装脚本安全

- 不使用 `eval`；外部命令参数以数组传递；对路径做 shell 引号或 `.desktop` 转义。
- 只读检测旧 `clip-board` 扩展/自定义快捷键冲突并告警；不修改旧配置、不删除旧文件、不自动停用旧服务。
- `--dry-run` 不写任何文件/gsettings。

## 6. 测试要求（摘要，详见 72）

- 标记文本 `SECRET_MARKER_...` 经捕获/过滤/写回/自动粘贴取消路径后，断言 stdout/stderr/日志/错误消息不含标记。
- 自动粘贴日志断言仅含 `auto_paste`/`write_id`/`ok`/`reason`，不含剪贴板内容或窗口标题；`auto-paste=false` 不创建虚拟设备/不恢复焦点/不注入。
- `Content` `Debug` 脱敏单测；超限/畸形/解压炸弹图片拒绝单测；spool 路径穿越/symlink 拒绝单测。
- PATH 中放置 fail 的 `wl-copy`/`wl-paste` stub，运行核心/集成测试确认生产路径不调用。
- 隔离 headless GNOME 测试必须在 `dbus-run-session` 外层导出临时 XDG 变量，`gsettings`/`dconf` 操作只能在隔离 session
  内执行并在测试前后断言真实 dconf 哈希与 `enabled-extensions` 不变（spike 与 2026-12-30 事故教训）。
- **任何测试、spike 或临时脚本不得修改真实用户会话的 GNOME 配置**（尤其 `org.gnome.shell enabled-extensions`/`disabled-extensions`）。
  在 `dbus-run-session` 外运行 `gsettings set` 仍会命中真实 dconf-service；误改属于严重事故，必须立即恢复并向用户报告。

## 7. 跨引用

- 数据/协议：[10-data-model.md](10-data-model.md)、[12-gnome-integration.md](12-gnome-integration.md)
- 运行时资源：[11-runtime-core.md](11-runtime-core.md)
- 测试策略：[72-testing-strategy.md](72-testing-strategy.md)