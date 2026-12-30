# AGENTS.md — Rust

本文件是 Rust 项目的 AI 编码助手和人类贡献者规范。开始修改前，同时阅读 `docs/ai/context.md`。

## 项目定制区

<!-- PROJECT_CUSTOMIZATION_START -->
- 技术栈：Rust 2024 + GPUI（`gpui 0.3` / `gpui_platform 0.3`）、GNOME Shell 51 扩展（GJS）、
  SQLite（rusqlite bundled）、zbus / session D-Bus、私有 runtime spool。
-   形态：GNOME Wayland 剪贴板历史应用（GPUI 面板 + 轻量 `clip-kit@local` 扩展）；Phase 0–5 实现已完成，
  M0 全部模块（MOD-001~MOD-004）与 Post-M0 增量 MOD-005 自动粘贴（`docs/specs/31-auto-paste.md`）均已由用户验收为 verified；
  M1 保持 draft。
- 禁止事项：不得将真实剪贴板内容、凭据或本地用户数据写入仓库或日志；生产代码不得调用 `wl-copy`/`wl-paste`，
  历史捕获与系统剪贴板写回只走 GNOME 扩展（面板搜索框文本编辑快捷键口径见 `docs/specs/99-key-decisions.md` D15）；
  不修改旧 `clip-board` 扩展/配置/数据；M0 不安装 D-Bus activation service（见 `docs/specs/12-gnome-integration.md §6`）；
  **禁止在真实用户 GNOME 会话中运行会修改全局 gsettings/dconf/enabled-extensions 的测试或 spike**（见下文「GNOME 会话隔离红线」）。
<!-- PROJECT_CUSTOMIZATION_END -->

## 项目基线

- 名称：`clip-kit`
- 目标：基于 GPUI 的 GNOME Wayland 剪贴板历史桌面应用。
- 形态：本地桌面应用（GPUI 面板 + GNOME Shell 扩展）；M0 功能与 Post-M0 MOD-005 自动粘贴均已验收为 verified；M1 保持 draft。
- 默认栈：Rust 2024、GPUI（`gpui`）。
- 入口：`src/main.rs`；可测试逻辑放在 `src/lib.rs` 及其模块中，集成测试位于 `tests/`。

## 工作方式

1. 先阅读相关代码和测试，再提出最小可行修改；不要凭文件名猜测实现。
2. 跨模块改动、公共 API 变化或新增基础设施前，先依据 `docs/specs/feature-template.md` 或 `.agents/skills/spec/SKILL.md` 明确范围。
3. 新增重要 crate、替换框架或改变架构边界时，在 `docs/adr/` 添加 ADR。
4. 优先复用现有配置、错误类型、tracing 和测试模式，不平行引入第二套机制。
5. 修改后更新受影响的文档和 AI 上下文，不留下刻意失败但未说明的测试。

## GNOME 会话隔离红线（最高优先级）

- 任何涉及 GNOME Shell、扩展、`gsettings`、`dconf` 的测试、spike 或临时验证脚本，必须完全隔离真实会话：
  在启动 `dbus-run-session` **外层**导出临时 `XDG_RUNTIME_DIR`/`XDG_CONFIG_HOME`/`XDG_DATA_HOME`/`XDG_CACHE_HOME`，
  再从该 session 内启动 headless `gnome-shell` 并执行 `gsettings`/`dconf` 命令。
- **禁止在真实用户会话（包括 `dbus-run-session` 外层）执行 `gsettings set`、`dconf write` 或其他会修改全局 GNOME 配置的操作**，
  尤其是 `org.gnome.shell enabled-extensions` / `disabled-extensions`。在 `dbus-run-session` 外运行 `gsettings set`
  仍会通过真实 session bus 命中真实 `dconf-service`，即使设置了临时 `XDG_CONFIG_HOME` 也不例外；这会直接停用用户全部扩展，属于严重事故。
