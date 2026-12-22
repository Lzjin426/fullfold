"""矩阵夹具、断言与编排器的纯 Python 自测（不启动 GUI、不触碰真实图库/网络）。"""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HARNESS_DIR = Path(__file__).resolve().parents[1]
ROOT = HARNESS_DIR.parents[1]
if str(HARNESS_DIR) not in sys.path:
    sys.path.insert(0, str(HARNESS_DIR))

import assertions  # noqa: E402
import fixtures  # noqa: E402
import matrix_lib  # noqa: E402
import perf_gate  # noqa: E402
import sample_states  # noqa: E402

spec = importlib.util.spec_from_file_location("fullfold_harness_matrix_test", HARNESS_DIR / "matrix.py")
matrix = importlib.util.module_from_spec(spec)
assert spec.loader is not None
sys.modules[spec.name] = matrix
spec.loader.exec_module(matrix)


class FixtureTests(unittest.TestCase):
    def test_small_library_generation_and_structure(self):
        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            lib = Path(tmp) / "lib"
            manifest = fixtures.generate_fixture_library(lib, small=True)
            self.assertEqual(
                manifest["totals"]["items"],
                len(manifest["gallery"]) + len(manifest["articles"]) + 2,
                "含 hero 与实况照片两张额外条目",
            )
            self.assertTrue(manifest["video_article"])
            self.assertTrue(manifest["live"]["id"])
            self.assertGreaterEqual(len(manifest["samples"]["xiaohongshu"]), 1)
            self.assertGreaterEqual(len(manifest["samples"]["wechat"]), 1)
            self.assertEqual(len(list(lib.rglob("item.json"))), manifest["totals"]["items"])
            meta = json.loads((lib / ".fullfold" / "library.json").read_text(encoding="utf-8"))
            self.assertEqual(meta["id"], "lib_matrix_fixture")
            article = manifest["articles"][0]
            item_path = next(lib.rglob(f"{article['id']}/item.json"))
            item = json.loads(item_path.read_text(encoding="utf-8"))
            self.assertEqual(len(item["inline_images"]), article["inline_count"])
            for inline in item["inline_images"]:
                self.assertTrue((item_path.parent / inline["path"]).is_file())
            # 同一种子生成结果确定（图片字节哈希一致）。
            second = fixtures.generate_fixture_library(Path(tmp) / "lib2", small=True)
            self.assertEqual(
                [g["bytes"] for g in manifest["gallery"]],
                [g["bytes"] for g in second["gallery"]],
            )

    def test_refuses_writing_inside_repo(self):
        with self.assertRaises(fixtures.FixtureError):
            fixtures.generate_fixture_library(ROOT / "tools/harness/should-not-exist", small=True)
        with self.assertRaises(fixtures.FixtureError):
            fixtures.generate_layout_fixtures(ROOT / "tools/harness/should-not-exist-layout")

    def test_blank_frame_detection_and_sequence(self):
        from PIL import Image

        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            tmp_path = Path(tmp)
            white = tmp_path / "white.png"
            black = tmp_path / "black.png"
            good = tmp_path / "good.png"
            Image.new("RGB", (64, 48), (255, 255, 255)).save(white)
            Image.new("RGB", (64, 48), (0, 0, 0)).save(black)
            Image.new("RGB", (64, 48), (220, 220, 220)).save(good)
            # 给 good 画一个图案，避免纯色。
            from PIL import ImageDraw

            im = Image.open(good)
            ImageDraw.Draw(im).rectangle((8, 8, 40, 30), fill=(20, 90, 200))
            im.save(good)
            self.assertTrue(fixtures.analyze_frame(white)["blank"])
            self.assertTrue(fixtures.analyze_frame(black)["blank"])
            self.assertFalse(fixtures.analyze_frame(good)["blank"])
            seq = fixtures.analyze_sequence([good, white, good])
            self.assertEqual(seq["blank_count"], 1)
            self.assertFalse(seq["ok"])
            self.assertTrue(fixtures.analyze_sequence([good, good])["ok"])
            diff = fixtures.diff_images(good, white)
            self.assertTrue(diff["ok"] and diff["changed_ratio"] > 0.5)
            self.assertFalse(fixtures.diff_images(good, black)["ok"] is True and diff["mean_abs_diff"] == 0)

    def test_layout_fixtures_generation(self):
        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            pairs = fixtures.generate_layout_fixtures(Path(tmp) / "layout")
            self.assertEqual(len(pairs), 2)
            for pair in pairs:
                original = Path(pair["original"]).read_text(encoding="utf-8")
                snapshot = Path(pair["snapshot"]).read_text(encoding="utf-8")
                self.assertIn("@media print", snapshot)
                self.assertNotIn("@media print", original)  # 原页使用 media=print 形式
                self.assertIn('media="print"', original)


