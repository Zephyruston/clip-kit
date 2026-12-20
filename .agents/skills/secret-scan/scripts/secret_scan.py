#!/usr/bin/env python3
"""提交前的凭据与隐私泄露扫描（仅依赖 Python 标准库）。

用法：
    python3 -B secret_scan.py                 # 默认扫描 git 暂存区
    python3 -B secret_scan.py --all           # 扫描仓库所有已跟踪文件的工作区版本
    python3 -B secret_scan.py --path src/     # 扫描指定目录或文件
    python3 -B secret_scan.py --json          # 机器可读输出
    python3 -B secret_scan.py --fail-on high  # 命中阈值（critical/high/medium/low/none）

退出码：0 未达到失败阈值；1 达到阈值；2 用法或环境错误。

设计约束：报告里绝不输出凭据原文，只给规则、位置和掩码片段，
避免扫描结果本身成为二次泄露渠道。
"""

from __future__ import annotations

import argparse
import json
import math
import re
import subprocess
import sys
from pathlib import Path
from typing import TypedDict

SEVERITY_ORDER = {"critical": 4, "high": 3, "medium": 2, "low": 1}
SEVERITY_LABEL = {"critical": "严重", "high": "高", "medium": "中", "low": "低"}

SKIP_DIRS = {
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "vendor",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".next",
    ".nuxt",
    "target",
    "out",
    "coverage",
    ".idea",
    ".gradle",
}

BINARY_EXT = {
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".webp",
    ".ico",
    ".bmp",
    ".pdf",
    ".zip",
    ".gz",
    ".tar",
    ".7z",
    ".rar",
    ".jar",
    ".war",
    ".class",
    ".so",
    ".dylib",
    ".dll",
    ".exe",
    ".bin",
    ".woff",
    ".woff2",
    ".ttf",
    ".otf",
    ".eot",
    ".mp3",
    ".mp4",
    ".mov",
    ".avi",
    ".sqlite",
    ".db",
}

MAX_FILE_BYTES = 2 * 1024 * 1024
SNIPPET_LIMIT = 8  # 每个文件最多展示的命中条数

PLACEHOLDER_HINTS = (
    "example",
    "placeholder",
    "changeme",
    "change_me",
    "change-me",
    "your_",
    "your-",
    "yourkey",
    "dummy",
    "fake",
    "sample",
    "redacted",
    "not-real",
    "notreal",
    "test-key",
    "test_key",
    "test-token",
    "test_token",
    "test-secret",
    "test_secret",
    "test-password",
    "xxxx",
    "****",
    "<",
    ">",
    "${",
    "{{",
    "process.env",
    "os.environ",
    "getenv",
    "env[",
    "todo",
)

# 测试夹具里常见的占位用户名，不视为真实隐私路径
PLACEHOLDER_HOME_USERS = frozenset(
    {
        "tester",
        "testuser",
        "test_user",
        "test-user",
        "test",
        "user",
        "username",
        "example",
        "someone",
        "dummy",
        "foobar",
        "u",
    }
)

# 标准 base64url 字母表，常见于编解码测试夹具，不是密钥
BASE64_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"

# 公开 relay / 自动通知地址，不代表个人身份
NON_PERSONAL_EMAIL_DOMAINS = ("users.noreply.github.com", "noreply.github.com")
NON_PERSONAL_EMAIL_LOCALPARTS = frozenset(
    {
        "noreply",
        "no-reply",
        "donotreply",
        "do-not-reply",
    }
)


class Rule(TypedDict):
    id: str
    severity: str
    desc: str
    pattern: re.Pattern[str] | None


