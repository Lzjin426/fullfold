"""tools/harness/run.py 的纯 Python 自测（不启动 GUI、不触碰真实图库）。"""

from __future__ import annotations

import importlib.util
import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HARNESS_DIR = Path(__file__).resolve().parents[1]
RUN_PY = HARNESS_DIR / "run.py"
ROOT = HARNESS_DIR.parents[1]

spec = importlib.util.spec_from_file_location("fullfold_harness_run", RUN_PY)
harness = importlib.util.module_from_spec(spec)
assert spec.loader is not None
sys.modules[spec.name] = harness
spec.loader.exec_module(harness)


def driver_tokenize(text: str) -> list[str]:
    """与 gpui-kit driver `command.rs::tokenize` 等价的参考实现。"""
    tokens: list[str] = []
    current: list[str] = []
    in_token = False
    chars = iter(text)
    for c in chars:
        if c == '"':
            in_token = True
            for d in chars:
                if d == '"':
                    break
                if d == "\\":
                    esc = next(chars, None)
                    if esc is None:
                        raise ValueError("unterminated quote")
                    current.append("\n" if esc == "n" else "\t" if esc == "t" else esc)
                else:
                    current.append(d)
            else:
                raise ValueError("unterminated quote")
        elif c == "'":
            in_token = True
            for d in chars:
                if d == "'":
                    break
                current.append(d)
            else:
                raise ValueError("unterminated quote")
        elif c.isspace():
            if in_token:
                tokens.append("".join(current))
                current = []
                in_token = False
        else:
            in_token = True
            current.append(c)
    if in_token:
        tokens.append("".join(current))
    return tokens


def parse_screenshot_path(line: str) -> str:
    """按 driver `parse_line` + `screenshot` 分支解析协议行，返回截图路径。"""
    line = line.strip()
    name, _, rest = line.partition(" ")
    if name != "screenshot" or not rest.strip():
        raise AssertionError(f"not a screenshot line: {line!r}")
    tokens = driver_tokenize(rest.lstrip())
    if len(tokens) != 1:
        raise AssertionError(f"screenshot expects one token, got {tokens!r}")
    if not tokens[0].lower().endswith(".png"):
        raise AssertionError(f"screenshot writes PNG, got {tokens[0]!r}")
    return tokens[0]


