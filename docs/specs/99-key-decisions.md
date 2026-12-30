# 99-key-decisions: 关键决策与理由

Status: stable v1 · Owner: clip-kit · Last updated: 2026-12-30

| ID | 决策 | 备选方案 | 理由 | 生效规格 |
| -- | ---- | -------- | ---- | -------- |
| D1 | GNOME 优先的“GPUI 主 UI + 轻量 GNOME Shell 扩展”架构 | 纯 GPUI+XFixes；Shell 扩展内嵌全部 UI；强制 X11/Xwayland | GNOME 是最大 Linux 桌面份额；GNOME Wayland 只有 Shell 内扩展能稳定做后台剪贴板监听/全局热键/窗口激活定位；UI 放在 GPUI 避免 gnome-shell 进程承载大 UI；保留跨桌面扩展点 | 00、12、ADR-0002 |
| D2 | 完全脱离 `wl-copy`/`wl-paste`：所有剪贴板读写只走 GNOME 扩展；无回退 | 扩展优先 + `wl-copy` 回退；复用旧项目 restore.rs | 用户明确要求全走扩展；扩展是 GNOME Wayland 官方路径，不需要子进程与 Xwayland 依赖；扩展不可用时暂停捕获/写回报错比静默回退更可预期 | 00、12、70 |
| D3 | 控制面用 session D-Bus；大负载用 `$XDG_RUNTIME_DIR/clip-kit/spool` 临时文件交接 | D-Bus 大 `ay` 消息；D-Bus GUnixFDList/memfd；Unix socket 自定义帧 | D-Bus 标准、GJS/PyGObject 可调试、便于 Flatpak 演进；spool 避免在 gnome-shell 主线程序列化 30 MB GVariant，且比 GJS FD passing 实现简单；目录 0700/文件 0600、单次使用、边界校验；Flatpak 需适配 transport 时再替换 | 10、12、70 |
| D4 | 存储 `$XDG_DATA_HOME/clip-kit/`（SQLite WAL + 图片/缩略图文件），不迁移旧 `clip-board` 数据 | 复用旧 `~/.local/share/clip-board`；纯 SQLite 存 blob | 隔离新旧应用互不影响；图片文件便于 GPUI/缩略图加载与清理；旧数据无用户要求迁移 | 11 |
| D5 | 原生 Wayland GPUI 面板，`QuitMode::Explicit` 常驻 + 按需开/关窗口；失焦 debounce 200ms；关闭时清理 handle | 常驻隐藏窗口 + minimize/activate；强制 X11 | spike 证明原生 Wayland 可透明无边框/CJK/IME；GPUI 无公开 `set_visible`；按需开窗 160–330ms 可接受；debounce 防止瞬态 inactive 误关 | 30、research spike-gpui |
| D6 | 面板位置：扩展 `move_frame` 居中到焦点显示器，失败由 GNOME 默认居中 | 鼠标附近；主屏固定；不定位 | 焦点屏居中稳定、多屏友好；spike 证明 `move_frame` 对 Wayland 窗口生效；鼠标附近在 GNOME 缺失 layer-shell 下无必要 | 12、30 |
| D7 | 选中条目 = 写回剪贴板 + 关闭面板；M0 为手动 `Ctrl+V`，D20 起默认尝试自动粘贴（可关闭/取消回退手动） | ydotool/uinput 自动粘贴 | M0 阶段 Wayland 输入注入需要额外权限与 root 配置，旧版已验证手动粘贴语义；D20 改用扩展内 Clutter 虚拟键盘后修订本决策中“不做自动粘贴”的部分 | 00、30 |
| D8 | 自写回抑制：app `WriteGuard(write_id, hash, 3s)` + 扩展 `pending_write` hint（mime/size/3s） | 只靠 3s hash；扩展直接丢弃下一个 owner-changed | 精确匹配 write_id+hint 减少误抑制外部复制，同时保留 hash 兜底；避免写回产生重复/重排 | 10、12、30 |
| D9 | 单实例用 session D-Bus bus name `org.clipkit.ClipKit`；CLI `clip-kit toggle` 走 D-Bus | Unix socket 文件锁 | D-Bus 自带 owner 机制、无残留 socket；扩展热键可直接调 D-Bus；测试易用 | 11、12 |
| D10 | 本地安装脚本 + `~/.local/share/gnome-shell/extensions/clip-kit@local`；首次需注销重登；不处理 extensions.gnome.org | 应用内自动安装；上架市场 | 用户选择本地脚本；GNOME 45+ 本地扩展首次加载必须重登；保持范围可控 | 12 |
| D11 | 扩展 schema 位于 `schemas/`；窗口枚举用 `global.get_window_actors()`；匹配 `wm_class == org.clipkit.ClipKit` | 根目录 schema；`global.display.get_window_actors`；按标题匹配 | spike 实测前两者在 GNOME 51.2 的必需修正；GPUI 无标题，wm_class 即 app_id 更稳定 | 12、research spike-gnome |
| D12 | 日志/错误/Debug 全面脱敏，数据目录 0700/0600，外部输入边界校验 | 默认 Debug；宽松权限 | 剪贴板历史高敏感；满足 AGENTS 隐私约束与安全规格 | 11、70 |
| D13 | UI 组件只用 `gpui` + `gpui_platform`，搜索框自建 `EntityInputHandler` 控件；不引入 `gpui-component` | 使用 gpui-component 1.0.0 | 依赖最少、不依赖本地未缓存的 gpui-kit 生态；spike 已验证自建输入框 IME 可用 | 30、research spike-gpui |
| D14 | M0 功能一次对齐旧版（文本+图片/搜索/过滤/置顶/删除/清空/键盘/缩略图/预览/失焦/自启动+热键） | 精简 MVP 分阶段 | 用户明确选择一次对齐旧版；减少返工与半成品状态 | 00、90 |
| D15 | 面板搜索框 Ctrl+C/X/V 属于 focused text input 的本地文本编辑快捷键，通过 GPUI/合成器剪贴板协议读写系统剪贴板；历史捕获、系统剪贴板写回与自回环抑制仍只走 GNOME 扩展，不提供 `wl-copy`/`wl-paste` 回退 | 为搜索框新增扩展辅助读取通道（协议扩展/异步 UI 复杂度）；禁用搜索框剪贴板快捷键 | 保持 `30-ui.md §4` 与 MOD-003 已验收的文本编辑体验；避免为低频文本编辑扩展协议、引入跨进程读取延迟；明确口径而非模糊豁免；M1 如需统一再评估辅助通道 | 00 G4、12 §1、30 §4、93 IMP-011 |
| D16 | 应用直接依赖升级到 zbus 6（`default-features = false`，启用 `default-rt`/`proxy`/`service`/`tracing`；当前 6.11.0，2026-12-30 为 RUSTSEC-2026-0724/0740 从 6.8.0 升级），同步桥通过专用线程中的 `zbus::block_on` 驱动 async API；与 `gpui_platform_linux 0.3.0` 传递链仍引用的 zbus 5.19（当前 5.19.2）共存 | 保持 zbus 5.19 直接依赖；用 patch/fork 把 gpui 依赖链的 `ashpd`/`accesskit_unix` 升级到 zbus 6 以消除重复版本 | 用户要求更新 zbus 到 6.8；zbus 6 移除了 blocking API，但提供 `zbus::block_on` 与 zruntime 默认运行时，可在不改变现有桥线程/channel 边界的情况下逐调用适配；`gpui_platform_linux 0.3.0` 的 `ashpd 0.13`/`accesskit_unix 0.22` 仍固定 zbus 5，应用无法仅靠自身依赖消除重复版本，`make security` 对重复版本仅 warn；待上游 gpui 依赖链统一后再收敛；2026-12-30 安全更新后 `cargo audit` 无漏洞（仅剩 unmaintained 警告） | 11 §2、93 IMP-002 |
| D17 | 清空作用域跟随当前过滤区（全部/文本/图片）且仍只清未置顶项、忽略搜索关键词；多选删除用 `Ctrl+点击`/`Shift+点击` + `Del`，`Esc` 先取消多选 | 清空全部未置顶（旧行为）；清空当前搜索结果；独立多选模式/键盘逐条勾选 | 用户明确要求按文本区/图片区/全部区分清空范围并增加多选删除；保留“置顶项不误删”的安全规则和“搜索词不改变清空范围”的可预测性；修饰键多选贴合桌面列表习惯且不引入额外模式或按钮；批量删除用单事务 `DeleteMany` 保证原子性 | 11 §5、30 §3/§5 |
| D18 | 系统托盘图标由自有 GNOME 扩展在顶栏添加原生 `PanelMenu.Button` 指示器（左键调用现有 `Toggle`） | App 侧实现 StatusNotifierItem/AppIndicator 协议供第三方托盘扩展显示；传统 legacy tray | 项目已强制安装 `clip-kit@local` 扩展，原生指示器不额外依赖托盘扩展、无需新增 D-Bus 对象；左键复用 `_callAppToggle()`，与 `Super+V` 的 `NO_AUTO_START`/失败通知语义一致 | 12 §2/§3.6、README |
| D19 | 分发以 `x86_64-unknown-linux-gnu` tar.xz 归档 + 用户态安装脚本（`scripts/install-gnome.sh`）为主；cargo-dist 负责生成 Release 归档、校验和与 `release.yml`；RPM 作为后续意见保留 | 现在提供 `.deb` / `.rpm`；RPM + COPR/官方仓库 | 应用仅支持 GNOME Wayland 且必须按用户安装 GNOME Shell 扩展；tar.xz + 脚本无需 root、无发行版仓库维护成本，脚本统一处理扩展/schema/desktop/icon/autostart；RPM 后续可评估（可安装扩展文件但启用仍需用户侧 `gnome-extensions enable clip-kit@local`，且与 GNOME Shell 51 耦合，优先 COPR） | README、`dist-workspace.toml` |
| D20 | 自动粘贴作为可配置扩展能力（`auto-paste`，默认开启、可关闭）：扩展在 `SetClipboard` 成功后记录先前非面板焦点窗口，恢复并确认焦点仍是该目标后，用 Clutter `VirtualInputDevice.notify_key` + evdev keycode 注入粘贴快捷键（按 `WM_CLASS` 配置，默认 `<Control>v`，终端可配 `<Shift><Control>v`）；焦点不匹配/目标失效/快捷键解析失败/待粘贴期间剪贴板被外部改写时取消并回退手动 `Ctrl+V`；不逐字合成文本、不引入 ydotool/uinput/portal | 逐字符虚拟键盘输入；AT-SPI `EditableText.InsertText`；RemoteDesktop portal/libei；ydotool/uinput；继续只做手动粘贴 | 真实会话探针已验证 GNOME Shell 51 扩展内虚拟键盘可向焦点输入框注入 `Ctrl+V`；macOS/Windows 主流剪贴板工具同样是“剪贴板 + 粘贴快捷键”，系统不提供跨应用直接写光标位置的通用 API；按 `WM_CLASS` 兼容终端；焦点校验与取消避免误粘贴；不新增 D-Bus 协议/App 改动 | 31-auto-paste、10、12、30、70、72；修订 D7 中“不做自动粘贴”的部分 |