# 规则顺序很重要：具体的密钥格式在前，宽泛的赋值规则在后，
# 同一行的重复命中会按先出现的规则保留。
RULES: list[Rule] = [
    {
        "id": "private-key",
        "severity": "critical",
        "desc": "私钥块（RSA/OPENSSH/EC/PGP 等）",
        "pattern": re.compile(
            r"-----BEGIN (?:[A-Z0-9]+ )?PRIVATE KEY-----", re.MULTILINE
        ),
    },
    {
        "id": "aws-access-key",
        "severity": "critical",
        "desc": "AWS Access Key ID",
        "pattern": re.compile(r"\b(?:AKIA|ASIA|ABIA|ACCA)[0-9A-Z]{16}\b"),
    },
    {
        "id": "github-token",
        "severity": "critical",
        "desc": "GitHub token（ghp_/gho_/ghu_/ghs_/ghr_/github_pat_）",
        "pattern": re.compile(
            r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{60,})\b"
        ),
    },
    {
        "id": "slack-token",
        "severity": "critical",
        "desc": "Slack token 或 webhook",
        "pattern": re.compile(
            r"\bxox[baprs]-[A-Za-z0-9-]{10,}|https://hooks\.slack\.com/services/[A-Za-z0-9/]+"
        ),
    },
    {
        "id": "google-api-key",
        "severity": "high",
        "desc": "Google API key",
        "pattern": re.compile(r"\bAIza[0-9A-Za-z_-]{35}\b"),
    },
    {
        "id": "openai-anthropic-key",
        "severity": "critical",
        "desc": "OpenAI / Anthropic 等 sk- 前缀密钥",
        "pattern": re.compile(r"\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{20,}\b"),
    },
    {
        "id": "stripe-key",
        "severity": "critical",
        "desc": "Stripe 密钥（sk_live_/rk_live_ 等）",
        "pattern": re.compile(r"\b(?:sk|rk|pk)_(?:live|test)_[0-9A-Za-z]{16,}\b"),
    },
    {
        "id": "jwt",
        "severity": "high",
        "desc": "JWT（可能含用户身份或权限声明）",
        "pattern": re.compile(
            r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b"
        ),
    },
    {
        "id": "db-uri-with-password",
        "severity": "critical",
        "desc": "带明文密码的数据库/消息队列连接串",
        "pattern": re.compile(
            r"\b(?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|rediss|amqp|amqps|mssql)"
            r"://[^\s:/@]+:[^\s@/]+@[^\s]+"
        ),
    },
    {
        "id": "url-basic-auth",
        "severity": "high",
        "desc": "URL 内嵌账号密码",
        "pattern": re.compile(r"\bhttps?://[^\s:/@]+:[^\s@/]{3,}@[^\s]+"),
    },
    {
        "id": "bearer-token",
        "severity": "high",
        "desc": "硬编码的 Bearer token",
        "pattern": re.compile(r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{20,}"),
    },
    {
        "id": "known-service-token",
        "severity": "high",
        "desc": "第三方服务 token（SendGrid/Twilio/Telegram/npm/PyPI/Discord）",
        "pattern": re.compile(
            r"\bSG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}"
            r"|\bSK[0-9a-f]{32}\b"
            r"|\bbot\d{8,10}:[A-Za-z0-9_-]{30,}"
            r"|\bnpm_[A-Za-z0-9]{36}\b"
            r"|\bpypi-AgEIcHlwaS5vcmc[A-Za-z0-9_-]{20,}"
            r"|https://(?:discord|discordapp)\.com/api/webhooks/[0-9]+/[A-Za-z0-9_-]+"
        ),
    },
    {
        "id": "generic-credential",
        "severity": "high",
        "desc": "敏感字段被直接赋值为字面量",
        "pattern": re.compile(
            r"(?ix)"
            r"(?:^|[\s{,;(])"
            r"[\"']?"
            r"[A-Za-z0-9_.-]*"
            r"(?:api[_-]?key|apikey|secret|token|password|passwd|pwd|passphrase|"
            r"access[_-]?key|private[_-]?key|client[_-]?secret|auth[_-]?token|"
            r"credential|session[_-]?key|signing[_-]?key)"
            r"[A-Za-z0-9_.-]*"
            r"[\"']?"
            r"\s*(?::=|=|:)\s*"
            r"(?:(['\"])((?:\\.|(?!\1)[^\r\n])+?)\1|([^\s'\"`,;]{8,}))"
        ),
    },
    {
        "id": "high-entropy",
        "severity": "medium",
        "desc": "高熵字符串，疑似随机生成的密钥",
        "pattern": None,  # 由 entropy_check 处理
    },
    {
        "id": "sensitive-filename",
        "severity": "high",
        "desc": "被提交的敏感文件（.env / 私钥 / 凭据文件）",
        "pattern": None,  # 由路径检查处理
    },
    {
        "id": "home-path",
        "severity": "low",
        "desc": "暴露本机用户名或绝对家目录路径",
        "pattern": re.compile(r"(?:/home/|/Users/)[A-Za-z0-9_.-]+(?:/|\b)"),
    },
    {
        "id": "windows-user-path",
        "severity": "low",
        "desc": "暴露 Windows 用户名路径",
        "pattern": re.compile(r"[A-Za-z]:[\\]+Users[\\]+[A-Za-z0-9_.-]+"),
    },
    {
        "id": "internal-ip",
        "severity": "low",
        "desc": "内网地址，可能暴露拓扑",
        "pattern": re.compile(
            r"\b(?:10\.\d{1,3}\.\d{1,3}\.\d{1,3}"
            r"|192\.168\.\d{1,3}\.\d{1,3}"
            r"|172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3})\b"
        ),
    },
    {
        "id": "personal-email",
        "severity": "low",
        "desc": "个人邮箱地址",
        "pattern": re.compile(
            r"\b[A-Za-z0-9._%+-]+@"
            r"(?!(?:[A-Za-z0-9-]+\.)*example(?:\.(?:com|org|net))?\b|localhost\b)"
            r"[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b"
        ),
    },
]