class PlanParsingTests(unittest.TestCase):
    def test_comments_blank_lines_and_order(self):
        steps = harness.parse_plan(
            "\n# comment\n  windows  \nresize 1080 800\n\nwait 250\nquit\n"
        )
        self.assertEqual([s.op for s in steps], ["windows", "resize", "wait", "quit"])
        self.assertEqual(steps[1].driver, "resize 1080 800")
        self.assertEqual(steps[2].line_no, 6)
        self.assertTrue(steps[3].quit)

    def test_resize_and_appearance_validation(self):
        for bad in ("resize 1080", "resize 0 800", "resize a b", "appearance blue", "resize 1 2 3"):
            with self.assertRaises(harness.PlanError):
                harness.parse_plan(bad)
        steps = harness.parse_plan("resize 1080.5 800\nappearance dark\nforeground off")
        self.assertEqual(steps[0].driver, "resize 1080.5 800")
        self.assertEqual(steps[1].driver, "appearance dark")
        self.assertEqual(steps[2].driver, "foreground off")

    def test_click_coordinates_and_selector(self):
        steps = harness.parse_plan('click 120 240 right\nclick id:save\nclick label:"Save as" mods=cmd')
        self.assertEqual(steps[0].driver, "click 120 240 right")
        self.assertEqual(steps[1].driver, "click id:save")
        self.assertEqual(steps[2].driver, 'click label:"Save as" mods=cmd')
        with self.assertRaises(harness.PlanError):
            harness.parse_plan("click")
        with self.assertRaises(harness.PlanError):
            harness.parse_plan("click nowhere")

    def test_wheel_forms(self):
        steps = harness.parse_plan("wheel 0 -360\nwheel 10 20 at 300 400\nwheel -5 0 at role:button")
        self.assertEqual(steps[0].wheel, (0.0, -360.0, None))
        self.assertEqual(steps[1].wheel, (10.0, 20.0, "300 400"))
        self.assertEqual(steps[2].wheel, (-5.0, 0.0, "role:button"))
        for bad in ("wheel 10", "wheel 1 a", "wheel 1 2 3 4", "wheel 1 2 at"):
            with self.assertRaises(harness.PlanError):
                harness.parse_plan(bad)

    def test_shot_names_and_traversal_rejected(self):
        steps = harness.parse_plan("shot\nshot after.png\nshot third")
        self.assertEqual([s.shot_name for s in steps], ["shot-01.png", "after.png", "third.png"])
        for bad in ("shot ../escape", "shot a/b.png", "shot one two"):
            with self.assertRaises(harness.PlanError):
                harness.parse_plan(bad)

    def test_type_key_bench_pointers_quit(self):
        steps = harness.parse_plan(
            'type hello world\nkey enter\nkey secondary-a\nbench load\npointers before\nquit'
        )
        self.assertEqual(steps[0].driver, "type hello world")
        self.assertEqual(steps[1].driver, "key enter")
        self.assertEqual(steps[2].driver, "key secondary-a")
        self.assertEqual(steps[3].op, "bench")
        self.assertEqual(steps[3].label, "load")
        self.assertEqual(steps[4].op, "pointers")
        self.assertEqual(steps[4].label, "before")
        self.assertTrue(steps[5].quit)
        with self.assertRaises(harness.PlanError):
            harness.parse_plan("type")
        with self.assertRaises(harness.PlanError):
            harness.parse_plan("key")

    def test_unknown_command_reports_line(self):
        with self.assertRaises(harness.PlanError) as ctx:
            harness.parse_plan("windows\nnope 1\n")
        self.assertIn("第 2 行", str(ctx.exception))

    def test_expand_plan_shot_and_wheel(self):
        out = Path("/tmp/fullfold-out")
        steps = harness.parse_plan("shot first\nwheel 0 -200\npointers label\nbench perf\nquit")
        expanded = harness.expand_plan(steps, out)
        self.assertEqual(expanded[0]["path"], str(out / "first.png"))
        self.assertEqual(expanded[0]["driver"], f"screenshot {out / 'first.png'}")
        self.assertEqual(expanded[1]["driver"], "scroll <last-pointer> 0 -200 pixel")
        self.assertIsNone(expanded[2]["driver"])
        self.assertEqual(expanded[2]["label"], "label")
        self.assertEqual(expanded[4]["driver"], "quit")

    def test_driver_tokenizer_reference_matches_gpui_kit(self):
        # 对照 gpui-kit-1.0.0/src/driver/command.rs 内 tokenize 单测。
        self.assertEqual(
            driver_tokenize(r'''label:"Save as" role:button 'a b' "x\"y\\z" '''),
            ["label:Save as", "role:button", "a b", 'x"y\\z'],
        )
        self.assertEqual(driver_tokenize('""'), [""])
        self.assertEqual(driver_tokenize(r'"a\nb\tc"'), ["a\nb\tc"])

    def test_encode_driver_token_roundtrip_special_paths(self):
        cases = [
            "out dir/a.png",
            "C:/Users/alice smith/AppData/Local/Temp/out dir/shot-01.png",
            "C:\\Users\\alice smith\\out dir\\shot-01.png",
            "a'b.png",
            'a"b.png',
            "a\\b.png",
            "中文 目录/图 1.png",
            "dir/back\\slash \"q\" 's' 中.png",
            " leading-space/a.png",
            "trail space /a.png",
        ]
        for case in cases:
            with self.subTest(case=case):
                encoded = harness.encode_driver_token(case)
                self.assertNotIn("\n", encoded)
                self.assertEqual(driver_tokenize(encoded), [case])
                self.assertEqual(parse_screenshot_path("screenshot " + encoded), case)
        for bare in ("plain/a.png", "dir/shot-01.png", "C:\\work\\out\\a.png"):
            self.assertEqual(harness.encode_driver_token(bare), bare)
        with self.assertRaises(harness.HarnessError):
            harness.encode_driver_token("")
        for bad in ("a\nb.png", "a\rb.png", "a\tb.png", "a\x01b.png", "a\x7fb.png"):
            with self.assertRaises(harness.HarnessError) as ctx:
                harness.encode_driver_token(bad)
            self.assertIn("控制字符", str(ctx.exception))

    def test_expand_plan_quotes_shot_path_with_spaces_quotes_chinese(self):
        for out in (
            Path("C:/Users/alice smith/AppData/Local/Temp/out dir"),
            Path("D:/证据 'a' \"b\" 目录"),
            Path("E:/back\\slash dir"),
        ):
            with self.subTest(out=str(out)):
                steps = harness.parse_plan("shot shot-1\nshot")
                expanded = harness.expand_plan(steps, out)
                for entry, name in zip(expanded, ("shot-1.png", "shot-02.png")):
                    expected_path = str(out / name)
                    self.assertEqual(entry["path"], expected_path)
                    self.assertEqual(entry["driver"].split(None, 1)[0], "screenshot")
                    self.assertEqual(parse_screenshot_path(entry["driver"]), expected_path)

    def test_shot_path_control_chars_rejected_in_plan_and_before_launch(self):
        steps = harness.parse_plan("shot\nquit")
        for bad in ("\n", "\r", "\x01", "\x7f"):
            out = Path("out" + bad + "dir")
            with self.assertRaises(harness.HarnessError) as ctx:
                harness.expand_plan(steps, out)
            self.assertIn("截图路径", str(ctx.exception))
        with tempfile.TemporaryDirectory() as tmp:
            proc = subprocess.run(
                [sys.executable, str(RUN_PY), "--plan",
                 str(harness.SCENARIOS_DIR / "smoke.txt"), "--out", str(Path(tmp) / "bad\nout")],
                capture_output=True, text=True, encoding="utf-8", errors="replace",
                cwd=str(ROOT), timeout=30, check=False,
            )
            self.assertEqual(proc.returncode, 2)
            self.assertIn("控制字符", proc.stderr)
            # 真实运行路径在启动前（find_binary/mkdir/驱动前）就拒绝。
            proc = subprocess.run(
                [sys.executable, str(RUN_PY), "--scenario",
                 str(harness.SCENARIOS_DIR / "smoke.txt"), "--allow-focus-steal",
                 "--binary", str(Path(tmp) / "missing-binary"),
                 "--out", str(Path(tmp) / "bad\nout")],
                capture_output=True, text=True, encoding="utf-8", errors="replace",
                cwd=str(ROOT), timeout=30, check=False,
            )
            self.assertEqual(proc.returncode, 2)
            self.assertIn("控制字符", proc.stderr)
            self.assertFalse((Path(tmp) / "bad\nout").exists())


