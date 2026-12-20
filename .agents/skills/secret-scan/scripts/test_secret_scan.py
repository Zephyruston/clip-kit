import base64
import hashlib
import io
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

import secret_scan


def scan(text: str) -> list[secret_scan.Finding]:
    findings: list[secret_scan.Finding] = []
    secret_scan.scan_text("fixture.ts", text, True, findings)
    return findings


class GenericCredentialTests(unittest.TestCase):
    def test_ignores_code_expressions(self) -> None:
        text = "\n".join(  # noqa: FLY002
            [
                "apiToken: asString(record.apiToken) ?? DEFAULTS.apiToken,",
                "this.apiToken = config.apiToken.trim()",
                "apiToken: this.config.apiToken.get(),",
                'apiToken: volatile("unit-test-value"),',
                'secret_source = self.templates / "common/secret"',
            ]
        )

        self.assertFalse(any(f.rule == "generic-credential" for f in scan(text)))

    def test_ignores_member_boolean_and_bare_identifier_values(self) -> None:
        text = "\n".join(  # noqa: FLY002
            [
                "appSecret: this.creds.appSecret,",
                "pageToken: p.pageToken,",
                "token: body.tenant_access_token,",
                "appToken: app.data?.data?.app?.app_token,",
                "docsToken: e.docs_token!,",
                "hasToken: !!appToken,",
                "tokens: cu.tokens ?? 0,",
                "token: input.identity,",
                "appSecret: env.feishu.appSecret,",
                "apiToken: pageToken,",
            ]
        )

        self.assertFalse(any(f.rule == "generic-credential" for f in scan(text)))

    def test_ignores_url_path_and_opaque_identifier_literals(self) -> None:
        text = "\n".join(  # noqa: FLY002
            [
                'appToken: "https://xx.feishu.cn/base/bascnA?table=tbl1",',
                'tokenEndpoint: "https://accounts.feishu.cn/oauth/v3/token",',
                'tokenFile: "/tmp/jarvis-s3-bitable-token.json",',
                'token: "doc1234567890",',
                'docs_token: "tokDocx123456",',
                'appToken: "bascnABC",',
                'page_token: "0||7685021208269557015",',
            ]
        )

        self.assertFalse(any(f.rule == "generic-credential" for f in scan(text)))

    def test_ignores_unquoted_path_regex_and_opaque_literals(self) -> None:
        text = "\n".join(  # noqa: FLY002
            [
                "const PRIVATE_KEY_BLOCK = /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/g",
                "tokenFile: /tmp/jarvis-s3-bitable-token.json",
                "docs_token: doc1234567890",
                "page_token: 0||7685021208269557015",
            ]
        )

        self.assertFalse(any(f.rule == "generic-credential" for f in scan(text)))

    def test_still_detects_alphanumeric_passwords(self) -> None:
        for value in ("hunter22", "secret123456", "abcDEF123456"):
            self.assertTrue(
                any(
                    f.rule == "generic-credential" for f in scan(f'password: "{value}"')
                ),
                value,
            )

    def test_detects_json_quoted_key(self) -> None:
        text = '{"client_secret": "unit-test-value-123"}'

        self.assertEqual(sum(f.rule == "generic-credential" for f in scan(text)), 1)

    def test_ignores_json_opaque_values(self) -> None:
        text = '{"page_token": "0||7685021208269557015", "appToken": "bascnABC"}'

        self.assertFalse(any(f.rule == "generic-credential" for f in scan(text)))

    def test_detects_quoted_literal(self) -> None:
        value = "unit-" + "test-value-123"
        text = f'apiToken = "{value}"'

        self.assertEqual(sum(f.rule == "generic-credential" for f in scan(text)), 1)

    def test_detects_quoted_literal_with_parentheses(self) -> None:
        value = "unit-" + "test(value)"
        text = f'apiToken = "{value}"'

        self.assertEqual(sum(f.rule == "generic-credential" for f in scan(text)), 1)

    def test_detects_unquoted_literal(self) -> None:
        value = "unit-" + "test-value-123"
        text = f"password: {value}"

        self.assertEqual(sum(f.rule == "generic-credential" for f in scan(text)), 1)

    def test_detects_go_short_declaration(self) -> None:
        text = 'password := "Abcd1234!"'

        self.assertTrue(any(f.rule == "generic-credential" for f in scan(text)))

    def test_detects_quoted_passphrase_with_spaces_and_punctuation(self) -> None:
        text = 'password = "correct horse, battery; staple!"'

        self.assertTrue(any(f.rule == "generic-credential" for f in scan(text)))

    def test_reports_distinct_credentials_on_same_line(self) -> None:
        text = 'password="abcdefgh" token="ijklmnop"'

        self.assertEqual(sum(f.rule == "generic-credential" for f in scan(text)), 2)

    def test_keeps_specific_rule_for_same_credential(self) -> None:
        value = "AKIA" + "ABCDEFGHIJKLMNOP"
        text = f'aws_access_key = "{value}"'
        rules = [f.rule for f in scan(text)]

        self.assertIn("aws-access-key", rules)
        self.assertNotIn("generic-credential", rules)


