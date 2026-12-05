#!/usr/bin/env python3
"""check_update.py 的小型单元测试：`python -m unittest` 直接运行。"""

import http.client
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import check_update  # noqa: E402


class LinkKindTests(unittest.TestCase):
    def test_plain_directory_is_not_a_link(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertIsNone(check_update.link_kind(Path(tmp)))
            self.assertEqual(check_update.find_links(Path(tmp)), [])

    @unittest.skipUnless(os.name == "nt", "Windows junction test")
    def test_windows_junction_is_detected(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "target"
            target.mkdir()
            link = Path(tmp) / "link"
            result = subprocess.run(
                ["cmd", "/c", "mklink", "/J", str(link), str(target)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(check_update.link_kind(link), "junction")
            self.assertEqual(check_update.find_links(link)[0]["kind"], "junction")


class FetchRemoteTests(unittest.TestCase):
    def test_http_exception_degrades_to_none(self):
        with mock.patch(
            "urllib.request.urlopen",
            side_effect=http.client.BadStatusLine("boom"),
        ):
            self.assertIsNone(
                check_update.fetch_remote("http://example.invalid/version.json", 0.1)
            )

    def test_timeout_degrades_to_none(self):
        with mock.patch("urllib.request.urlopen", side_effect=TimeoutError("timeout")):
            self.assertIsNone(
                check_update.fetch_remote("http://example.invalid/version.json", 0.1)
            )

    def test_version_is_parsed(self):
        class Response:
            def __enter__(self):
                return self

            def __exit__(self, *_args):
                return False

            def read(self, _limit=-1):
                return b'{"version":"1.2.3"}'

        with mock.patch("urllib.request.urlopen", return_value=Response()):
            self.assertEqual(
                check_update.fetch_remote("http://example.invalid/version.json", 0.1),
                "1.2.3",
            )


if __name__ == "__main__":
    unittest.main()