SENSITIVE_NAME_PATTERNS = [
    (re.compile(r"(?:^|/)\.env(?:\.|$)"), "环境变量文件"),
    (re.compile(r"(?:^|/)\.envrc$"), "direnv 配置"),
    (re.compile(r"(?:^|/)id_(?:rsa|dsa|ecdsa|ed25519)$"), "SSH 私钥"),
    (
        re.compile(r"\.(?:pem|p12|pfx|keystore|jks|ppk)$", re.IGNORECASE),
        "证书/密钥文件",
    ),
    (re.compile(r"(?:^|/)\.aws/credentials$"), "AWS 凭据"),
    (
        re.compile(r"(?:^|/)\.(?:npmrc|pypirc|netrc|docker/config\.json)$"),
        "包管理器/注册表凭据",
    ),
    (
        re.compile(r"(?:^|/)service[-_]?account[^/]*\.json$", re.IGNORECASE),
        "服务账号 JSON",
    ),
    (re.compile(r"(?:^|/)credentials(?:\.json)?$", re.IGNORECASE), "凭据文件"),
    (
        re.compile(
            r"(?:^|/)(?:secret|secrets)\.(?:ya?ml|json|toml|ini)$", re.IGNORECASE
        ),
        "明文密钥配置",
    ),
]


def shannon_entropy(text: str) -> float:
    if not text:
        return 0.0
    counts: dict[str, int] = {}
    for ch in text:
        counts[ch] = counts.get(ch, 0) + 1
    total = len(text)
    return -sum((n / total) * math.log2(n / total) for n in counts.values())


def is_placeholder(value: str) -> bool:
    value = value.strip().strip("'\"")
    if not value:
        return True
    low = value.lower()
    if low in {"null", "none", "true", "false", "nil", "undefined", "empty"}:
        return True
    if any(hint in low for hint in PLACEHOLDER_HINTS):
        return True
    if re.fullmatch(r"[xX*._\-]+", value):
        return True
    return bool(re.fullmatch(r"\d+", value))


def is_placeholder_home_path(value: str) -> bool:
    match = re.fullmatch(r"/(?:home|Users)/([A-Za-z0-9_.-]+)/?", value)
    return bool(match and match.group(1).lower() in PLACEHOLDER_HOME_USERS)


def is_non_personal_email(value: str) -> bool:
    local, _, domain = value.partition("@")
    if not domain:
        return False
    if domain.lower().endswith(NON_PERSONAL_EMAIL_DOMAINS):
        return True
    return local.lower() in NON_PERSONAL_EMAIL_LOCALPARTS


