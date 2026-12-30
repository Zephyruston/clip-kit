# clip-kit

基于 Rust 与 GPUI 的 GNOME Wayland 剪贴板历史面板。轻量 GNOME Shell 扩展（`clip-kit@local`）负责系统集成，GPUI 桌面应用负责历史存储、搜索过滤与面板 UI。

历史捕获、系统剪贴板写回与自回环抑制只通过 GNOME 扩展（`St.Clipboard` / `Meta.Selection`）完成，不调用 `wl-copy` / `wl-paste`，也不保留回退（面板搜索框内的文本编辑快捷键口径见 [99-key-decisions.md](docs/specs/99-key-decisions.md) D15）。

```text
复制文本/图片 ─▶ 扩展捕获 ─▶ 入库（去重 / 限额 / 缩略图）
Super+V ─▶ GPUI 面板（搜索 / 过滤 / 选择） ─▶ 扩展写回剪贴板 ─▶ 自动粘贴（可关闭/取消回退手动 Ctrl+V）
```

## 功能

- 自动捕获文本与 PNG/JPEG 图片：SHA-256 去重、最多保留 500 条、最长边超过 320 px 的图片生成缩略图
- `Super+V` 唤起/关闭 480×620 无边框面板，居中到当前焦点显示器，失焦自动关闭；顶栏托盘图标左键同样切换面板
- 中文搜索（支持 fcitx5 IME）、全部/文本/图片过滤及计数、类型标签（`TXT`/`IMG`/`URL`/`MAIL`/`CMD`/`CODE`）、搜索匹配高亮
- 键盘与鼠标导航、置顶、删除、按当前过滤区清空（全部/文本/图片）、两步清空确认、`Ctrl`/`Shift` 多选批量删除、缩略图与悬停大图自适应预览、长文本悬停展开预览
- `Enter` / 点击行 / `Alt+1..9` 写回选中条目，写回不新增、不重排历史；`auto-paste` 默认开启时扩展恢复先前焦点窗口、严格校验焦点后通过 Clutter 虚拟键盘注入粘贴快捷键直接粘贴，取消时回退手动 `Ctrl+V`
- 扩展离线横幅与写回失败提示；单实例常驻；XDG autostart

## 环境要求

- **运行**：GNOME Shell 51 + Wayland 会话（当前仅支持 GNOME Wayland）
- **构建**：Rust stable（edition 2024）、Make，以及 Linux GUI 构建依赖（Wayland/X11、fontconfig/freetype、EGL、xkbcommon 开发库；CI 使用的 Ubuntu 包列表见 [.github/workflows/ci.yml](.github/workflows/ci.yml)，发布构建见 [.github/build-setup.yml](.github/build-setup.yml)）
- **安装脚本**：`glib-compile-schemas`、`gsettings`、`python3`
- **可选**：`gtk-update-icon-cache`（安装脚本刷新用户图标缓存，缺失时告警）；`uv`（`make setup` 通过 `uvx pre-commit` 安装 Git hooks）；`cargo-audit` 与 `cargo-deny`（`make tools` 安装，供 `make audit` 使用）

## 发布与分发

分发策略：**以 tar.xz 归档 + 用户态安装脚本为主**；后续如 Fedora 侧有明确需求，再评估 RPM（见 `docs/specs/99-key-decisions.md` D19）。

