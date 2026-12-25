#!/usr/bin/env python3
"""Exercise the real translation checker with small, isolated catalog and source fixtures."""

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class TranslationChecks(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        scripts = self.root / "scripts"
        scripts.mkdir()
        for name in ("check-i18n.py", "i18n_source_scan.py"):
            shutil.copyfile(Path(__file__).with_name(name), scripts / name)
        (scripts / "i18n-literal-allowlist.json").write_text("[]")
        catalogs = self.root / "core/src/i18n"
        catalogs.mkdir(parents=True)
        self.english = catalogs / "en.json"
        self.english.write_text(
            json.dumps({"common.cancel": "Cancel", "share.pin": "PIN: {0}"})
        )
        (catalogs / "zh_cn.json").write_text(
            json.dumps({"common.cancel": "取消", "share.pin": "密码：{0}"})
        )

    def check(self, expected=None):
        result = subprocess.run(
            [sys.executable, "-X", "utf8", "scripts/check-i18n.py"],
            cwd=self.root,
            capture_output=True,
            encoding="utf-8",
            check=False,
        )
        self.assertEqual(result.returncode, 1 if expected else 0, result.stderr)
        if expected:
            self.assertIn(expected, result.stderr)

    def test_catalog_diagnostics(self):
        for raw, diagnostic in (
            ('{"share.pin":"PIN: {0}"}', "Catalog keys differ"),
            (
                '{"common.cancel":"Cancel","share.pin":"PIN: {1}"}',
                "Placeholder mismatch share.pin",
            ),
            (
                '{"common.cancel":"Cancel","common.cancel":"Stop","share.pin":"PIN: {0}"}',
                "duplicate keys",
            ),
        ):
            with self.subTest(diagnostic=diagnostic):
                self.english.write_text(raw)
                self.check(diagnostic)

    def test_ui_diagnostics(self):
        for path, source, diagnostic in (
            (
                "ios/Reader/Sample.swift",
                'Text("Untranslated button")',
                "hardcoded UI label",
            ),
            (
                "android/app/src/main/java/Sample.kt",
                'Text("漏译按钮")',
                "untranslated literal",
            ),
            (
                "ios/Reader/Sample.swift",
                'Text(L("common.missing"))',
                "missing common.missing",
            ),
            (
                "desktop/src/sample.rs",
                'i18n.t(if flag { "common.cancel" } else { "common.missing" })',
                "missing common.missing",
            ),
        ):
            with self.subTest(source=source):
                sample = self.root / path
                sample.parent.mkdir(parents=True, exist_ok=True)
                sample.write_text(source, encoding="utf-8")
                self.check(f"{path}:1: {diagnostic}")
                sample.unlink()

    def test_rust_helpers_and_test_modules_do_not_hide_later_ui(self):
        sample = self.root / "desktop/src/reader.rs"
        sample.parent.mkdir(parents=True)
        sample.write_text(
            "#[cfg(test)]\nuse std::collections::BTreeSet;\n"
            '#[cfg(test)]\n#[cfg(target_os = "macos")]\nmod checks {\n'
            '    fn sample() { ui.label("Test fixture"); }\n}\n'
            "#[cfg(test)]\nmod empty {}\n"
            'fn render() {\n    ui.label("漏译按钮");\n}\n',
            encoding="utf-8",
        )
        self.check("desktop/src/reader.rs:11: untranslated literal")
        translated = sample.read_text(encoding="utf-8").replace(
            '"漏译按钮"', 'i18n.t("common.cancel")'
        )
        sample.write_text(translated, encoding="utf-8")
        self.check()

    def test_valid_labels_and_comments(self):
        sample = self.root / "ios/Reader/Sample.swift"
        sample.parent.mkdir(parents=True)
        sample.write_text('Text(L("common.cancel")) // Text("Comment")')
        self.check()


if __name__ == "__main__":
    unittest.main()