_MEMBER_CHAIN_RE = re.compile(
    r"[A-Za-z_$][A-Za-z0-9_$]*(?:(?:\?\.|\.)[A-Za-z_$][A-Za-z0-9_$]*)+!?"
)


def is_code_expression(value: str) -> bool:
    """未加引号的值是否是代码表达式，而不是字面量凭据。"""
    v = value.strip()
    if not v:
        return True
    # 纯标识符（pageToken、APP_SECRET、tokens）是变量引用；带数字的可能是弱口令，保留。
    if re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*!?", v):
        return not re.search(r"\d", v)
    # 成员访问 / 可选链 / 非空断言：this.creds.appSecret、app.data?.data?.app_token
    if _MEMBER_CHAIN_RE.fullmatch(v):
        return True
    if v.startswith(("!", "~")):
        return True
    # 调用、下标、对象字面量、三元、空值合并、逻辑运算
    if re.search(r"[()\[\]{}]|\?\?|\?\.|\|\||&&", v):
        return True
    return "?" in v or ":" in v


def is_url_or_path(value: str) -> bool:
    """字面量是否是 URL 或文件路径，不应按凭据报告。"""
    v = value.strip()
    if re.match(r"(?i)^(?:https?|ftp|ssh|git|file)://", v):
        return True
    if re.match(r"^(?:/|~/|[A-Za-z]:[\\/]|\\\\)", v):
        return True
    return v.lower().startswith("www.")


_OPAQUE_ID_PREFIXES = frozenset(
    {
        "doc",
        "docx",
        "doxcn",
        "tok",
        "bascn",
        "tbl",
        "rec",
        "sht",
        "shtcn",
        "fld",
        "fldcn",
        "wik",
        "wikcn",
        "nodcn",
        "boxcn",
        "bitable",
    }
)


def is_opaque_identifier(value: str) -> bool:
    """常见的资源 ID / 分页 token 形态，不是密钥。

    只认明确的前缀，避免把 ``secret123456`` 这类弱口令一并放过。
    """
    v = value.strip()
    if re.fullmatch(r"\d+\|\|[\d|]+", v):
        return True
    if not re.fullmatch(r"[A-Za-z0-9]+", v):
        return False
    prefix = re.match(r"[a-z]+", v)
    return bool(prefix and prefix.group(0) in _OPAQUE_ID_PREFIXES)


def mask(value: str) -> str:
    value = value.strip().strip("'\"")
    if len(value) <= 8:
        return "*" * len(value)
    head = value[:4]
    return f"{head}{'*' * min(len(value) - 4, 28)} ({len(value)} 字符)"


def line_of(text: str, pos: int) -> int:
    return text.count("\n", 0, pos) + 1


class Finding:
    __slots__ = ("desc", "evidence", "line", "note", "path", "rule", "severity")

    def __init__(self, rule, severity, desc, path, line, evidence, note=""):
        self.rule = rule
        self.severity = severity
        self.desc = desc
        self.path = path
        self.line = line
        self.evidence = evidence
        self.note = note

    def as_dict(self) -> dict:
        return {
            "rule": self.rule,
            "severity": self.severity,
            "description": self.desc,
            "path": self.path,
            "line": self.line,
            "evidence": self.evidence,
            "note": self.note,
        }


def load_ignore_patterns(root: Path) -> tuple[list[str], Path]:
    """读取 .secretscanignore：每行一个 glob，支持 # 注释。返回 (patterns, 基准目录)。"""
    for candidate in (root / ".secretscanignore", Path.cwd() / ".secretscanignore"):
        if candidate.is_file():
            out = []
            for raw in candidate.read_text(
                encoding="utf-8", errors="replace"
            ).splitlines():
                line = raw.strip()
                if line and not line.startswith("#"):
                    out.append(line)
            return out, candidate.parent
    return [], root


def rel_for(path: Path | str, base: Path) -> str:
    """把路径换算成相对 ignore 文件的路径，便于 glob 匹配。"""
    try:
        return str(Path(path).resolve().relative_to(base.resolve()))
    except ValueError:
        return str(path)


def path_is_ignored(path: str, patterns: list[str]) -> bool:
    from fnmatch import fnmatch

    norm = path.replace("\\", "/")
    return any(fnmatch(norm, p) or fnmatch("/" + norm, p) for p in patterns)