class IsolationTests(unittest.TestCase):
    def test_isolated_env_redirects_all_paths_and_strips_inherited(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp) / "work"
            work.mkdir()
            lib = harness.prepare_library(work, "minimal", None)
            base = {
                "APPDATA": "REAL_APPDATA_SENTINEL",
                "LOCALAPPDATA": "REAL_LOCALAPPDATA_SENTINEL",
                "HOME": "REAL_HOME_SENTINEL",
                "USERPROFILE": "REAL_HOME_SENTINEL",
                "FULLFOLD_PERF": "1",
                "FULLFOLD_DEMO_LIB": "REAL_LIBRARY_SENTINEL",
                "FULLFOLD_DEVTOOLS": "space=gallery",
                "FULLFOLD_QUIET_CLI": "/opt/quiet",
                "FULLFOLD_OBSIDIAN_CLI": "/opt/obsidian",
                "FULLFOLD_STAGE_DIR": "REAL_STAGE_SENTINEL",
                "FULLFOLD_APPLE_SYNTHETIC_DIR": "REAL_SYNTHETIC_SENTINEL",
                "FULLFOLD_ENGINES_DIR": "REAL_ENGINES_SENTINEL",
                "FULLFOLD_FEEDBACK_ENDPOINT": "https://sentinel.invalid/feedback",
                "FULLFOLD_WEBVIEW_LOG": "REAL_WEBVIEW_LOG_SENTINEL",
                "GPUI_KIT_DRIVER": "socket:/tmp/x.sock",
                "GPUI_KIT_DRIVER_FOREGROUND": "1",
                "PATH": "/usr/bin",
            }
            env = harness.isolated_env(work, lib, base_env=base, devtools="space=gallery;open=first")
            harness.assert_isolated_env(env, work)
            self.assertEqual(env["GPUI_KIT_DRIVER"], "stdin")
            self.assertEqual(env["FULLFOLD_DEMO_LIB"], str(lib))
            self.assertEqual(env["FULLFOLD_DEVTOOLS"], "space=gallery;open=first")
            self.assertEqual(env["FULLFOLD_QUIET_CLI"], "off")
            self.assertEqual(env["FULLFOLD_OBSIDIAN_CLI"], "off")
            for key in ("FULLFOLD_PERF", "FULLFOLD_STAGE_DIR", "FULLFOLD_APPLE_SYNTHETIC_DIR",
                        "FULLFOLD_ENGINES_DIR", "FULLFOLD_FEEDBACK_ENDPOINT",
                        "FULLFOLD_WEBVIEW_LOG", "GPUI_KIT_DRIVER_FOREGROUND"):
                self.assertNotIn(key, env)
            for key in ("FULLFOLD_QUIET_CLI", "FULLFOLD_OBSIDIAN_CLI", "FULLFOLD_STAGE_DIR",
                        "FULLFOLD_APPLE_SYNTHETIC_DIR", "FULLFOLD_ENGINES_DIR",
                        "FULLFOLD_FEEDBACK_ENDPOINT", "FULLFOLD_WEBVIEW_LOG"):
                self.assertIn(key, harness.STRIPPED_ENV_KEYS)
            self.assertTrue(Path(env["APPDATA"]).is_dir())
            self.assertTrue(Path(env["LOCALAPPDATA"]).is_dir())
            self.assertTrue(Path(env["HOME"]).is_dir())
            self.assertEqual(env["PATH"], "/usr/bin")

    def test_assert_isolated_env_rejects_escape_perf_and_external_clis(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp) / "work"
            lib = harness.prepare_library(work, "minimal", None)
            env = harness.isolated_env(work, lib, base_env={})
            bad = dict(env, APPDATA=str(Path(tmp) / "outside"))
            with self.assertRaises(harness.HarnessError):
                harness.assert_isolated_env(bad, work)
            for key, value in (
                ("FULLFOLD_PERF", "1"),
                ("FULLFOLD_STAGE_DIR", str(work)),
                ("FULLFOLD_APPLE_SYNTHETIC_DIR", str(work)),
                ("FULLFOLD_ENGINES_DIR", str(work)),
                ("FULLFOLD_FEEDBACK_ENDPOINT", "https://example.invalid"),
                ("FULLFOLD_WEBVIEW_LOG", "1"),
            ):
                with self.assertRaises(harness.HarnessError):
                    harness.assert_isolated_env(dict(env, **{key: value}), work)
            for key in ("FULLFOLD_QUIET_CLI", "FULLFOLD_OBSIDIAN_CLI"):
                with self.assertRaises(harness.HarnessError):
                    harness.assert_isolated_env(dict(env, **{key: "/opt/cli"}), work)
                missing = dict(env)
                missing.pop(key)
                with self.assertRaises(harness.HarnessError):
                    harness.assert_isolated_env(missing, work)

    def test_minimal_library_is_valid_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp) / "work"
            work.mkdir()
            lib = harness.prepare_library(work, "minimal", None)
            meta = json.loads((lib / ".fullfold" / "library.json").read_text(encoding="utf-8"))
            self.assertEqual(meta["schema_version"], 1)
            self.assertEqual(meta["folders"], [])
            self.assertTrue(meta["id"])
            self.assertTrue(meta["name"])

    def test_copy_library_isolated_and_excludes_secrets_and_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "source-lib"
            (source / ".fullfold" / "cache" / "thumbs").mkdir(parents=True)
            (source / ".fullfold" / "staging").mkdir(parents=True)
            (source / ".fullfold" / "library.json").write_text('{"id":"lib_src"}', encoding="utf-8")
            (source / ".fullfold" / "bridge.json").write_text('{"token":"secret"}', encoding="utf-8")
            (source / ".fullfold" / "index.db").write_bytes(b"sqlite")
            (source / ".fullfold" / "index.db-wal").write_bytes(b"wal")
            (source / ".fullfold" / "cache" / "thumbs" / "a.jpg").write_bytes(b"thumb")
            (source / ".fullfold" / "staging" / "tmp.bin").write_bytes(b"tmp")
            (source / "item-1").mkdir()
            (source / "item-1" / "item.json").write_text('{"id":"item-1"}', encoding="utf-8")

            work = Path(tmp) / "work"
            work.mkdir()
            dest = harness.prepare_library(work, "explicit", source)
            self.assertTrue((dest / "item-1" / "item.json").is_file())
            self.assertTrue((dest / ".fullfold" / "library.json").is_file())
            self.assertFalse((dest / ".fullfold" / "bridge.json").exists())
            self.assertFalse((dest / ".fullfold" / "index.db").exists())
            self.assertFalse((dest / ".fullfold" / "index.db-wal").exists())
            self.assertFalse((dest / ".fullfold" / "cache").exists())
            self.assertFalse((dest / ".fullfold" / "staging").exists())
            # 源示例库未被改动或删除。
            self.assertTrue((source / ".fullfold" / "bridge.json").is_file())
            self.assertTrue((source / "item-1" / "item.json").is_file())

    def test_library_source_resolution_precedence(self):
        with tempfile.TemporaryDirectory() as tmp:
            explicit = Path(tmp) / "explicit"
            explicit.mkdir()
            mock = Path(tmp) / "shared-mock"
            mock.mkdir()
            self.assertEqual(
                harness.resolve_library_source(explicit, shared_mock=mock), ("explicit", explicit.resolve())
            )
            self.assertEqual(
                harness.resolve_library_source(None, shared_mock=mock), ("shared-mock", mock.resolve())
            )
            self.assertEqual(
                harness.resolve_library_source(None, shared_mock=Path(tmp) / "missing"), ("minimal", None)
            )
            with self.assertRaises(harness.HarnessError):
                harness.resolve_library_source(Path(tmp) / "nope", shared_mock=mock)

    def test_default_shared_mock_lives_at_repo_root(self):
        self.assertEqual(harness.SHARED_MOCK_DIR, harness.ROOT / "shared-mock")
        kind, path = harness.resolve_library_source(None)
        if (harness.ROOT / "shared-mock").is_dir():
            self.assertEqual((kind, path), ("shared-mock", (harness.ROOT / "shared-mock").resolve()))
        else:
            self.assertEqual((kind, path), ("minimal", None))

    def test_prepare_library_rejects_missing_source(self):
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp) / "work"
            work.mkdir()
            with self.assertRaises(harness.HarnessError):
                harness.prepare_library(work, "explicit", Path(tmp) / "missing")


