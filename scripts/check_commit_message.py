#!/usr/bin/env python3
"""Validate Conventional Commits and English-only commit messages."""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

COMMIT_TYPES = (
    "build",
    "chore",
    "ci",
    "docs",
    "feat",
    "fix",
    "perf",
    "refactor",
    "revert",
    "style",
    "test",
)
HEADER_RE = re.compile(
    rf"^(?:{'|'.join(COMMIT_TYPES)})"
    r"(?:\([A-Za-z0-9][A-Za-z0-9._/-]*\))?!?: "
    r"\S(?:.*\S)?$"
)
AI_ATTRIBUTION_RE = re.compile(
    r"^\s*co-authored-by\s*:"
    r"|^\s*generated\s+(?:with|by)\s+\[?"
    r"(?:claude|codex|cursor|aider|copilot|openai|anthropic)",
    re.IGNORECASE,
)


def _content_lines(message: str) -> list[str]:
    normalized = message.replace("\r\n", "\n").replace("\r", "\n")
    return [line for line in normalized.split("\n") if not line.startswith("#")]


def validate_message(message: str) -> list[str]:
    """Return validation errors for content that Git would include in the commit."""
    lines = _content_lines(message)
    errors: list[str] = []
    content = "\n".join(lines)

    if not content.strip():
        return ["commit message is empty"]
    if not content.isascii():
        errors.append(
            "use English ASCII only in the type, scope, subject, body, and footer; "
            "non-English characters and emoji are not allowed"
        )

    header = lines[0]
    if not HEADER_RE.fullmatch(header):
        allowed = ", ".join(COMMIT_TYPES)
        errors.append(
            "header must match 'type(scope)!: description' with an English description; "
            f"allowed types: {allowed}"
        )

    if any(AI_ATTRIBUTION_RE.match(line) for line in lines):
        errors.append(
            "remove Co-Authored-By trailers and AI attribution lines from the commit message; "
            "keep only the human author's message"
        )

    has_body = len(lines) > 1 and any(line.strip() for line in lines[1:])
    if has_body and lines[1].strip():
        errors.append("add a blank line between the header and body")

    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("message_file", type=Path)
    args = parser.parse_args()

    try:
        message = args.message_file.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        print(f"commit message lint: cannot read {args.message_file}: {error}", file=sys.stderr)
        return 2

    errors = validate_message(message)
    if errors:
        for error in errors:
            print(f"commit message lint: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