def is_binary(data: bytes) -> bool:
    return b"\x00" in data[:8192]


def scan_text(path: str, text: str, personal: bool, findings: list[Finding]) -> None:
    # 同一值被多条规则命中时保留 RULES 中靠前的规则；不同值即使同行等长也都保留。
    seen: set[tuple[int, int, int]] = set()
    lines = text.splitlines()

    def ignored(line_no: int) -> bool:
        return (
            "secretscan:ignore" in lines[line_no - 1]
            if 0 < line_no <= len(lines)
            else False
        )

    def add(rule_id, severity, desc, line, evidence, start, end, note=""):
        key = (line, start, end)
        if key in seen:
            return
        seen.add(key)
        findings.append(Finding(rule_id, severity, desc, path, line, evidence, note))

    for rule in RULES:
        pattern = rule["pattern"]
        if pattern is None:
            continue
        if not personal and rule["severity"] == "low":
            continue
        for match in pattern.finditer(text):
            # 取最后一个参与匹配的捕获组；泛化规则的引号与值分属不同捕获组。
            group_index = match.lastindex or 0
            value = (match.group(group_index) or "") if group_index else match.group(0)
            start, end = match.span(group_index) if group_index else match.span()
            # 泛化规则可能从前一行的换行符开始匹配，位置必须以凭据值为准。
            line_no = line_of(text, start)
            if ignored(line_no):
                continue
            if rule["id"] == "generic-credential":
                if len(value) < 8:
                    continue
                if not match.group(1) and is_code_expression(value):
                    continue
                if is_url_or_path(value) or is_opaque_identifier(value):
                    continue
            if rule["id"] == "home-path" and is_placeholder_home_path(match.group(0)):
                continue
            if rule["id"] == "personal-email" and is_non_personal_email(match.group(0)):
                continue
            if rule["id"] == "private-key":
                evidence = match.group(0)  # 仅保留块头，不包含私钥材料
            else:
                if rule["id"] not in {
                    "home-path",
                    "internal-ip",
                    "personal-email",
                    "windows-user-path",
                } and is_placeholder(value):
                    continue
                if rule["id"] == "home-path":
                    evidence = re.sub(
                        r"((?:/home/|/Users/))[A-Za-z0-9_.-]+", r"\1*", match.group(0)
                    )
                elif rule["id"] == "windows-user-path":
                    evidence = re.sub(
                        r"(Users[\\]+)[A-Za-z0-9_.-]+", r"\1*", match.group(0)
                    )
                else:
                    evidence = mask(value)
            add(
                rule["id"],
                rule["severity"],
                rule["desc"],
                line_no,
                evidence,
                start,
                end,
            )

    # 高熵串：只在看起来像赋值/列表项的上下文中判定，降低噪声
    line_start = 0
    entropy_lines: set[int] = set()
    for line_no, raw in enumerate(text.splitlines(keepends=True), 1):
        current_line_start = line_start
        line_start += len(raw)
        if "secretscan:ignore" in raw:
            continue
        if "=" not in raw and ":" not in raw:
            continue
        # URL 里的长路径段（如飞书文档链接）不是 base64 密钥。
        url_spans = [
            m.span() for m in re.finditer(r"(?i)\b(?:https?|ftp)://\S+|\bwww\.\S+", raw)
        ]
        for token_match in re.finditer(r"[A-Za-z0-9+/_=-]{24,}", raw):
            token = token_match.group(0)
            if line_no in entropy_lines:
                continue
            if BASE64_ALPHABET in token:
                continue
            if any(
                start <= token_match.start() and token_match.end() <= end
                for start, end in url_spans
            ):
                continue
            if token.startswith(("/", "~/")):
                continue
            if re.search(r"\bintegrity\s*:", raw) and re.fullmatch(
                r"sha(?:1|224|256|384|512)-[A-Za-z0-9+/=_-]+", token
            ):
                continue
            if is_placeholder(token):
                continue
            if len(set(token)) < 8:
                continue
            if not (
                re.search(r"[a-z]", token)
                and re.search(r"[A-Z]", token)
                and re.search(r"\d", token)
            ):
                continue
            if shannon_entropy(token) < 4.2:
                continue
            add(
                "high-entropy",
                "medium",
                "高熵字符串，疑似随机生成的密钥",
                line_no,
                mask(token),
                current_line_start + token_match.start(),
                current_line_start + token_match.end(),
                "确认是否为测试数据，否则应移出代码",
            )
            entropy_lines.add(line_no)


