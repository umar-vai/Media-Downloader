from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from download_rules import parse_sites, set_site, site_listed  # noqa: E402


class QuietDoneSitesTests(unittest.TestCase):
    def test_list_is_cleaned(self) -> None:
        self.assertEqual(parse_sites(" https://www.Example.com/x, b.org;b.org\nc.net "),
                         ["example.com", "b.org", "c.net"])

    def test_sub_sites_count(self) -> None:
        text = "youtube.com, files.example.org"
        self.assertTrue(site_listed("m.youtube.com", text))
        self.assertTrue(site_listed("www.youtube.com:443", text))
        self.assertFalse(site_listed("example.org", text))
        self.assertFalse(site_listed("", text))

    def test_add_and_remove(self) -> None:
        text = set_site("", "www.a.com", True)
        self.assertEqual(text, "a.com")
        self.assertEqual(set_site(text, "a.com", True), "a.com")
        text = set_site(text, "b.com", True)
        self.assertEqual(text, "a.com, b.com")
        self.assertEqual(set_site(text, "m.a.com", False), "b.com")


if __name__ == "__main__":
    unittest.main()
