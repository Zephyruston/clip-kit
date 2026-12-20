---
name: secret-scan
description: 提交前扫描本次改动是否带出凭据或隐私信息——API key、token、私钥、带明文密码的连接串、.env 与证书文件、家目录路径、内网地址、个人邮箱等，按严重级别给出脱敏报告并可阻断提交。当 AI 刚完成实现、准备 git commit，用户或智能体要求"检查有没有泄露 / commit 前扫一遍 / secret scanning / 提交前安全检查 / 看看 diff 里有没有密钥"时使用；也可用于审查指定目录或某个文件。
license: MIT
agent_created: true
---

# secret-scan

## 概述

在“代码写完、尚未提交”的时点做一次凭据与隐私体检：只看本次改动，输出带位置和掩码的分级报告，命中高危时以非零退出码阻断提交。

扫描器是 `scripts/secret_scan.py`，只依赖 Python 3 标准库，不需要安装 gitleaks / trufflehog。规则清单与调优见 `references/detection-rules.md`，命中后的处置见 `references/remediation.md`。

## 核心原则

1. **默认只看暂存区。** 全仓库扫描会被历史遗留问题淹没；用户要查历史或整个目录时再显式指定。
2. **报告不回显原文。** 凭据与隐私命中值一律掩码，文件路径和行号保留用于定位。不要把密钥粘进对话、提交信息、PR 描述或报告文件。
3. **先定性再动手。** 区分真凭据、测试假值、环境变量引用、文档示例；不要看到命中就直接改代码或加忽略。
4. **进过历史即视为泄露。** 删代码不等于补救，必须提醒轮换。轮换优先级见 `references/remediation.md`。
5. **不替用户做有副作用的决定。** 不自动改写源码、不擅自创建 `.secretscanignore`、不用 `--no-verify`、不执行 `filter-repo` 或 force push。
6. **扫描通过不等于安全。** 明确说明覆盖面：只扫文本内容、不扫 git 历史、不解码 base64、跳过二进制与大文件。

## 工作流

### 第 0 步：确认范围

默认扫描 git 暂存区，无需询问。出现以下情况才确认：

- 改动还没 `git add` → 用 `--path <改动文件或目录>`，或先 `git add` 再扫。
- 用户要查“整个仓库 / 历史遗留” → 用 `--all`，并说明结果含存量问题。
- 当前目录不是 git 仓库 → 用 `--path .`。

### 第 1 步：运行扫描

脚本路径相对本技能目录：

```bash
python3 -B <技能目录>/scripts/secret_scan.py            # 暂存区，默认
python3 -B <技能目录>/scripts/secret_scan.py --all      # 已跟踪文件
python3 -B <技能目录>/scripts/secret_scan.py --path src/
python3 -B <技能目录>/scripts/secret_scan.py --path config.py
python3 -B <技能目录>/scripts/secret_scan.py --json     # 需要程序化处理时
```

统一加 `-B`（等同于 `PYTHONDONTWRITEBYTECODE=1`），避免在技能目录和被扫仓库里留下 `__pycache__` / `.pyc`。

退出码：`0` 通过，`1` 达到阈值（默认 `high`），`2` 用法或环境错误。`--quiet` 只输出一行汇总，适合钩子或快速确认。

### 第 2 步：逐条定性

按报告分组读，不要一次贴给用户一大段。对每条命中判断属于哪类：

- **真凭据**：长度与格式都符合真实签发规则，且不像占位值 → 按泄露处理。
- **测试假值**：`EXAMPLE`、`xxxx`、`test-`、纯重复字符 → 建议改成更明显的假值，而不是直接忽略。
- **环境引用**：值是 `os.environ[...]`、`${VAR}`、`process.env.X` → 说明写法不规范，通常无需处理。
- **文档/示例**：README、教程、快照里的演示值 → 与用户确认是否可公开。

严重项与高危项必须逐条给出结论，不能只报数量；同一文件、同一规则、同一结论的多条命中可以合并成一条，但必须列全所有 `文件:行号`。低危项可合并成一句提示。

### 第 3 步：处置

把结论和改法交给用户，改动前先征得同意：

- 未提交的：删掉硬编码值，改为环境变量读取，同步更新 `.env.example`；改完重新 `git add`。
- 已进入历史或已推送的：先提醒到服务方吊销并轮换凭据，再讨论是否清理历史（需用户确认，可能涉及 force push 和协作者重新克隆）。
- 假阳性：优先“把假值改得更假”，其次行内忽略（`# secretscan:ignore`，TS/JS 用 `// secretscan:ignore`；扫描器只看该行是否包含 `secretscan:ignore`），最后才考虑 `.secretscanignore` 路径忽略。

如果仓库本身就是脱敏/安全工具，测试夹具和规则正则会让扫描产生大量“预期命中”：逐项确认值确实是假数据后，不要为了变绿强改夹具或放宽规则，优先按文件粒度写进 `.secretscanignore`（逐文件列出，不要整目录放行），或在确认过的行加行内忽略；改动前先向用户说明取舍。

处理细节和命令见 `references/remediation.md`。

### 第 4 步：复扫

每次改动后重跑同一条命令，直到退出码为 `0` 或剩余项都是用户明确接受的假阳性。不要用降低阈值、删除规则的方式让它变绿。

### 第 5 步：给出结论

用下面这个结构，简短、可核对：

```
secret-scan：通过 / 失败（严重 N，高 N，中 N，低 N）
范围：<暂存区 / 目录>，<文件数> 个文件
命中：
- <文件>:<行> <规则> —— <真凭据/假值/待确认>，建议 <动作>
未覆盖：git 历史、二进制文件、base64 包裹内容
```

## 判定与降噪

- 占位值（含 `example`、`changeme`、`your_`、`${...}` 等）扫描器会自动放过，不必手工忽略。
- 未加引号的代码表达式（`pageToken`、`this.creds.appSecret`、`env.feishu.appSecret`、`!!appToken`、`?? 0` 等）和 URL/绝对路径（含 JS/TS 正则字面量）/分页 token/资源 ID 字面量会自动跳过，避免在 TS/Go 代码里把字段引用当成硬编码凭据。
- 家目录里的占位用户名（`/home/tester`、`/home/user`、`/home/u` 等）和 GitHub noreply / `noreply@` 邮箱也会自动跳过；真实用户名与普通个人邮箱仍会提示。
- 行内注释含 `secretscan:ignore`（任意注释形式，如 `#`、`//`）让该行跳过全部规则，只适合逐个确认过的假值，不要批量使用。
- `.secretscanignore` 使用 glob，每行一条；新增前必须确认目录内全是假数据，并向用户说明它只影响报告、不阻止提交。
- 需要扩展规则时改 `scripts/secret_scan.py` 里的 `RULES`，注意最后一个参与匹配的捕获组必须是凭据值本身（掩码与去重依赖它）。

## 资源

- `scripts/secret_scan.py` —— 扫描器。纯标准库，可直接执行；修改前先读顶部 `RULES` 与用法说明。
- `scripts/test_secret_scan.py` —— 回归测试。运行 `python3 -B -m unittest -v test_secret_scan.py`（在 `scripts/` 目录下）。
- `references/detection-rules.md` —— 每条规则管什么、典型误报、占位值规则、增删规则的方法、已知局限。
- `references/remediation.md` —— 定性表、未提交与已提交的处置、轮换优先级、假阳性处理、可选的 pre-commit 钩子。