发布由 [cargo-dist](https://axodotdev.github.io/cargo-dist/) 生成 `.github/workflows/release.yml`，目标平台为 `x86_64-unknown-linux-gnu`（GNOME Wayland 桌面应用，仅构建 Linux）；推送 `vX.Y.Z` tag 后自动构建归档、校验和与安装脚本并创建 [GitHub Release](https://github.com/Zephyruston/clip-kit/releases)。配置位于 `dist-workspace.toml`，构建依赖由 `.github/build-setup.yml` 注入；修改配置后运行 `dist generate` 并提交生成物。

发布步骤：

1. 更新 `Cargo.toml` 的 `version`，运行 `cargo check` 同步 `Cargo.lock`，本地 `make verify` 通过并提交推送 `main`。
2. 如修改了 `dist-workspace.toml` 或 `Cargo.toml` 的 dist 配置，运行 `dist generate` 并提交生成的 `.github/workflows/release.yml`；发布前运行 `dist generate --mode ci --check` 与 `dist_preflight.py` 预检。
3. 确认 `main` CI 通过后，打与版本一致的 tag 并推送：`git tag vX.Y.Z && git push origin vX.Y.Z`。
4. 用 `gh run watch <run-id>` 确认 `Release` workflow 成功，并核对 GitHub Release 附件（`.tar.xz`、`.sha256`、`sha256.sum`、`clip-kit-installer.sh`、`source.tar.gz`）。

发布注意事项：

- tag 已推送后不复用、不移动、不 force-push；发布失败修复后升 patch 版本并推送新 tag。
- 扩展 `metadata.json` 的 `shell-version` 当前为 `["51"]`；GNOME 升级到新版本（如 52）后需适配扩展并更新该字段再发版。
- 仅构建 `x86_64-unknown-linux-gnu`（Ubuntu 22.04 runner，glibc 2.35），不支持 aarch64、macOS、Windows；运行机器需有 Wayland/fontconfig/freetype/EGL/xkbcommon/X11 等常见 Linux GUI 运行库。
- `ubuntu-22.04` runner 或 apt 依赖变化导致构建失败时，更新 `.github/build-setup.yml`（不要放进 `.github/workflows/`，否则 GitHub 会把它当成无效 workflow）。
- Release workflow 生成物不要手改，改配置后一律重新 `dist generate`。

Release 附件包含：

- `clip-kit-x86_64-unknown-linux-gnu.tar.xz` 与 `.sha256`（完整用户态安装包：`clip-kit` 二进制、`extension/clip-kit@local/`、`assets/`、`install-gnome.sh`、`LICENSE`、`README.md`）
- `clip-kit-installer.sh`（只安装二进制到 `~/.local/bin/clip-kit`，不安装扩展）
- `sha256.sum` 与源码包

```bash
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/Zephyruston/clip-kit/releases/latest/download/clip-kit-x86_64-unknown-linux-gnu.tar.xz \
  -o clip-kit.tar.xz
tar -xf clip-kit.tar.xz
cd clip-kit-x86_64-unknown-linux-gnu
./install-gnome.sh --dry-run   # 只读检查
./install-gnome.sh             # 安装二进制、扩展、schema、desktop entry、图标与 autostart
```

归档内的 `install-gnome.sh` 会自动识别归档根目录和同目录的 `clip-kit` 二进制；在仓库工作区中仍可执行 `scripts/install-gnome.sh`，并可用 `--binary <PATH>` 指定任意二进制。

后续如 Fedora 侧出现明确需求，再评估增加 RPM（可打包扩展文件，但启用扩展仍需用户侧执行 `gnome-extensions enable clip-kit@local`，且与 GNOME Shell 51 版本耦合；可优先考虑 COPR 分发）。

## 安装（GNOME Wayland）

```bash
make setup                          # 安装 rustfmt/Clippy、拉取锁定依赖、安装 Git hooks（需要 uv）
make build                          # 构建 release 二进制
scripts/install-gnome.sh --dry-run  # 只读检查安装动作与旧 clip-board 冲突告警
scripts/install-gnome.sh            # 安装二进制、扩展与 XDG autostart
scripts/update-local.sh             # 开发迭代：构建 release、更新本地安装并重启常驻服务
```

`scripts/update-local.sh` 适合已安装后的日常更新：默认执行 `cargo build --release --locked`、调用 `install-gnome.sh` 刷新二进制/扩展/desktop entry/图标/autostart，再发送 `SIGTERM` 优雅停止旧进程并通过 systemd 用户瞬态单元 `clip-kit-local.service` 启动新二进制（无 systemd 时回退 `gtk-launch`）；支持 `--no-build` 复用现有 release 二进制，`--dry-run` 只读预览。等价的 `make update-local` 会调用该脚本。

安装脚本以当前用户身份运行，无需 root：

- 二进制安装到 `~/.local/bin/clip-kit`
- 扩展安装到 `~/.local/share/gnome-shell/extensions/clip-kit@local/` 并编译 schema
- 桌面入口写入 `~/.local/share/applications/org.clipkit.ClipKit.desktop`，应用图标安装到 `~/.local/share/icons/hicolor/scalable/apps/org.clipkit.ClipKit.svg`（供 GNOME Shell 显示应用名与图标）
- 自启动文件写入 `~/.config/autostart/clip-kit.desktop`
- 只读检测旧 `clip-board` 扩展、autostart、进程与快捷键冲突并告警，不修改旧配置或数据
- 可通过 `--binary <PATH>` 指定源二进制

> [!IMPORTANT]
> 安装或更新扩展后需注销并重新登录一次 GNOME 会话，让 GNOME Shell 加载 `clip-kit@local`。

登录后 `clip-kit` 由 autostart 常驻，按 `Super+V` 或点击顶栏剪贴板托盘图标打开/关闭面板。M0 不安装 D-Bus activation service：扩展热键不会自动拉起 app，app 未运行时只提示“剪贴板服务未运行”。

卸载（移除扩展、desktop entry、图标与 autostart，保留 `~/.local/bin/clip-kit` 与用户数据）：

```bash
scripts/install-gnome.sh --uninstall
```

## 使用

面板打开后直接输入关键字搜索，用 `全部` / `文本` / `图片` 过滤。选中条目会经扩展写回系统剪贴板并关闭面板；
默认（`auto-paste=true`）扩展随后恢复先前焦点窗口并在焦点严格匹配目标时自动粘贴到该应用光标/选区位置，
历史不新增、不重排，剪贴板仍保留所选条目。若目标缺失/关闭/最小化、焦点不匹配、快捷键无法解析、待粘贴期间
剪贴板被外部改写、扩展被禁用或虚拟键盘不可用，则不注入按键，剪贴板保持已写回内容，可手动按 `Ctrl+V` 粘贴；
将 `auto-paste` 设为 `false` 可完全恢复 M0 手动粘贴行为。

| 操作 | 按键 / 鼠标 |
| --- | --- |
| 打开 / 关闭面板 | `Super+V` 或顶栏托盘图标左键；`Esc`、关闭按钮或失焦自动关闭 |
| 移动选中 | `↑` / `↓`、`Home` / `End`、`PageUp` / `PageDown`（每次 8 项） |
| 写回并关闭 | `Enter`、点击行、`Alt+1`…`Alt+9`（前 9 条可见结果；`Alt` 松开后发起写回，避免自动粘贴叠加 Alt） |
| 置顶 / 取消置顶 | `Ctrl+P` 或行内星标按钮 |
| 删除选中条目 | `Del` 或行内 × 按钮 |
| 多选条目 | `Ctrl+点击` 切换单条，`Shift+点击` 选择范围；`Del` 批量删除，`Esc` 先取消多选 |
| 清空当前过滤区未置顶条目 | `[清空全部]` / `[清空文本]` / `[清空图片]` 连续点击两次（3 秒内确认，置顶项保留） |
| 图片大图预览 | 悬停图片行 |
| 长文本预览 | 悬停多行或被截断的文本行 |
| 自动粘贴配置 | 面板头部 `[配置]`：点击切换开关；点击快捷键录制框后直接按组合键（如 `Ctrl+V`、`Shift+Insert`），按应用规则可逐行添加/重录/删除；保存由扩展校验；Esc 取消录制或关闭配置浮层 |

`Esc` 在多选状态下先清空多选并保持面板打开，再次按下才关闭面板。清空范围只由当前过滤区（全部/文本/图片）决定，搜索关键词不影响；切换过滤区或修改搜索词会取消已武装的清空确认。

搜索框支持 `Ctrl+A/C/X/V`、`Home`/`End` 与 fcitx5 IME；其中 `Ctrl+C/X/V` 是本地文本编辑快捷键，通过 GPUI/合成器剪贴板协议读写文本，不经过 GNOME 扩展。搜索框中复制出的文本可能被扩展按普通外部复制捕获为历史条目。

### 命令行

```bash
clip-kit              # 启动常驻服务（无窗口）；已有实例时直接退出
clip-kit --daemon     # 同上
clip-kit toggle       # 切换运行中实例的面板
clip-kit --version
clip-kit --help
```

## 配置

| 项 | 说明 |
| --- | --- |
| 全局快捷键 | 扩展 schema `org.gnome.shell.extensions.clip-kit` 的 `toggle-panel` 键（类型 `as`），默认 `['<Super>v']` |
| 自动粘贴开关 | 同 schema `auto-paste` 键（类型 `b`），默认 `true`；设为 `false` 恢复手动 `Ctrl+V` |
| 默认粘贴快捷键 | 同 schema `default-paste-keybinding` 键（类型 `s`），默认 `'<Control>v'`；用于未匹配 `WM_CLASS` 的窗口 |
| 按应用粘贴快捷键 | 同 schema `paste-keybindings` 键（类型 `as`），每行 `WM_CLASS|accelerator`（class 或 instance 大小写不敏感）；默认含 `kitty`/`Alacritty`/`org.gnome.Terminal`/`org.gnome.Ptyxis` 的 `<Shift><Control>v` 与 `xterm` 的 `<Shift><Insert>` |
| `RUST_LOG` | 覆盖 tracing 日志过滤器；默认 `info,zbus=warn,tracing=warn` |
| `XDG_DATA_HOME` | 数据目录基准（默认 `~/.local/share`），历史数据位于 `$XDG_DATA_HOME/clip-kit/` |
| `XDG_RUNTIME_DIR` | 运行时目录基准，spool 位于 `$XDG_RUNTIME_DIR/clip-kit/spool/`（必需） |
| `XDG_CONFIG_HOME` | 配置目录基准（默认 `~/.config`），安装脚本在其中写入 autostart |

自动粘贴开关与快捷键可在面板头部点击 `[配置]` 直接修改并保存（扩展通过 D-Bus 配置接口校验后写入 schema，非法输入会提示且不落盘）；也可继续用下面的 `gsettings` 示例（修改后立即生效，无需重新登录；更新扩展代码后仍需注销重登）：

```bash
SCHEMA=org.gnome.shell.extensions.clip-kit
SCHEMADIR=~/.local/share/gnome-shell/extensions/clip-kit@local/schemas
gsettings --schemadir "$SCHEMADIR" set "$SCHEMA" auto-paste false
gsettings --schemadir "$SCHEMADIR" set "$SCHEMA" default-paste-keybinding '<Control>v'
gsettings --schemadir "$SCHEMADIR" set "$SCHEMA" paste-keybindings "['kitty|<Shift><Control>v', 'Alacritty|<Shift><Control>v', 'org.gnome.Terminal|<Shift><Control>v', 'org.gnome.Ptyxis|<Shift><Control>v', 'xterm|<Shift><Insert>', 'myterm|<Shift><Control>v']"
gsettings --schemadir "$SCHEMADIR" reset "$SCHEMA" paste-keybindings
```

快捷键格式支持 `<Control>`/`<Ctrl>`/`<Primary>`、`<Shift>`、`<Alt>`/`<Mod1>`、`<Super>`/`<Meta>` 加单个 ASCII
字母/数字或 `Insert`；其他键名/格式会被视为无效并跳过自动粘贴（回退手动粘贴）。自动粘贴只注入固定快捷键，
不逐字符合成文本、不读取或记录剪贴板内容，也不依赖 `ydotool`/`uinput`/portal。

## 数据与隐私

- 历史数据位于 `$XDG_DATA_HOME/clip-kit/`（默认 `~/.local/share/clip-kit/`），包含 `history.db` 与 `images/`；目录权限 0700、文件权限 0600
- 捕获与写回通过一次性 spool 文件交接：`$XDG_RUNTIME_DIR/clip-kit/spool/`（0700/0600），使用后即删；启动/启用时清理超过 1 小时的残留
- 日志只记录元信息，不包含剪贴板文本、搜索词、窗口标题或图片字节；`Content` 的 `Debug` 输出已脱敏；自动粘贴仅记录
  `auto_paste`/`write_id`/`ok`/`reason` 枚举
- 内容限制：文本 ≤ 1 MB；图片 ≤ 30 MB 且不超过 1 亿像素；带 `x-kde-passwordManagerHint` 的剪贴板内容跳过捕获
- 数据仅保存在本机，不提供网络同步或遥测

## 开发

```bash
make setup   # rustfmt/Clippy + cargo fetch --locked + Git hooks
make dev     # cargo run --locked
make verify  # check + fmt-check + lint + test + build
```

`Cargo.lock` 需提交，所有构建与检查命令均使用 `--locked`。

| 命令 | 用途 |
| --- | --- |
| `make fmt` / `make fmt-check` | 格式化 / 检查 rustfmt |
| `make check` | 检查全部 target 和 feature |
| `make lint` | 在全部 target 和 feature 上运行 Clippy（警告视为错误） |
| `make test` | 运行全部测试 |
| `make build` | 构建 release 二进制 |
| `make update-local` | 构建 release、更新本地安装并重启常驻服务（`scripts/update-local.sh`） |
| `make verify` | `check` + `fmt-check` + `lint` + `test` + `build` |
| `make tools` | 安装 `cargo-audit` 与 `cargo-deny` |
| `make audit` / `make security` | 审计依赖漏洞、许可证与来源 |
| `make test-gnome-isolated` | 隔离 headless GNOME Shell 桥接/CLI 测试（含自动粘贴纯函数单测、真实扩展、私有 session bus 与临时 XDG，不触碰真实会话） |
| `make test-install-gnome` | 安装脚本隔离检查（dry-run、冲突告警、幂等、卸载、真实配置零改动） |
| `bash scripts/demo-ui-cua-kit.sh` | 用 cua-kit 驱动 GPUI 面板 Demo（隔离 XDG 数据） |

隔离测试与 UI Demo 依赖宿主 GNOME/桌面工具，所需命令见 [scripts/test-gnome-isolated.sh](scripts/test-gnome-isolated.sh)、[scripts/test-install-gnome.sh](scripts/test-install-gnome.sh) 与 [scripts/demo-ui-cua-kit.sh](scripts/demo-ui-cua-kit.sh) 头部。

`make setup` / `make hooks` 通过 `uvx pre-commit` 安装 Git hooks：pre-commit 运行 rustfmt 与 Clippy，commit-msg 检查 Conventional Commits 和全英文提交信息，pre-push 运行测试。提交规范与提交前隐私检查见 [AGENTS.md](AGENTS.md)。

## 目录

```text
src/                       核心库与进程入口（存储、worker、D-Bus bridge、spool、内容校验、UI 状态）
src/ui/                    GPUI 面板（状态机、输入/IME、图片缓存、渲染与窗口运行时）
extension/clip-kit@local/  GNOME Shell 51 扩展（捕获/写回、自动粘贴与焦点校验、热键、顶栏托盘图标、面板激活与居中）
scripts/                   安装脚本、隔离测试脚本与 cua-kit UI Demo
examples/                  GPUI probe 窗口夹具
tests/                     集成测试
docs/                      规格、ADR、研究备忘、交付跟踪与 AI 上下文
```

## 相关文档

- 规格索引与阅读顺序：[docs/specs/index.md](docs/specs/index.md)
- 架构决策：[docs/adr/0002-gpui-gnome-extension-architecture.md](docs/adr/0002-gpui-gnome-extension-architecture.md)
- 研究备忘：[docs/research/README.md](docs/research/README.md)
- 交付状态与验收证据：[docs/delivery/README.md](docs/delivery/README.md)
- 贡献指南：[CONTRIBUTING.md](CONTRIBUTING.md)
- 安全政策：[SECURITY.md](SECURITY.md)
- AI 协作入口：[AGENTS.md](AGENTS.md)、[docs/ai/context.md](docs/ai/context.md)、[docs/ai/workflow.md](docs/ai/workflow.md)

## 许可证

本项目基于 [MIT License](LICENSE) 授权。