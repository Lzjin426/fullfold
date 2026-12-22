"""perf_gate 阈值/跨平台容差/报告解析的纯 Python 自测。"""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

HARNESS_DIR = Path(__file__).resolve().parents[1]
if str(HARNESS_DIR) not in sys.path:
    sys.path.insert(0, str(HARNESS_DIR))

import perf_gate  # noqa: E402


class PerfGateTests(unittest.TestCase):
    def test_default_thresholds_file_loads(self):
        config = perf_gate.load_thresholds(HARNESS_DIR / "thresholds.json")
        self.assertIn("smoke", config["modes"])
        self.assertIn("full", config["modes"])
        self.assertIn("frame_interval_p95_ms", config["modes"]["smoke"])
        limits, env = perf_gate.effective_limits(config, "smoke", platform="win32", ci=False)
        self.assertGreater(limits["frame_interval_p95_ms"]["max"], 40)
        self.assertEqual(env["platform"], "win32")

    def test_ci_tolerance_makes_slow_ci_safe(self):
        config = perf_gate.load_thresholds(HARNESS_DIR / "thresholds.json")
        tight, _ = perf_gate.effective_limits(config, "smoke", platform="darwin", ci=False)
        loose, env = perf_gate.effective_limits(config, "smoke", platform="darwin", ci=True)
        self.assertGreater(loose["frame_interval_p95_ms"]["max"], tight["frame_interval_p95_ms"]["max"])
        metric = {"startup_warm_open_ms": 90, "filter_query_p95_ms": 500, "frame_interval_p95_ms": tight["frame_interval_p95_ms"]["max"] + 5}
        self.assertFalse(perf_gate.evaluate(metric, config, mode="smoke", platform="darwin", ci=False)["ok"])
        self.assertTrue(perf_gate.evaluate(metric, config, mode="smoke", platform="darwin", ci=True)["ok"])
        self.assertGreater(env["tolerance_pct"], 0)

    def test_override_tolerance_and_missing_required(self):
        config = perf_gate.load_thresholds(HARNESS_DIR / "thresholds.json")
        self.assertEqual(perf_gate.tolerance_pct(config, "darwin", override=0), 0)
        report = perf_gate.evaluate({"frame_interval_p95_ms": 20}, config, mode="smoke", platform="darwin")
        self.assertFalse(report["ok"])
        self.assertTrue(any("startup_warm_open_ms" in v for v in report["violations"]))
        self.assertIn("scroll_response_p95_ms", report["skipped"])

    def test_report_and_perf_metrics_extraction(self):
        harness_report = {
            "steps": [
                {"reply": {"bench": "scroll-mid", "since_last_ms": 55}},
                {"logs": ["FRAME_DT 12.5", "FRAME_DT 41.0", "BOOT first_frame 300ms"]},
            ]
        }
        metrics = perf_gate.metrics_from_harness_report(harness_report)
        self.assertEqual(metrics["frame_interval_p95_ms"], 41.0)
        self.assertEqual(metrics["scroll_response_p95_ms"], 55.0)
        self.assertEqual(metrics["boot_first_frame_ms"], 300.0)
        perf = perf_gate.metrics_from_perf_report(
            {
                "metrics": {
                    "open.warm_ms": {"value": 40},
                    "query.a.p95_ms": {"value": 80},
                    "query.b.p95_ms": {"value": 150.5},
                }
            }
        )
        self.assertEqual(perf["startup_warm_open_ms"], 40.0)
        self.assertEqual(perf["filter_query_p95_ms"], 150.5)
        self.assertEqual(perf_gate.merge_metrics(metrics, perf)["startup_warm_open_ms"], 40.0)

    def test_p95_and_frame_parser(self):
        self.assertEqual(perf_gate.p95(list(range(1, 21))), 19.0)
        self.assertIsNone(perf_gate.p95([]))
        parsed = perf_gate.parse_frame_dt("FRAME_DT 16.6\nnot a line\nFRAME_DT 33.3\nBOOT warm 88ms\n")
        self.assertEqual(parsed["frames"], [16.6, 33.3])
        self.assertEqual(parsed["boots"], {"warm": 88.0})

    def test_cli_self_test_exit_code(self):
        self.assertEqual(perf_gate.main(["--self-test"]), 0)
        with tempfile.TemporaryDirectory(prefix="fullfold-perf-test-") as tmp:
            report = Path(tmp) / "metrics.json"
            report.write_text(json.dumps({"metrics": {"open.warm_ms": {"value": 30}}}), encoding="utf-8")
            # 缺 required filter_query_p95_ms → 失败退出码 1；--platform win32 不改变缺测判定。
            self.assertEqual(perf_gate.main(["--perf-report", str(report), "--platform", "darwin"]), 1)
            report.write_text(
                json.dumps(
                    {
                        "metrics": {
                            "open.warm_ms": {"value": 30},
                            "query.a.p95_ms": {"value": 60},
                        }
                    }
                ),
                encoding="utf-8",
            )
            self.assertEqual(perf_gate.main(["--perf-report", str(report), "--platform", "darwin"]), 0)


if __name__ == "__main__":
    unittest.main()