class HighEntropyTests(unittest.TestCase):
    def test_ignores_lockfile_integrity_hash(self) -> None:
        digest = base64.b64encode(hashlib.sha512(b"unit-test").digest()).decode()
        text = f"resolution: {{integrity: sha512-{digest}}}"

        self.assertFalse(any(f.rule == "high-entropy" for f in scan(text)))

    def test_detects_non_integrity_high_entropy_value(self) -> None:
        digest = base64.b64encode(hashlib.sha512(b"unit-test").digest()).decode()
        text = f'checksum = "{digest}"'

        self.assertTrue(any(f.rule == "high-entropy" for f in scan(text)))

    def test_dedupes_generic_rule_after_first_line(self) -> None:
        digest = base64.b64encode(hashlib.sha512(b"unit-test").digest()).decode()
        text = f'\napi_token = "{digest}"'
        findings = scan(text)
        rules = [f.rule for f in findings]

        self.assertIn("generic-credential", rules)
        self.assertNotIn("high-entropy", rules)
        self.assertEqual(
            next(f.line for f in findings if f.rule == "generic-credential"), 2
        )

    def test_ignores_long_url_path_segments(self) -> None:
        text = (
            "- 链接:[新建多维表格](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/bitable-v1/app/create)、"
            "[概述](https://open.feishu.cn/document/server-docs/docs/bitable-v1/bitable-overview)"
        )

        self.assertFalse(any(f.rule == "high-entropy" for f in scan(text)))

    def test_ignores_base64_alphabet_constant(self) -> None:
        text = (
            "const ALPHABET: &[u8; 64] = "
            'b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";'
        )

        self.assertFalse(any(f.rule == "high-entropy" for f in scan(text)))

    def test_deduplicates_high_entropy_per_line(self) -> None:
        digest = base64.b64encode(hashlib.sha512(b"unit-test").digest()).decode()
        text = f'first = "{digest}" second = "{digest}"'
        findings = [f for f in scan(text) if f.rule == "high-entropy"]

        self.assertEqual(len(findings), 1)


class HomePathTests(unittest.TestCase):
    def test_ignores_placeholder_users(self) -> None:
        for path in (
            "/home/tester/work",
            "/Users/Tester/x",
            "/home/testuser/y",
            "/home/u/work",
            "/Users/u/x",
        ):
            self.assertFalse(any(f.rule == "home-path" for f in scan(path)))

    def test_detects_non_placeholder_user(self) -> None:
        findings = [f for f in scan("/home/alice/work") if f.rule == "home-path"]

        self.assertTrue(findings)
        self.assertNotIn("alice", findings[0].evidence)
        self.assertEqual(findings[0].evidence, "/home/*/")


class PersonalEmailTests(unittest.TestCase):
    def test_ignores_reserved_example_tld(self) -> None:
        self.assertFalse(
            any(f.rule == "personal-email" for f in scan("pass@habitica.example"))
        )

    def test_detects_other_domains(self) -> None:
        email = "person@" + "company.com"
        findings = [f for f in scan(email) if f.rule == "personal-email"]

        self.assertTrue(findings)
        self.assertNotIn("company.com", findings[0].evidence)

    def test_ignores_github_noreply(self) -> None:
        for email in (
            "12345+dev@" + "users.noreply.github.com",
            "dev@" + "noreply.github.com",
        ):
            self.assertFalse(any(f.rule == "personal-email" for f in scan(email)))

    def test_ignores_automated_localpart(self) -> None:
        self.assertFalse(
            any(f.rule == "personal-email" for f in scan("noreply@" + "company.com"))
        )


