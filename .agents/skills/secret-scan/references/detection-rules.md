# 检测规则与调优

`scripts/secret_scan.py` 是自包含的（只用 Python 标准库），规则写在文件顶部的 `RULES` 列表里。本文件说明每条规则管什么、为什么会误报，以及怎么增删。

## 规则清单

| 规则 id | 级别 | 命中什么 | 典型误报 |
|---|---|---|---|
| `private-key` | 严重 | `-----BEGIN ... PRIVATE KEY-----` 块 | 文档里的密钥格式示例（不带真实密钥体时会漏判，属可接受的漏报） |
| `aws-access-key` | 严重 | `AKIA`/`ASIA` + 16 位大写字母数字 | 官方文档示例 `AKIAIOSFODNN7EXAMPLE`（已按占位值过滤） |
| `github-token` | 严重 | `ghp_`/`gho_`/`ghu_`/`ghs_`/`ghr_`、`github_pat_` | CI 模板里未替换的占位符（含 `your_`/`xxx` 时已过滤） |
| `slack-token` | 严重 | `xox[baprs]-` token、Slack incoming webhook URL | 演示文档里的示例 webhook |
| `google-api-key` | 高 | `AIza` + 35 位 | 地图/统计 SDK 示例中公开可用的浏览器 key（仍建议换成环境变量） |
| `openai-anthropic-key` | 严重 | `sk-`、`sk-proj-`、`sk-ant-` | 第三方库 README 的假 key |
| `stripe-key` | 严重 | `sk_live_`/`rk_live_`/`pk_*` | 测试模式 key：`sk_test_` 也会命中，级别仍为严重，需人工确认 |
| `jwt` | 高 | 三段式 `eyJ...` token | 测试夹具里预置的过期 token |
| `db-uri-with-password` | 严重 | `postgres://`、`mysql://`、`mongodb+srv://`、`redis://`、`amqp://` 后面直接跟 `用户:口令@主机` | 本地开发默认口令也会命中，应改为 env 引用 |
| `url-basic-auth` | 高 | `https://` 后面直接跟 `用户:口令@主机` | 私有包源地址 |
| `bearer-token` | 高 | `Authorization: Bearer <长串>` | 文档里的占位写法（含 `${}` 时已过滤） |
| `known-service-token` | 高 | SendGrid / Twilio / Telegram bot / npm / PyPI / Discord webhook | — |
| `generic-credential` | 高 | `*_key`、`secret`、`token`、`password`、`credential` 等字段通过 `=`、`:` 或 Go `:=` 赋值为 8 位以上字面量；引号值可含空格与标点 | 未加引号的标识符、成员链、可选链、`!!`、`??`、三元表达式会跳过；引号或未加引号值里的 URL、绝对路径（含正则字面量）、分页 token 与资源 ID 形态会跳过；值含占位提示词时已过滤 |
| `high-entropy` | 中 | 赋值上下文里 ≥24 位、香农熵 ≥4.2 且大小写数字混合的串 | `integrity:` 字段中的 SRI 哈希会跳过；URL/路径内的长片段会跳过；同一行只报一条；其他哈希值、base64 资源、压缩后的 ID 确认后可加行内忽略 |
| `sensitive-filename` | 高 | `.env*`、`id_rsa`、`*.pem`/`*.p12`/`*.keystore`、`.aws/credentials`、`.npmrc`、`service-account*.json`、`credentials.json`，含对应 `.tmpl` 文件 | `.env.example` 等公开模板已豁免，包括 `.env.example.tmpl`；`.env.tmpl` 与 `.env.production.tmpl` 不豁免 |
| `home-path` | 低 | `/home/<name>/`、`/Users/<name>/` | 文档中的示例路径；`/home/tester`、`/home/user` 等占位用户名自动跳过 |
| `windows-user-path` | 低 | `C:\Users\<name>` 及源码中的双反斜杠转义形式 | 同上 |
| `internal-ip` | 低 | `10.*`、`192.168.*`、`172.16–31.*` | 示例网段、Docker 默认网段 |
| `personal-email` | 低 | 非保留示例域的邮箱 | `example.com`、`example.org`、`example.net`、`.example` 及 localhost 会跳过；GitHub noreply（`users.noreply.github.com`）与 `noreply@` 自动跳过；开源项目的 Authors / 维护者邮箱仍会提示 |
| `oversized` | 低 | 超过 2 MB 的文件只报不扫 | 生成的 bundle |

低危项只提示、不阻断（默认阈值 `--fail-on high`），用 `--no-personal` 可整体关掉。凭据与隐私命中值在文本和 JSON 报告中均掩码，文件路径与行号保留用于定位。

## 占位值与降噪

脚本会自动放过这些形态，不算命中：

- 值里带 `example`、`sample`、`dummy`、`fake`、`changeme`、`your_`、`redacted`、`xxxx`、`todo`
- 值里带 `${...}`、`{{...}}、`process.env`、`os.environ`、`getenv`
- 未加引号的代码表达式：纯标识符、成员/可选链、`!!`、`??`、三元、调用或下标
- 引号或未加引号值里的 URL、绝对路径（含 JS/TS 正则字面量 `/.../`）、分页 token（如 `0||...`）与资源 ID 形态（如 `doc1234567890`）
- URL/路径内部的长片段不按高熵密钥报告，同一行的高熵串只报一条
- 纯数字、纯符号、`null`/`none`/`true`/`false`
- 家目录路径中的占位用户名（`tester`、`testuser`、`user`、`username`、`u`、`example`、`someone`、`dummy` 等）
- 公开 relay / 自动通知邮箱（`users.noreply.github.com`、`noreply@...` 等）
- 行内注释含 `secretscan:ignore`（任意注释形式，如 `#`、`//`；该行跳过所有规则，包括高熵检测）
- 路径匹配 `.secretscanignore` 里的 glob（每行一个，`#` 开头为注释）

`.secretscanignore` 示例：

```
fixtures/**
docs/samples/**
**/*.snap
```

注意：它只影响“是否报告”，不会阻止文件被提交。加之前必须由人确认该目录确实是假数据。

## 增删规则

在 `RULES` 里追加一项即可，字段为 `id` / `severity` / `desc` / `pattern`：

```python
{
    "id": "my-internal-token",
    "severity": "high",
    "desc": "公司内部服务 token（前缀 svc_）",
    "pattern": re.compile(r"\bsvc_[0-9a-f]{32}\b"),
}
```

约定：

1. 具体格式的规则放在前面，`generic-credential` 与 `high-entropy` 放在后面；同一个值被多条规则命中时保留先命中的规则，同一行的不同值不会因掩码长度相同而被去重。
2. 正则里带捕获组时，**最后一个参与匹配的捕获组必须是凭据值本身**，报告靠它做掩码，去重也使用该组的匹配范围。
3. 新增高误报规则时把级别定为低或中，避免卡住正常提交。
4. 不要在规则里写真实密钥做“测试样例”，需要样例时用 `EXAMPLE`/`xxxx` 形态，脚本会自动放过。

## 已知局限

- 只扫文本，二进制、图片、压缩包、Git LFS 指针不覆盖。
- 只扫“内容”，不判断上下文是否公开；开源仓库里的公开示例 key 也会命中。
- 不扫 `git log` 历史。要查历史需逐提交扫描或引入专用工具（gitleaks、trufflehog）。
- 不解码 base64/hex 里包裹的密钥。
- 大文件（>2 MB）只报不扫。
- 只覆盖常见 token 形态，自定义格式需自己加规则。