| D21 | 自动粘贴配置由扩展继续拥有 GSettings，App 通过扩展 D-Bus 配置接口读写（协议升级到 v2）；面板头部「配置」打开设置浮层，可切换 `auto-paste`，快捷键通过**按键录制**录入（点击录制框直接按组合键，显示 `Ctrl+V` 等友好形式，底层存 accelerator），按应用规则以列表逐行新增/重录/删除（`WM_CLASS` 输入 + 录制框），保存由扩展校验后写入 schema | App 直接写 GSettings/dconf；只读配置 + 提示用户运行 gsettings；仅提供开关不编辑快捷键；要求用户手动输入 `<Control>v` / `;` 分隔文本 | 保持 schema 归扩展所有的边界，App 不直接触碰 dconf；扩展在 Set 时用纯函数校验并返回错误枚举，避免非法快捷键导致下次自动粘贴静默失败；手动输入 accelerator 语法体感差且易错，录制 + 友好显示降低配置门槛，底层协议与 schema 格式不变（`WM_CLASS|accelerator`）；协议 v2 明确断开旧扩展并提示重装/重登，避免半兼容 | 31 §5.1、12 §3.8、30 §3/§5、93 IMP-018 |

## 反向引用

- 架构与备选方案细节：[docs/adr/0002-gpui-gnome-extension-architecture.md](../adr/0002-gpui-gnome-extension-architecture.md)
- 研究证据：[docs/research/spike-gpui-wayland-window.md](../research/spike-gpui-wayland-window.md)、
  [docs/research/spike-gnome-extension-bridge.md](../research/spike-gnome-extension-bridge.md)
- 延期/开放项：`docs/specs/93-improvements-review.md`