- 运行隔离实验前必须记录真实 `~/.config/dconf/user` 哈希与 `gsettings get org.gnome.shell enabled-extensions`，
  结束后再次校验两者未变化；无法验证隔离或无法保证不改真实配置时，不得运行实验，先修好隔离夹具。
- 若误改真实配置：立即恢复用户原有扩展/设置，向用户明确报告事故和恢复内容，停止后续实验；不得隐瞒、不得继续运行。
- 参考事故记录与正确夹具：`docs/research/study-legacy-clip-board.md §3.3`、`docs/specs/72-testing-strategy.md §1/§4`、
  `docs/specs/70-security.md §6`、`scripts/test-gnome-isolated.sh`。

## Agent Skills 与规格流程

跨模块、公共 API 变化、新基础设施或多阶段功能，先按本地 Skill 走流程，不要直接开写：

- 规格：读取 `.agents/skills/spec/SKILL.md`，在 `docs/specs/` 产出编号规格集和 `91-impl-plan.md`。
- 研究：读取 `.agents/skills/research/SKILL.md`，在 `docs/research/` 写备忘，上游代码 vendor 到 `vendors/`。
- 实现：读取 `.agents/skills/impl/SKILL.md`，一次实现一个 Phase，完成后做独立评审。
- 交付：读取 `.agents/skills/delivery/SKILL.md`，在 `docs/delivery/` 维护模块看板和证据；每个模块 Demo 后暂停，由用户验收并授权继续。

`make doc-backend` 当前输出 `local`。多模块项目用 `docs/delivery/` 追踪模块状态、Demo 和证据；没有实际证据不得声称 Demo 或 verified。小功能仍可直接使用 `docs/specs/feature-template.md`。

## Rust 工程约束

- 优先复用当前 crate；新增依赖必须有明确收益。依赖尽可能使用最新版本：添加依赖使用原生命令 `cargo add <crate>`，不在 `Cargo.toml` 手工填写版本，并提交 `Cargo.lock`。
- 业务路径和库代码不使用 `unwrap`、`expect` 或隐式 panic 处理可恢复错误；错误类型保持可匹配、可测试。
- 不在 UI 线程或异步任务中执行阻塞 IO 或长 CPU 任务；必须阻塞时使用明确的异步或后台边界并说明理由。
- 新任务、后台线程和外部资源必须有取消、超时及资源释放路径；保留优雅退出和可观测性。
- 不通过新增 `allow` 或 Clippy 豁免隐藏警告；确需豁免时限定范围并解释原因。

## 通用工程约束

- 配置只能来自本地配置文件或环境变量；`.env`、凭据和真实用户数据不得入库。
- 不在日志中记录密钥、完整认证信息或敏感剪贴板内容。
- 外部输入（剪贴板内容、文件、配置）必须在边界校验；用户可见行为或接口变化必须同步文档和测试。
- 外部存储访问、系统集成调用和后台任务在引入时必须设置超时、重试边界和可观测性。
- 避免在尚无第二个使用方时设计通用抽象层。

## 常用命令

| 命令 | 用途 |
| --- | --- |
| `make setup` | 安装 rustfmt、Clippy 并获取锁定依赖 |
| `make dev` | 使用锁文件启动应用 |
| `make fmt` / `make fmt-check` | 格式化 / 检查 rustfmt |
| `make check` | 检查全部 target 和 feature |
| `make lint` | 全部 target 和 feature 上执行 Clippy，警告视为错误 |
| `make test` | 使用锁文件运行全部测试 |
| `make build` | 构建 release 二进制 |
| `make verify` | `check` + `fmt-check` + `lint` + `test` + `build` |
| `make tools` | 安装 cargo-audit 和 cargo-deny |
| `make audit` | 审计漏洞、许可证和依赖来源 |
| `make security` | 等同 `make audit` |
| `make doc-backend` | 输出规格文档后端（本模板为 `local`） |

## 提交与隐私检查