class PlatformBoundaryTests(unittest.TestCase):
    def test_macos_is_no_focus_with_screenshots(self):
        caps = harness.platform_capabilities("darwin")
        self.assertTrue(caps["no_focus"])
        self.assertTrue(caps["screenshot"])
        self.assertIsNone(harness.launch_guard("darwin", False))

    def test_windows_boundaries_and_guard(self):
        caps = harness.platform_capabilities("win32")
        self.assertFalse(caps["no_focus"])
        self.assertFalse(caps["screenshot"])
        self.assertIsNotNone(harness.launch_guard("win32", False))
        self.assertIsNone(harness.launch_guard("win32", True))

    def test_linux_boundaries_and_guard(self):
        caps = harness.platform_capabilities("linux")
        self.assertFalse(caps["no_focus"])
        self.assertTrue(caps["screenshot"])
        self.assertIsNotNone(harness.launch_guard("linux", False))

    def test_pointers_sampler_never_raises(self):
        sample = harness.sample_pointers()
        self.assertIn("platform", sample)
        self.assertIn("supported", sample)


class DriverProtocolTests(unittest.TestCase):
    def test_reply_parser_ignores_log_lines(self):
        self.assertIsNone(harness.parse_driver_reply("BOOT window 472ms"))
        self.assertIsNone(harness.parse_driver_reply("OPENED C:/x in 548ms proc=1021ms"))
        self.assertIsNone(harness.parse_driver_reply("{not json"))
        self.assertIsNone(harness.parse_driver_reply("[1,2]"))
        self.assertEqual(
            harness.parse_driver_reply('{"ok":true,"windows":[]}'), {"ok": True, "windows": []}
        )
        self.assertEqual(
            harness.parse_driver_reply('  {"ok":false,"error":"x"}  '), {"ok": False, "error": "x"}
        )

    def test_wheel_command_resolution(self):
        click = harness.parse_plan("wheel 4 5")[0]
        self.assertIsNone(harness._wheel_command(click, None))
        self.assertEqual(harness._wheel_command(click, (10.0, 20.0)), "scroll 10 20 4 5 pixel")
        explicit = harness.parse_plan("wheel 1 2 at 300 400")[0]
        self.assertEqual(harness._wheel_command(explicit, (10.0, 20.0)), "scroll 300 400 1 2 pixel")
        selector = harness.parse_plan("wheel 1 2 at label:\"侧栏\"")[0]
        self.assertEqual(
            harness._wheel_command(selector, None), "scroll label:\"侧栏\" 1 2 pixel"
        )

    def test_execute_steps_maps_protocol_and_tracks_pointer(self):
        class FakeDriver:
            def __init__(self):
                self.sent = []
                self.replies = [
                    {"ok": True, "x": 100.0, "y": 200.0},  # click
                    {"ok": True},  # scroll
                    {"ok": False, "error": "screenshot needs offscreen renderer"},  # shot
                    {"ok": True},  # quit
                ]

            def send(self, command, timeout):
                self.sent.append(command)
                return self.replies.pop(0), ["BOOT noise"], None

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out"
            steps = harness.parse_plan(
                "click 100 200\nwheel 0 -360\nshot demo\nbench mid\npointers sample\nquit\n"
            )
            driver = FakeDriver()
            records, process_failed = harness.execute_steps(steps, driver, out, 5.0)
            self.assertFalse(process_failed)
            self.assertEqual(
                driver.sent, ["click 100 200", "scroll 100 200 0 -360 pixel", f"screenshot {out / 'demo.png'}", "quit"]
            )
            self.assertEqual([r["op"] for r in records], ["click", "wheel", "shot", "bench", "pointers", "quit"])
            self.assertTrue(records[0]["ok"])
            self.assertEqual(records[1]["driver"], "scroll 100 200 0 -360 pixel")
            self.assertIn("BOOT noise", records[0]["logs"])
            self.assertFalse(records[2]["ok"])
            self.assertEqual(records[2]["reply"]["error"], "screenshot needs offscreen renderer")
            self.assertTrue(records[3]["reply"]["ok"])
            self.assertEqual(records[3]["reply"]["bench"], "mid")
            self.assertIn("since_last_ms", records[3]["reply"])
            self.assertTrue(records[4]["reply"]["ok"])
            self.assertIn("pointers", records[4]["reply"])
            self.assertTrue(records[5]["ok"])

    def test_execute_steps_quotes_shot_path_with_spaces_and_quotes(self):
        class FakeDriver:
            def __init__(self):
                self.sent = []

            def send(self, command, timeout):
                self.sent.append(command)
                return {"ok": True}, [], None

        out = Path("C:/Users/alice smith/AppData/Local/Temp/out dir")
        steps = harness.parse_plan("shot demo\nquit\n")
        driver = FakeDriver()
        records, failed = harness.execute_steps(steps, driver, out, 5.0)
        self.assertFalse(failed)
        self.assertEqual(len(driver.sent), 2)
        self.assertEqual(parse_screenshot_path(driver.sent[0]), str(out / "demo.png"))
        self.assertEqual(records[0]["driver"], driver.sent[0])
        self.assertEqual(driver.sent[1], "quit")

    def test_execute_steps_wheel_without_pointer_fails_cleanly(self):
        class FakeDriver:
            def __init__(self):
                self.sent = []

            def send(self, command, timeout):
                self.sent.append(command)
                return {"ok": True}, [], None

        with tempfile.TemporaryDirectory() as tmp:
            steps = harness.parse_plan("wheel 0 -100\nquit\n")
            driver = FakeDriver()
            records, failed = harness.execute_steps(steps, driver, Path(tmp), 5.0)
            self.assertFalse(failed)
            self.assertFalse(records[0]["ok"])
            self.assertIn("wheel", records[0]["error"])
            self.assertEqual(driver.sent, ["quit"])


