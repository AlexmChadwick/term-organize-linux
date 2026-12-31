"""Check the notices shipped in both Linux packages after regeneration."""

import re
import unittest
from pathlib import Path


class CrateNotices(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        path = Path(__file__).resolve().parents[1] / "THIRD-PARTY-LICENSES.txt"
        index, texts = path.read_text(encoding="utf-8").split("\nLicense texts (")
        cls.entries = [block for block in index.split("\n\n") if "\nLicense: " in block]
        parts = re.split(r"---- Text (\d+) ----\n\n", texts)
        cls.texts = dict(zip(parts[1::2], parts[2::2]))

    def entry(self, crate):
        return next(block for block in self.entries if block.startswith(crate + " "))

    def test_glib_macro_copyright(self):
        self.assertIn("Copyright (c) 2020 Igor Aleksanov", self.entry("glib"))

    def test_icu_provider_hash_copyright(self):
        self.assertIn("Copyright 2015 The Rust Project Developers.", self.entry("icu_provider"))

    def test_icu_provider_hash_license_texts(self):
        entry = self.entry("icu_provider")
        self.assertIn("License: Unicode-3.0\n", entry)
        match = re.search(
            r"fxhash_32.*rust-lang/rustc-hash.*Apache-2.0 OR MIT "
            r"\(Apache-2.0: text (\d+), MIT: text (\d+)\)", entry,
        )
        self.assertIsNotNone(match, entry)
        self.assertRegex(self.texts[match[1]], r"Apache License\s+Version 2\.0")
        self.assertIn("Permission is hereby granted, free of charge", self.texts[match[2]])

    def test_icu_copyright_in_each_summary(self):
        notice = "ICU 1.8.1 to ICU 57.1 © 1995-2016 International Business Machines Corporation and others."
        entries = [block for block in self.entries if "\nLicense: Unicode-3.0\n" in block]
        self.assertTrue(entries)
        for entry in entries:
            self.assertIn(notice, entry.split("License files:")[0])


if __name__ == "__main__":
    unittest.main()