- Use Conventional Commits for new commits.
- Commit messages must be written entirely in English, including the type, scope, subject, body, and footer.
- Run `make setup` or `make hooks` after cloning to install Git hooks. Commits must pass formatting and lint checks; pre-push runs the test suite.
- The commit-msg hook enforces Conventional Commits and rejects non-ASCII text, including Chinese characters and emoji, anywhere in the committed message.
- Commit messages must not contain `Co-Authored-By` trailers or any AI attribution; the commit-msg hook rejects these lines.
- 每次执行 `git commit` 前，必须激活并完整阅读 `.agents/skills/secret-scan/SKILL.md`，按流程检查暂存改动是否包含凭据或隐私泄露；扫描通过，或剩余项均被确认为假阳性并由用户明确接受后，才能提交。
- 若通过 `dev-template skills <agent>` 生成专用目录，则读取 `.<agent>/skills/secret-scan/SKILL.md`。不得用 `--no-verify`、降低阈值或批量忽略绕过检查；扫描未完成时不要提交，并明确说明原因。

## 发布流程（cargo-dist）

发布配置位于 `dist-workspace.toml`、`Cargo.toml` 的 `[package.metadata.dist]`、`.github/build-setup.yml`（Linux GUI apt 构建依赖，必须放在 `.github/` 下，不能放在 `.github/workflows/`，否则 GitHub 会把它当成无效 workflow）和由 `dist generate` 生成的 `.github/workflows/release.yml`。`release.yml` 不可手改。

1. **版本发布流程**：更新 `Cargo.toml` 的 `version`，运行 `cargo check` 同步 `Cargo.lock`，`make verify` 通过后提交并推送 `main`；确认 CI 通过后打与版本一致的 `vX.Y.Z` tag 并推送（`git tag vX.Y.Z && git push origin vX.Y.Z`）。tag 已推送后不复用、不移动、不 force-push；发布失败修复后升 patch 版本发新 tag。
2. **GNOME Shell 版本耦合**：扩展 `extension/clip-kit@local/metadata.json` 的 `shell-version` 当前为 `["51"]`；Fedora/GNOME 升级（如 GNOME 52）后必须适配扩展并更新该字段后重新发版。
3. **平台范围**：仅构建 `x86_64-unknown-linux-gnu`（ubuntu-22.04 runner，glibc 2.35），不构建 aarch64、macOS 或 Windows。运行机器需具备 Wayland、fontconfig、freetype、EGL、xkbcommon、X11 等常见 Linux GUI 运行库。
4. **Runner/apt 依赖漂移**：ubuntu-22.04 镜像或 apt 包变化导致发布构建失败时，更新 `.github/build-setup.yml`（与 `.github/workflows/ci.yml` 的 apt 依赖保持一致），重新运行 `dist generate`；发布前本地跑 `make verify` 与 `dist_preflight.py`（或等价的 `dist generate --mode ci --check`、`dist plan`、`dist host --steps=create --tag=vX.Y.Z --output-format=json`）。
5. **配置改动纪律**：修改 `dist-workspace.toml` 或 `Cargo.toml` 的 dist 配置后，必须运行 `dist generate` 并提交生成的 `.github/workflows/release.yml`；发布后确认 `Release` workflow 成功且 GitHub Release 附件齐全（tar.xz、`.sha256`、`sha256.sum`、`clip-kit-installer.sh`、`source.tar.gz`）。

## 完成定义

- 需求范围内的行为已实现，未顺手修改无关模块。
- 正常路径、关键错误路径和边界条件有适当测试。
- `make verify` 通过；无法运行时明确说明原因，不把建议运行写成已经通过。
- 按 Phase 实现时，阶段退出标准有可观察证据；独立评审发现已修复或进入 `docs/specs/93-improvements-review.md`。
- 若本次工作对应已跟踪的交付模块，已同步 `docs/delivery/` 看板和模块证据；没有证据不得声称 Demo 或 verified。
- 配置、API、架构或操作方式变化已同步到对应文档。
- 变更不包含秘密、临时调试输出、`target/` 等生成缓存或无关文件。