class SensitiveFilenameTests(unittest.TestCase):
    def test_ignores_public_env_templates(self) -> None:
        for path in (".env.example", ".env.example.tmpl", ".env.sample.tmpl"):
            findings = []
            secret_scan.check_filename(path, findings)
            self.assertFalse(findings, path)

    def test_still_detects_non_public_env_templates(self) -> None:
        for path in (".env.tmpl", ".env.production.tmpl", "id_rsa.tmpl"):
            findings = []
            secret_scan.check_filename(path, findings)
            self.assertTrue(any(f.rule == "sensitive-filename" for f in findings), path)


class WindowsUserPathTests(unittest.TestCase):
    def test_detects_single_and_escaped_backslashes(self) -> None:
        cases = (
            ("C:\\Users\\alice\\work", "C:\\Users\\*"),
            (r"C:\\Users\\alice\\work", r"C:\\Users\\*"),
        )
        for path, expected in cases:
            findings = [f for f in scan(path) if f.rule == "windows-user-path"]
            self.assertTrue(findings, path)
            self.assertNotIn("alice", findings[0].evidence)
            self.assertEqual(findings[0].evidence, expected)


class InternalIpTests(unittest.TestCase):
    def test_masks_ip_evidence(self) -> None:
        findings = [f for f in scan("10.20.30.40") if f.rule == "internal-ip"]

        self.assertTrue(findings)
        self.assertNotIn("10.20.30.40", findings[0].evidence)


class CliTests(unittest.TestCase):
    def run_main(self, args: list[str]) -> tuple[int, str]:
        stdout = io.StringIO()
        with (
            mock.patch.object(sys, "argv", ["secret_scan.py", *args]),
            redirect_stdout(stdout),
        ):
            code = secret_scan.main()
        return code, stdout.getvalue()

    def test_path_uses_targets_ignore_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            target = base / "target"
            outside = base / "outside"
            target.mkdir()
            outside.mkdir()
            (target / ".secretscanignore").write_text("ignored.txt\n", encoding="utf-8")
            (target / "ignored.txt").write_text(
                'password = "Abcd1234!"\n', encoding="utf-8"
            )
            (target / "clean.txt").write_text("clean\n", encoding="utf-8")

            with mock.patch.object(secret_scan.Path, "cwd", return_value=outside):
                code, output = self.run_main(["--path", str(target)])

        self.assertEqual(code, 0, output)
        self.assertNotIn("generic-credential", output)

    def test_all_skips_deleted_tracked_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with (
                mock.patch.object(secret_scan, "repo_root", return_value=root),
                mock.patch.object(
                    secret_scan, "tracked_targets", return_value=["deleted.txt"]
                ),
                mock.patch.object(
                    secret_scan, "load_ignore_patterns", return_value=([], root)
                ),
            ):
                code, output = self.run_main(["--all"])

        self.assertEqual(code, 0, output)
        self.assertIn("工作区已跟踪文件（0 个文件）", output)

    def test_all_uses_binary_extension_filter_case_insensitively(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            asset = root / "asset.PNG"
            asset.write_text('password = "Abcd1234!"\n', encoding="utf-8")
            with (
                mock.patch.object(secret_scan, "repo_root", return_value=root),
                mock.patch.object(
                    secret_scan, "tracked_targets", return_value=["asset.PNG"]
                ),
                mock.patch.object(
                    secret_scan, "load_ignore_patterns", return_value=([], root)
                ),
            ):
                code, output = self.run_main(["--all"])

            self.assertEqual(secret_scan.walk_paths(asset), [])

        self.assertEqual(code, 0, output)
        self.assertNotIn("generic-credential", output)


if __name__ == "__main__":
    unittest.main()