class AssertionTests(unittest.TestCase):
    def test_focus_return_valid_and_injected(self):
        timeline, expectations = sample_states.focus_timeline()
        good = assertions.check_focus_return(timeline, expectations)
        self.assertFalse([f for f in good if f.status == "fail"], good)
        broken = json.loads(json.dumps(timeline, ensure_ascii=False))
        broken[-1]["state"]["matrix"]["focus"]["note_editor"]["text"] = ""
        bad = assertions.check_focus_return(broken, expectations)
        self.assertTrue(any(f.status == "fail" and "note-en" in f.id for f in bad))

    def test_video_interaction_valid_and_injected(self):
        timeline = sample_states.video_timeline()
        good = assertions.check_video_interaction(
            timeline, menu_label="menu", anno_expect={"anno-open": True, "anno-close": False}
        )
        self.assertFalse([f for f in good if f.status == "fail"], good)
        paused = json.loads(json.dumps(timeline, ensure_ascii=False))
        paused[2]["state"]["video_tasks"]["playback"]["playing"] = False
        bad = assertions.check_video_interaction(paused, menu_label="menu")
        self.assertTrue(any(f.status == "fail" for f in bad))
        reset = json.loads(json.dumps(timeline, ensure_ascii=False))
        reset[4]["state"]["video_tasks"]["playback"]["sec"] = 0.0
        bad_reset = assertions.check_video_interaction(reset)
        self.assertTrue(any(f.status == "fail" and ("归零" in f.detail or "回退" in f.detail) for f in bad_reset))

    def test_topbar_lock_valid_and_injected(self):
        states, labels = sample_states.panel_states()
        good = assertions.check_topbar_lock(states, labels=labels)
        self.assertFalse([f for f in good if f.status == "fail"], good)
        drifted = json.loads(json.dumps(states, ensure_ascii=False))
        drifted[4]["rects"]["reader_tools"]["rp:annotations"][1] += 0.5
        bad = assertions.check_topbar_lock(drifted, labels=labels)
        self.assertTrue(any(f.status == "fail" and "0.50px" in f.detail for f in bad))

    def test_cache_and_scroll_contracts(self):
        before, after = sample_states.cache_baseline_final()
        self.assertFalse([f for f in assertions.check_cache_no_protected_evictions(before, after) if f.status == "fail"])
        after["matrix"]["cache"]["reader"]["protected_evictions_total"] = 2
        bad = assertions.check_cache_no_protected_evictions(before, after)
        self.assertTrue(any(f.status == "fail" and "reader" in f.id for f in bad))

        base, frames = sample_states.scroll_before_after()
        self.assertFalse([f for f in assertions.check_scroll_restore(base, frames) if f.status == "fail"])
        frames[0]["state"]["matrix"]["scroll"]["list_top"] = 0.0
        bad_scroll = assertions.check_scroll_restore(base, frames)
        self.assertTrue(any(f.status == "fail" and "闪回" in f.detail for f in bad_scroll))

    def test_geometry_scenes_pass_and_injected_failures(self):
        for combo in matrix.catalog.geometry_combos():
            for scene in matrix.catalog.GEOMETRY_SCENES:
                state = sample_states.scene_state(scene["id"], width=float(combo["width"]), theme=combo["theme"])
                state["viewport"] = {"w": float(combo["width"]), "h": 900.0}
                if scene["id"] == "annotation-panel":
                    state["rects"]["reader_anno_drawer"] = state["rects"]["reader_anno_panel"]
                findings = assertions.check_geometry_scene(state, scene)
                failures = [f for f in findings if f.status == "fail"]
                self.assertFalse(failures, f"{combo['id']}/{scene['id']}: {failures}")
        gallery = next(s for s in matrix.catalog.GEOMETRY_SCENES if s["id"] == "gallery")
        state = sample_states.scene_state("gallery", width=1040.0)
        state["viewport"] = {"w": 1040.0, "h": 900.0}
        state["rects"]["sidebar_collapse_btn"][0] = 100.0
        self.assertTrue(any(f.status == "fail" for f in assertions.check_geometry_scene(state, gallery)))

    def test_layout_metrics_valid_and_print_leak(self):
        original, snapshot = sample_states.layout_metrics_pair()
        self.assertFalse([f for f in assertions.check_layout_metrics(original, snapshot) if f.status == "fail"])
        leaked = json.loads(json.dumps(snapshot))
        leaked["screen"]["mainWidth"] = 640.0
        leaked["screen"]["bodyWidth"] = 640.0
        bad = assertions.check_layout_metrics(original, leaked)
        self.assertTrue(any(f.status == "fail" and "print" in f.id for f in bad))

    def test_theme_luma(self):
        from PIL import Image, ImageDraw

        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            light = Path(tmp) / "light.png"
            dark = Path(tmp) / "dark.png"
            for path, bg, fg in ((light, (245, 246, 248), (30, 30, 30)), (dark, (20, 22, 26), (225, 225, 225))):
                image = Image.new("RGB", (120, 80), bg)
                ImageDraw.Draw(image).rectangle((10, 10, 100, 60), fill=fg)
                image.save(path)
            ok = assertions.check_theme_luma(str(light), str(dark))
            self.assertFalse([f for f in ok if f.status == "fail"])
            same = assertions.check_theme_luma(str(light), str(light))
            self.assertTrue(any(f.status == "fail" for f in same))