class CliDryRunTests(unittest.TestCase):
    def test_smoke_scenario_dry_run_expands_without_creating_out(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "must-not-exist"
            proc = subprocess.run(
                [
                    sys.executable,
                    str(RUN_PY),
                    "--plan",
                    str(harness.SCENARIOS_DIR / "smoke.txt"),
                    "--out",
                    str(out),
                ],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                cwd=str(ROOT),
                timeout=30,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("steps:", proc.stdout)
            self.assertIn("screenshot", proc.stdout)
            self.assertIn("GPUI_KIT_DRIVER=stdin", proc.stdout)
            self.assertIn("FULLFOLD_QUIET_CLI=off", proc.stdout)
            self.assertIn("FULLFOLD_OBSIDIAN_CLI=off", proc.stdout)
            self.assertFalse(out.exists())

    def test_dry_run_with_space_and_quote_out_dir_emits_quoted_screenshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out dir 空格 'q'"
            proc = subprocess.run(
                [sys.executable, str(RUN_PY), "--plan",
                 str(harness.SCENARIOS_DIR / "smoke.txt"), "--out", str(out)],
                capture_output=True, text=True, encoding="utf-8", errors="replace",
                cwd=str(ROOT), timeout=30, check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            shot_lines = [
                line for line in proc.stdout.splitlines()
                if re.match(r"^\s*\[\s*\d+\]\s+shot\s+screenshot ", line)
            ]
            self.assertEqual(len(shot_lines), 2, proc.stdout)
            self.assertEqual(
                [parse_screenshot_path(line.split("shot", 1)[1].strip()) for line in shot_lines],
                [str(out.resolve() / "smoke-initial.png"),
                 str(out.resolve() / "smoke-after-interaction.png")],
            )
            self.assertIn('"', proc.stdout)
            self.assertFalse(out.exists())

    def test_dry_run_flag_with_scenario_does_not_launch(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "dry-out"
            proc = subprocess.run(
                [sys.executable, str(RUN_PY), "--scenario",
                 str(harness.SCENARIOS_DIR / "smoke.txt"), "--dry-run", "--out", str(out)],
                capture_output=True, text=True, encoding="utf-8", errors="replace",
                cwd=str(ROOT), timeout=30, check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("steps:", proc.stdout)
            self.assertFalse(out.exists())

    def test_missing_scenario_is_usage_error(self):
        proc = subprocess.run(
            [sys.executable, str(RUN_PY), "--plan", "tools/harness/scenarios/does-not-exist.txt"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            cwd=str(ROOT),
            timeout=30,
            check=False,
        )
        self.assertEqual(proc.returncode, 2)
        self.assertIn("找不到剧本文件", proc.stderr)

    def test_scenario_without_quit_is_rejected_before_launch(self):
        with tempfile.TemporaryDirectory() as tmp:
            scenario = Path(tmp) / "no-quit.txt"
            scenario.write_text("windows\n", encoding="utf-8")
            proc = subprocess.run(
                [
                    sys.executable,
                    str(RUN_PY),
                    "--scenario",
                    str(scenario),
                    "--allow-focus-steal",
                    "--binary",
                    str(Path(tmp) / "missing-binary"),
                ],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                cwd=str(ROOT),
                timeout=30,
                check=False,
            )
            self.assertEqual(proc.returncode, 2)
            self.assertIn("quit", proc.stderr)

    def test_quit_shortcut_counts_as_graceful_exit_precheck(self):
        self.assertTrue(harness.is_graceful_exit_step(harness.parse_plan("quit")[0]))
        self.assertTrue(harness.is_graceful_exit_step(harness.parse_plan("key cmd-q")[0]))
        self.assertTrue(harness.is_graceful_exit_step(harness.parse_plan("key secondary-q")[0]))
        self.assertFalse(harness.is_graceful_exit_step(harness.parse_plan("key escape")[0]))
        self.assertFalse(harness.is_graceful_exit_step(harness.parse_plan("key cmd-shift-q")[0]))
        with tempfile.TemporaryDirectory() as tmp:
            scenario = Path(tmp) / "cmd-q.txt"
            scenario.write_text("windows\nkey cmd-q\n", encoding="utf-8")
            proc = subprocess.run(
                [
                    sys.executable,
                    str(RUN_PY),
                    "--scenario",
                    str(scenario),
                    "--allow-focus-steal",
                    "--binary",
                    str(Path(tmp) / "missing-binary"),
                ],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                cwd=str(ROOT),
                timeout=30,
                check=False,
            )
            self.assertEqual(proc.returncode, 2)
            self.assertNotIn("缺少 quit", proc.stderr)
            self.assertIn("missing-binary", proc.stderr)

    def test_forced_kill_or_abnormal_exit_is_a_failure(self):
        ok_records = [{"ok": True}]
        self.assertIsNone(harness.run_failure_reason(ok_records, False, False, 0))
        killed = harness.run_failure_reason(ok_records, False, True, -15)
        self.assertIsNotNone(killed)
        self.assertIn("killed=true", killed)
        abnormal = harness.run_failure_reason(ok_records, False, False, -15)
        self.assertIsNotNone(abnormal)
        self.assertIn("-15", abnormal)
        self.assertIsNotNone(harness.run_failure_reason(ok_records, True, False, 0))
        self.assertIsNotNone(harness.run_failure_reason([{"ok": False}], False, False, 0))


if __name__ == "__main__":
    unittest.main()