def scan_file(path: str, data: bytes, personal: bool, findings: list[Finding]) -> None:
    if len(data) > MAX_FILE_BYTES:
        findings.append(
            Finding(
                "oversized",
                "low",
                "文件过大，跳过内容扫描",
                path,
                0,
                f"{len(data)} 字节",
            )
        )
        return
    if is_binary(data):
        return
    text = data.decode("utf-8", errors="replace")
    scan_text(path, text, personal, findings)


def check_filename(path: str, findings: list[Finding]) -> None:
    base = path.replace("\\", "/")
    # .env.example.tmpl 仍是公开模板；但 .env.tmpl / .env.production.tmpl 不能豁免。
    template_base = re.sub(r"\.tmpl$", "", base, flags=re.IGNORECASE)
    if re.search(
        r"\.(?:example|sample|template|dist|tpl)$", template_base, re.IGNORECASE
    ):
        return
    for pattern, label in SENSITIVE_NAME_PATTERNS:
        if pattern.search(template_base):
            findings.append(
                Finding(
                    "sensitive-filename",
                    "high",
                    f"被提交的敏感文件：{label}",
                    path,
                    0,
                    base,
                )
            )
            return


def git(*args: str, cwd: Path | None = None) -> str:
    result = subprocess.run(
        ["git", *args],
        cwd=cwd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if result.returncode != 0:
        raise RuntimeError(result.stderr.strip() or f"git {' '.join(args)} 失败")
    return result.stdout


def repo_root() -> Path:
    return Path(git("rev-parse", "--show-toplevel").strip())


def staged_targets(root: Path) -> list[str]:
    out = git("diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z", cwd=root)
    return [p for p in out.split("\0") if p]


def tracked_targets(root: Path) -> list[str]:
    out = git("ls-files", "-z", cwd=root)
    return [p for p in out.split("\0") if p]


def read_staged(root: Path, path: str) -> bytes:
    proc = subprocess.run(
        ["git", "show", f":{path}"],
        cwd=root,
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"无法读取暂存版本：{path}")
    return proc.stdout


def walk_paths(target: Path) -> list[Path]:
    if target.is_file():
        return [] if target.suffix.lower() in BINARY_EXT else [target]
    found = []
    for child in sorted(target.rglob("*")):
        if not child.is_file():
            continue
        if any(part in SKIP_DIRS for part in child.parts):
            continue
        if child.suffix.lower() in BINARY_EXT:
            continue
        found.append(child)
    return found


def render_text(findings: list[Finding], scope: str, root: Path | None) -> str:
    order = sorted(
        findings,
        key=lambda f: (-SEVERITY_ORDER[f.severity], f.path, f.line),
    )
    lines = ["secret-scan 报告", f"范围：{scope}"]
    if root:
        lines.append(f"仓库：{root}")
    lines.append("")

    if not order:
        lines.append("未发现可疑凭据或隐私泄露。")
        return "\n".join(lines)

    current = None
    for f in order:
        if f.path != current:
            if current is not None:
                lines.append("")
            current = f.path
            lines.append(f"  {f.path}")
        where = f":{f.line}" if f.line else ""
        lines.append(
            f"    [{SEVERITY_LABEL[f.severity]}] {f.rule}  {where}  {f.evidence}"
        )
        lines.append(f"      {f.desc}")
        if f.note:
            lines.append(f"      {f.note}")

    counts = {}
    for f in findings:
        counts[f.severity] = counts.get(f.severity, 0) + 1
    summary = "，".join(
        f"{SEVERITY_LABEL[s]} {counts[s]}"
        for s in ("critical", "high", "medium", "low")
        if counts.get(s)
    )
    lines.append("")
    lines.append(f"汇总：{summary}")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(
        description="提交前扫描暂存的凭据与隐私泄露（结果中的凭据一律脱敏）"
    )
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--staged", action="store_true", help="扫描 git 暂存区（默认）")
    group.add_argument(
        "--all", action="store_true", help="扫描所有已跟踪文件的工作区版本"
    )
    group.add_argument("--path", metavar="PATH", help="扫描指定目录或文件")
    parser.add_argument("--json", action="store_true", help="输出 JSON")
    parser.add_argument(
        "--fail-on",
        default="high",
        choices=["critical", "high", "medium", "low", "none"],
        help="达到该严重级别即以退出码 1 结束（默认 high）",
    )
    parser.add_argument(
        "--no-personal",
        action="store_true",
        help="跳过家目录、内网 IP、邮箱等低危隐私项",
    )
    parser.add_argument("--quiet", action="store_true", help="只输出汇总")
    args = parser.parse_args()

    personal = not args.no_personal
    findings: list[Finding] = []
    scope = ""
    root: Path | None = None

    try:
        if args.path:
            target = Path(args.path).resolve()
            if not target.exists():
                print(f"错误：路径不存在：{target}", file=sys.stderr)
                return 2
            scan_root = target if target.is_dir() else target.parent
            patterns, ignore_base = load_ignore_patterns(scan_root)
            files = [
                p
                for p in walk_paths(target)
                if not path_is_ignored(rel_for(p, ignore_base), patterns)
            ]
            scope = f"{target}（{len(files)} 个文件）"
            for file in files:
                rel = str(file)
                check_filename(rel, findings)
                scan_file(rel, file.read_bytes(), personal, findings)
        else:
            root = repo_root()
            patterns, ignore_base = load_ignore_patterns(root)
            if args.all:
                targets = tracked_targets(root)
                scope_name = "工作区已跟踪文件"
            else:
                targets = staged_targets(root)
                scope_name = "git 暂存区"
            targets = [
                t
                for t in targets
                if not path_is_ignored(rel_for(root / t, ignore_base), patterns)
            ]
            if args.all:
                # git ls-files 仍列出工作区中已删除的文件和 submodule；它们没有可读内容。
                targets = [t for t in targets if (root / t).is_file()]
            scope = f"{scope_name}（{len(targets)} 个文件）"
            for rel in targets:
                if Path(rel).suffix.lower() in BINARY_EXT:
                    continue
                check_filename(rel, findings)
                data = (
                    read_staged(root, rel)
                    if not args.all
                    else (root / rel).read_bytes()
                )
                scan_file(rel, data, personal, findings)
    except (RuntimeError, OSError) as exc:
        message = str(exc)
        if "not a git repository" in message:
            message += "\n提示：当前目录不是 git 仓库，改用 --path <目录> 扫描文件。"
        print(f"错误：{message}", file=sys.stderr)
        return 2

    threshold = SEVERITY_ORDER.get(args.fail_on, 0)
    failed = (
        any(SEVERITY_ORDER[f.severity] >= threshold for f in findings)
        if threshold
        else False
    )

    if args.json:
        print(
            json.dumps(
                {
                    "scope": scope,
                    "root": str(root) if root else None,
                    "findings": [f.as_dict() for f in findings],
                    "summary": {
                        s: sum(1 for f in findings if f.severity == s)
                        for s in SEVERITY_ORDER
                    },
                    "failed": failed,
                    "fail_on": args.fail_on,
                },
                ensure_ascii=False,
                indent=2,
            )
        )
    elif args.quiet:
        counts = {
            s: sum(1 for f in findings if f.severity == s) for s in SEVERITY_ORDER
        }
        status = "失败" if failed else "通过"
        detail = "，".join(f"{SEVERITY_LABEL[s]} {n}" for s, n in counts.items() if n)
        print(f"secret-scan：{status}（{detail or '无命中'}）")
    else:
        print(render_text(findings, scope, root))
        print(
            f"\n结论：{'失败，请先处理命中项' if failed else '通过'}（阈值 {args.fail_on}）"
        )

    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