class LibAndCliTests(unittest.TestCase):
    def test_out_dir_must_be_outside_repo(self):
        self.assertFalse(matrix_lib.is_inside_repo(Path(tempfile.gettempdir())))
        with self.assertRaises(matrix_lib.MatrixError):
            matrix_lib.safe_out_dir(ROOT / "tools/harness/out-should-fail")
        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            self.assertEqual(matrix_lib.safe_out_dir(Path(tmp)), Path(tmp).resolve())

    def test_isolated_env_redirects_and_preserves_toolchain(self):
        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            work = Path(tmp) / "work"
            env = matrix_lib.isolated_child_env(
                work,
                base={
                    "HOME": "REAL_HOME_SENTINEL",
                    "APPDATA": "REAL_APPDATA_SENTINEL",
                    "FULLFOLD_DEMO_LIB": "REAL_LIBRARY_SENTINEL",
                    "FULLFOLD_PERF": "1",
                    "FULLFOLD_QUIET_CLI": "/opt/quiet",
                    "PATH": "/usr/bin",
                },
            )
            matrix_lib.assert_isolated_env(env, work)
            self.assertEqual(env["FULLFOLD_QUIET_CLI"], "off")
            self.assertEqual(env["FULLFOLD_OBSIDIAN_CLI"], "off")
            self.assertNotIn("FULLFOLD_DEMO_LIB", env)
            self.assertNotIn("FULLFOLD_PERF", env)
            self.assertEqual(env["PATH"], "/usr/bin")
            self.assertTrue(Path(env["HOME"]).resolve().is_relative_to(work.resolve()))
            self.assertTrue(env.get("CARGO_HOME"))
            bad = dict(env, HOME=str(Path(tmp) / "outside"))
            with self.assertRaises(matrix_lib.MatrixError):
                matrix_lib.assert_isolated_env(bad, work)

    def test_report_render_marks_skipped_explicitly(self):
        result = matrix_lib.MatrixResult("matrix1", "测试矩阵", "desc")
        result.add(matrix_lib.skip("m1.gui", "真机场景", "需要 macOS 夜间闭环"))
        summary = {"generated_at": "now", "meta": {"capabilities": {}}, "overall": {"pass": 0, "fail": 0, "skip": 1, "checks_pass": 0, "checks_fail": 0, "checks_skip": 1}, "matrices": [result.to_dict()]}
        markdown = matrix_lib.render_markdown(summary)
        self.assertIn("跳过", markdown)
        self.assertIn("需要 macOS 夜间闭环", markdown)
        self.assertEqual(result.status, "skip")

    def test_matrix_cli_runs_offline_contract_and_reports_skips(self):
        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            out = Path(tmp) / "out"
            proc = subprocess.run(
                [
                    sys.executable,
                    str(HARNESS_DIR / "matrix.py"),
                    "--matrix",
                    "1",
                    "--out",
                    str(out),
                ],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                cwd=str(ROOT),
                timeout=90,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            report = json.loads((out / "matrix-report.json").read_text(encoding="utf-8"))
            self.assertEqual(report["matrices"][0]["id"], "matrix1")
            statuses = {c["id"]: c["status"] for c in report["matrices"][0]["checks"]}
            self.assertEqual(statuses["m1.assertion-contracts"], "pass")
            self.assertEqual(statuses["m1.gui-focus"], "skip")
            self.assertTrue((out / "matrix-report.md").is_file())
            # --strict 下 skipped 必须判失败（不假绿）
            proc_strict = subprocess.run(
                [
                    sys.executable,
                    str(HARNESS_DIR / "matrix.py"),
                    "--matrix",
                    "1",
                    "--strict",
                    "--out",
                    str(out / "strict"),
                ],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                cwd=str(ROOT),
                timeout=90,
                check=False,
            )
            self.assertEqual(proc_strict.returncode, 1)

    def test_matrix_cli_rejects_out_inside_repo(self):
        proc = subprocess.run(
            [
                sys.executable,
                str(HARNESS_DIR / "matrix.py"),
                "--matrix",
                "1",
                "--out",
                str(ROOT / "tools/harness/must-not-create"),
            ],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            cwd=str(ROOT),
            timeout=60,
            check=False,
        )
        self.assertEqual(proc.returncode, 2)
        self.assertIn("仓库外", proc.stderr)

    def test_all_core_scenarios_parse_and_cover_matrices(self):
        names = [item["scenario"] for item in matrix.catalog.CORE_REGRESSIONS]
        check = matrix._scenario_parse_check(names)
        self.assertEqual(check.status, "pass", check.detail)
        self.assertEqual({c["id"] for c in matrix.catalog.CORE_REGRESSIONS}, {
            "core-01-focus-return",
            "core-02-video-interaction",
            "core-03-cache-flicker",
            "core-04-geometry-theme",
            "core-05-real-site-snapshot",
            "core-06-faults-legacy-upgrade",
        })
        covered = {m for item in matrix.catalog.CORE_REGRESSIONS for m in item["covers"]}
        self.assertEqual(covered, {"matrix1", "matrix2", "matrix3", "matrix4", "matrix5"})

    def _perf_ctx(self, *, perf_report=None, report=None, ci_safe=False):
        from types import SimpleNamespace

        args = SimpleNamespace(
            perf_report=perf_report,
            report=report,
            perf_mode="smoke",
            ci_safe=ci_safe,
        )
        caps = SimpleNamespace(platform="darwin")
        ctx = SimpleNamespace(args=args, caps=caps, work_dir=Path(tempfile.gettempdir()))
        return ctx

    def test_perf_explicit_report_errors_fail_and_unset_is_optional_skip(self):
        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            tmp_path = Path(tmp)
            # 1) 未传任何报告：仅 informational skip（不得假绿 required 缺测失败，也不能计为通过）
            unset = matrix.run_perf(self._perf_ctx())
            metrics = next(c for c in unset.checks if c.id == "perf.metrics")
            self.assertEqual(metrics.status, "skip")
            self.assertEqual(metrics.required_skips, 0)
            self.assertEqual(metrics.optional_skips, 1)
            self.assertFalse(unset.required_failed)
            # 2) 显式缺失 --perf-report：直接 fail
            missing = matrix.run_perf(self._perf_ctx(perf_report=str(tmp_path / "missing.json")))
            self.assertTrue(any(c.status == "fail" for c in missing.checks))
            # 3) 显式非法 JSON：fail 而不是 skip
            bad_json = tmp_path / "bad.json"
            bad_json.write_text("{not json", encoding="utf-8")
            bad = matrix.run_perf(self._perf_ctx(perf_report=str(bad_json)))
            self.assertTrue(any(c.status == "fail" for c in bad.checks))
            # 4) 显式 perf 报告缺必需指标：fail
            partial = tmp_path / "partial.json"
            partial.write_text(json.dumps({"metrics": {"open.warm_ms": {"value": 30}}}), encoding="utf-8")
            partial_res = matrix.run_perf(self._perf_ctx(perf_report=str(partial)))
            self.assertTrue(any(c.status == "fail" for c in partial_res.checks))
            # 5) 显式 --report 缺失：fail
            missing_report = matrix.run_perf(self._perf_ctx(report=str(tmp_path / "missing-report.json")))
            self.assertTrue(any(c.status == "fail" for c in missing_report.checks))
            # 6) 显式 --report 空 metrics：evaluate 必需缺测 -> fail
            empty_report = tmp_path / "empty-report.json"
            empty_report.write_text(json.dumps({"metrics": {}}), encoding="utf-8")
            empty_res = matrix.run_perf(self._perf_ctx(report=str(empty_report)))
            self.assertTrue(any(c.status == "fail" for c in empty_res.checks))
            # 7) 显式 --report 含必需指标正例 -> pass
            good_report = tmp_path / "good-report.json"
            good_report.write_text(
                json.dumps({"metrics": {"startup_warm_open_ms": 30, "filter_query_p95_ms": 60}}),
                encoding="utf-8",
            )
            good = matrix.run_perf(self._perf_ctx(report=str(good_report)))
            metrics_good = next(c for c in good.checks if c.id == "perf.metrics")
            self.assertEqual(metrics_good.status, "partial", metrics_good.detail)
            self.assertEqual(metrics_good.required_skips, 0)
            self.assertGreater(metrics_good.optional_skips, 0)
            self.assertFalse(any(f.status == "fail" for f in metrics_good.findings))

    def test_write_report_creates_missing_parent_dirs(self):
        with tempfile.TemporaryDirectory(prefix="fullfold-matrix-test-") as tmp:
            result = matrix_lib.MatrixResult("matrix1", "测试矩阵", "desc")
            result.add(matrix_lib.CheckResult("c1", "检查", "pass", 1, "ok"))
            out_dir = Path(tmp) / "a" / "b" / "report"
            summary = matrix_lib.write_report(
                out_dir,
                [result],
                {"argv": [], "capabilities": {}},
            )
            self.assertTrue((out_dir / "matrix-report.json").is_file())
            self.assertTrue((out_dir / "matrix-report.md").is_file())
            self.assertEqual(summary["overall"]["status"], "pass")

    def test_optional_skip_partial_is_not_required_failure(self):
        result = matrix_lib.MatrixResult("matrix3", "几何矩阵", "desc")
        optional = matrix_lib.finding("icloud", "iCloud 详情", None, "需 macOS 授权", optional=True)
        result.add(matrix._findings_check("real", "真机", [matrix_lib.finding("ok", "通过", True), optional]))
        self.assertEqual(result.status, "partial")
        self.assertFalse(result.required_failed)
        required = matrix_lib.finding("gui", "真机缺失", None, "未运行 --gui")
        required_result = matrix_lib.MatrixResult("matrix1", "矩阵1", "desc")
        required_result.add(matrix._findings_check("real", "真机", [required]))
        self.assertEqual(required_result.status, "skip")
        self.assertTrue(required_result.required_failed)

    def test_perf_gate_self_test(self):
        self.assertEqual(perf_gate.self_test(), 0)

    def test_matrix_contract_registry_and_real_gates_are_distinct(self):
        # 契约自测检查必须标记为 contract/fixture，真机检查标记为 real；不把契约通过混作真机通过。
        c = matrix._matrix1_contracts()
        self.assertEqual(c.kind, "contract")
        r = matrix._matrix4_registry_check(
            type(
                "Ctx",
                (),
                {"args": type("A", (), {"small_fixtures": True})(), "caps": None, "work_dir": Path(tempfile.gettempdir())},
            )()
        )
        self.assertEqual(r.kind, "fixture")
        self.assertEqual(r.status, "pass", r.detail)


if __name__ == "__main__":
    unittest.main()
