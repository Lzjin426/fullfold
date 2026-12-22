#!/usr/bin/env python3
"""真机 GUI 交叉矩阵执行器（矩阵 1/2/3 与 core-01..04 真实运行路径）。

由 `tools/harness/matrix.py --gui --allow-focus-steal --binary <debug fullfold>`
调用，驱动带 devtools 探针的真实 fullfold 窗口：

  - 全程使用仓库外隔离工作目录：`APPDATA` / `LOCALAPPDATA` / `HOME` / `TEMP`
    与 `FULLFOLD_DEMO_LIB`（由 `tools/harness/fixtures.py` 在仓库外生成）；
  - 绝不读写真实图库与正式设置目录；截图/状态写入 `--out` 指定的仓库外目录；
  - Windows 走 `scripts/smoke_gui.py` 的真实窗口置前、Unicode 键盘输入与窗口截屏；
  - macOS 夜间闭环路径：Swift 辅助找窗/置前 + `screencapture` + `osascript`
    （需「辅助功能」与「屏幕录制」授权；iCloud 详情场景可显式 skip）。

任何无法执行的能力（未传 --gui、平台不支持截屏、缺少二进制）由 matrix.py
统一记为 skipped/partial，绝不计入通过。
"""

from __future__ import annotations

import importlib.util
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

import assertions
import fixtures
import matrix_catalog as catalog
from matrix_lib import ROOT, Finding, finding

_SMOKE = None


def _smoke():
    global _SMOKE
    if _SMOKE is None:
        path = ROOT / "scripts" / "smoke_gui.py"
        spec = importlib.util.spec_from_file_location("fullfold_smoke_gui_for_matrix", path)
        module = importlib.util.module_from_spec(spec)
        assert spec is not None and spec.loader is not None
        sys.modules[spec.name] = module
        spec.loader.exec_module(module)
        _SMOKE = module
    return _SMOKE


def _platform() -> str:
    return sys.platform


def _cache(ctx) -> dict:
    cache = getattr(ctx, "_gui_cache", None)
    if cache is None:
        cache = {}
        setattr(ctx, "_gui_cache", cache)
    return cache


def _cached(ctx, key: str, runner) -> list[Finding]:
    cache = _cache(ctx)
    if key not in cache:
        try:
            cache[key] = runner(ctx)
        except Exception as exc:  # noqa: BLE001
            cache[key] = [finding(f"{key}.exception", f"真机场景 {key}", False, f"执行异常：{exc}")]
    return cache[key]


def _ensure_fixture(ctx, *, small: bool | None = None) -> tuple[Path, dict]:
    if small is None:
        small = bool(ctx.args.small_fixtures)
    key = f"fixture-{'small' if small else 'full'}"
    cache = _cache(ctx)
    if key in cache and isinstance(cache[key], tuple):
        lib, manifest = cache[key]
        if lib.is_dir() and manifest.get("articles"):
            return lib, manifest
    root = ctx.work_dir / "gui"
    root.mkdir(parents=True, exist_ok=True)
    lib = root / key
    if lib.exists():
        shutil.rmtree(lib)
    manifest = fixtures.generate_fixture_library(lib, small=small)
    (root / f"{key}-manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    cache[key] = (lib, manifest)
    return lib, manifest


def _shot_finding(path: Path, check_id: str, title: str) -> Finding:
    if not path.is_file():
        return finding(check_id, title, False, f"截图未生成：{path}")
    size = path.stat().st_size
    try:
        stats = fixtures.analyze_frame(path)
    except Exception as exc:  # noqa: BLE001
        return finding(check_id, title, False, f"截图无法分析：{exc}")
    ok = size >= 10_000 and stats["width"] >= 800 and stats["height"] >= 500 and not stats["blank"]
    return finding(
        check_id,
        title,
        ok,
        f"{path.name} {stats['width']}x{stats['height']} {size}B mean={stats['mean']} std={stats['std']} blank={stats['blank']}",
        {"path": str(path), "stats": stats},
    )


# ---------------------------------------------------------------------------
# 隔离真机应用会话
# ---------------------------------------------------------------------------


def _base_env(work: Path) -> dict[str, str]:
    from matrix_lib import isolated_child_env

    return isolated_child_env(work)


def _settings_dirs(work: Path) -> list[Path]:
    dirs: list[Path] = []
    env = _base_env(work)
    home = Path(env["HOME"])
    appdata = Path(env["APPDATA"])
    for app in ("fullfold-dev", "fullfold"):
        if sys.platform == "win32":
            dirs.append(appdata / app)
        elif sys.platform == "darwin":
            dirs.append(home / "Library" / "Application Support" / app)
        else:
            dirs.append(Path(env["XDG_CONFIG_HOME"]) / app)
            dirs.append(home / ".config" / app)
    return dirs


def _write_settings(work: Path, overrides: dict) -> None:
    body = {
        "recent": [],
        "last": None,
        "theme": "light",
        "space": "gallery",
        "view_mode": "waterfall",
        "tile_scale": 215,
        "reader_font_size": 15,
        "reader_line_height": 175,
        "reader_width": "medium",
        "sidebar_width": 224,
        "clip_feed_width": 336,
        "quiet_library": None,
        "quiet_folder": None,
        "quiet_include_highlights": True,
        "translucent_glass": False,
        "cli_enabled": False,
        "auto_check_updates": False,
        "gallery_inspector_open": False,
        "clips_inspector_open": False,
        "sort": "added-desc",
        "sidebar_collapsed": False,
        "window_x": 30,
        "window_y": 30,
        "window_w": 1280,
        "window_h": 860,
    }
    body.update(overrides)
    text = json.dumps(body, ensure_ascii=False)
    for directory in _settings_dirs(work):
        directory.mkdir(parents=True, exist_ok=True)
        (directory / "settings.json").write_text(text, encoding="utf-8")


def _win_force_foreground(smoke, hwnd: int) -> bool:
    """Windows 前台锁兜底：ALT 解锁 + 线程输入附着 + 置顶/激活目标窗口。"""
    try:
        user32 = smoke.user32
        kernel32 = smoke.kernel32
        user32.ShowWindow(hwnd, 9)
        user32.SetWindowPos(hwnd, smoke.wt.HWND(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040)
        fg = user32.GetForegroundWindow()
        cur = kernel32.GetCurrentThreadId()
        target_tid = user32.GetWindowThreadProcessId(hwnd, None)
        fg_tid = user32.GetWindowThreadProcessId(fg, None) if fg else 0
        attached_fg = attached_target = False
        if fg_tid and fg_tid != cur:
            attached_fg = bool(user32.AttachThreadInput(cur, fg_tid, True))
        if target_tid and target_tid != cur and target_tid != fg_tid:
            attached_target = bool(user32.AttachThreadInput(cur, target_tid, True))
        user32.keybd_event(0x12, 0, 0, 0)
        user32.keybd_event(0x12, 0, 2, 0)
        user32.BringWindowToTop(hwnd)
        user32.SetForegroundWindow(hwnd)
        try:
            user32.SwitchToThisWindow(hwnd, True)
        except Exception:  # noqa: BLE001
            pass
        user32.SetActiveWindow(hwnd)
        if attached_target:
            user32.AttachThreadInput(cur, target_tid, False)
        if attached_fg:
            user32.AttachThreadInput(cur, fg_tid, False)
        time.sleep(0.22)
        return user32.GetForegroundWindow() == hwnd
    except Exception:  # noqa: BLE001
        return False


class AppSession:
    """一个隔离配置目录下的 fullfold devtools 真机窗口会话。"""

    def __init__(self, ctx, label: str, library: Path, *, spec: str, settings: dict | None = None):
        self.ctx = ctx
        self.label = label
        self.library = library
        self.spec = spec
        self.settings = settings or {}
        self.work = ctx.work_dir / "gui" / f"session-{label}"
        if self.work.exists():
            shutil.rmtree(self.work)
        self.work.mkdir(parents=True, exist_ok=True)
        self.evidence = ctx.out_dir / "gui" / label
        self.evidence.mkdir(parents=True, exist_ok=True)
        self.state_path = self.work / "state.json"
        self.cmd_path = self.work / "cmd.txt"
        self.log_path = self.work / "app.log"
        self.seq = 0
        self.proc: subprocess.Popen | None = None
        self._log_file = None
        self.win: dict | None = None
        self.mac_helper: Path | None = None
        self.shots: list[Path] = []
        self._env: dict[str, str] | None = None

    def start(self, *, timeout: float = 60.0) -> dict:
        if self._env is None:
            _write_settings(self.work, self.settings)
            env = _base_env(self.work)
            env["FULLFOLD_DEMO_LIB"] = str(self.library)
            env["FULLFOLD_PERF"] = "1"
            env["FULLFOLD_DEVTOOLS"] = self.spec
            env["FULLFOLD_DEVTOOLS_STATE"] = str(self.state_path)
            env["FULLFOLD_DEVTOOLS_CMD"] = str(self.cmd_path)
            self._env = env
        assert self._env is not None
        binary = self.ctx.caps.binary
        if binary is None:
            raise RuntimeError("缺少 debug 版 fullfold 二进制")
        self._log_file = self.log_path.open("w", encoding="utf-8", errors="replace")
        self.proc = subprocess.Popen(
            [str(binary)],
            cwd=str(ROOT),
            env=self._env,
            stdout=self._log_file,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        # 启动阶段必须看到 settled 相位（后续交互心跳可能是 live）。
        state = self.wait(lambda s: s.get("phase") == "settled", "启动 settled", timeout=timeout)
        if sys.platform == "win32":
            smoke = _smoke()
            self.win = smoke.windows_window(self.proc.pid, timeout=20.0)
            if not self.win:
                raise RuntimeError("未找到属于本进程的 Fullfold 真机窗口")
        return state

    def read_state(self) -> dict | None:
        try:
            return json.loads(self.state_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None

    def state(self) -> dict:
        # 心跳写盘与读取存在瞬时交错：短暂重试，避免偶发 JSON 半写误判场景失败。
        deadline = time.monotonic() + 2.5
        last_error = ""
        while time.monotonic() < deadline:
            self._check_alive("读取状态文件")
            try:
                raw = self.state_path.read_text(encoding="utf-8")
                data = json.loads(raw)
                if isinstance(data, dict):
                    return data
            except (OSError, ValueError) as exc:
                last_error = str(exc)
            time.sleep(0.05)
        raise RuntimeError(f"状态文件不可读（重试 2.5s）：{last_error}")

    def _check_alive(self, desc: str) -> None:
        if self.proc is not None and self.proc.poll() is not None:
            raise RuntimeError(f"应用提前退出（exit={self.proc.returncode}）：{desc}")

    def wait(self, predicate, desc: str, *, timeout: float = 12.0) -> dict:
        deadline = time.monotonic() + timeout
        last: dict | None = None
        while time.monotonic() < deadline:
            self._check_alive(desc)
            data = self.read_state()
            if data and (self.proc is None or data.get("pid") == self.proc.pid):
                last = data
                try:
                    if predicate(data):
                        return data
                except (KeyError, TypeError, IndexError, ValueError):
                    pass
            time.sleep(0.08)
        snippet = json.dumps(last, ensure_ascii=False)[:700] if last else "<无状态>"
        raise TimeoutError(f"等待「{desc}」超时（{timeout}s）；最后状态：{snippet}")

    def send(self, body: str, *, wait=None, desc: str = "", timeout: float = 12.0) -> dict | None:
        """写入单调递增 seq 命令；可选等待状态谓词。"""
        self._check_alive(body)
        self.seq += 1
        tmp = self.cmd_path.with_suffix(".tmp")
        tmp.write_text(f"seq={self.seq};{body}", encoding="utf-8")
        os.replace(tmp, self.cmd_path)
        if wait is not None:
            return self.wait(wait, desc or body, timeout=timeout)
        time.sleep(0.32)
        return self.read_state()

    def reset_overlays(self) -> None:
        try:
            self.send(
                "popup=close;context_menu=close;settings=close;preview=close;anno=close;search_bar=close;dialog=close",
                desc="重置浮层",
            )
            self.wait(
                lambda s: not s.get("settings_open")
                and s.get("context_menu") is None
                and s.get("popup") is None,
                "浮层关闭",
                timeout=5.0,
            )
        except Exception:  # noqa: BLE001
            pass

    # ---- 真窗口输入与截图 -------------------------------------------------

    def focus_window(self) -> bool:
        if self.proc is None:
            return False
        if sys.platform == "win32":
            smoke = _smoke()
            if self.win is None:
                self.win = smoke.windows_window(self.proc.pid, 10.0)
            if not self.win:
                return False
            hwnd = self.win["id"]
            for attempt in range(12):
                if smoke.ensure_foreground(hwnd):
                    return True
                if smoke.windows_focus(self.win):
                    return True
                if _win_force_foreground(smoke, hwnd):
                    return True
                if attempt in (3, 7):
                    # 后台/无焦点启动时偶发系统前台锁：最小化再恢复可强制重新激活。
                    smoke.user32.ShowWindow(hwnd, 6)
                    time.sleep(0.12)
                    smoke.user32.ShowWindow(hwnd, 9)
                time.sleep(0.18)
            return False
        if sys.platform == "darwin":
            helper = self._mac_helper()
            return _smoke().mac_focus(helper, self.proc.pid)
        return False

    def _mac_helper(self) -> Path:
        if self.mac_helper is None:
            self.mac_helper = _smoke().compile_mac_helper(self.work)
        return self.mac_helper

    def type_text(self, text: str) -> None:
        if not self.focus_window():
            raise RuntimeError("窗口无法置前，拒绝盲打键盘")
        if sys.platform == "win32":
            _smoke().windows_type_text(text)
        elif sys.platform == "darwin":
            # 剪贴板粘贴中文（保留原剪贴板内容），需辅助功能权限。
            old = subprocess.run(["/usr/bin/pbpaste"], capture_output=True, text=True)
            try:
                subprocess.run(["/usr/bin/pbcopy"], input=text, text=True, check=True, timeout=5)
                subprocess.run(
                    [
                        "/usr/bin/osascript",
                        "-e",
                        'tell application "System Events" to keystroke "v" using {command down}',
                    ],
                    capture_output=True,
                    timeout=5,
                )
            finally:
                try:
                    subprocess.run(["/usr/bin/pbcopy"], input=old.stdout, text=True, timeout=5)
                except Exception:  # noqa: BLE001
                    pass
            time.sleep(0.15)
        else:
            raise RuntimeError("当前平台不支持真机键盘注入")

    def key(self, vk: int) -> None:
        if not self.focus_window():
            raise RuntimeError("窗口无法置前，拒绝盲按键")
        if sys.platform == "win32":
            _smoke().windows_key_press(vk)
        elif sys.platform == "darwin":
            key_map = {0x1B: "53", 0x0D: "36", 0x09: "48"}
            code = key_map.get(vk)
            if code is None:
                return
            subprocess.run(
                ["/usr/bin/osascript", "-e", f'tell application "System Events" to key code {code}'],
                capture_output=True,
                timeout=5,
            )
            time.sleep(0.1)

    def ctrl(self, vk: int) -> None:
        if not self.focus_window():
            raise RuntimeError("窗口无法置前，拒绝盲按快捷键")
        if sys.platform == "win32":
            _smoke().windows_ctrl_hotkey(vk)
        elif sys.platform == "darwin":
            if vk == 0x46:
                subprocess.run(
                    [
                        "/usr/bin/osascript",
                        "-e",
                        'tell application "System Events" to keystroke "f" using {command down}',
                    ],
                    capture_output=True,
                    timeout=5,
                )
                time.sleep(0.1)

    def click_rect(self, rect: list[float]) -> dict:
        if sys.platform != "win32":
            raise RuntimeError("真机鼠标点击目前仅支持 Windows 隔离桌面")
        smoke = _smoke()
        if self.win is None:
            self.win = smoke.windows_window(self.proc.pid, 10.0)
        scale = float(self.state().get("scale_factor") or 1.0)
        return smoke.click_logical(self.win, rect, scale)

    def screenshot(self, name: str) -> Path:
        safe = name.replace("/", "-").replace("\\", "-")
        path = self.evidence / f"{safe}.png"
        if self.proc is None:
            raise RuntimeError("会话未启动")
        if sys.platform == "win32":
            smoke = _smoke()
            if self.win is None:
                self.win = smoke.windows_window(self.proc.pid, 10.0)
            if not self.win:
                raise RuntimeError("截图前找不到 Fullfold 窗口")
            smoke.windows_capture(self.win, path)
        elif sys.platform == "darwin":
            smoke = _smoke()
            if smoke.mac_screen_locked():
                raise RuntimeError("macOS 锁屏中，无法抓取真窗口截图")
            helper = self._mac_helper()
            win = smoke.mac_window(helper, self.proc.pid, timeout=10)
            if not win:
                raise RuntimeError("截图前找不到 macOS 窗口")
            smoke.mac_capture(helper, self.proc.pid, win, path)
        else:
            raise RuntimeError("当前平台不支持真窗口截图（需 Windows/macOS 桌面会话）")
        self.shots.append(path)
        return path

    def stop(self) -> None:
        try:
            if self.proc is not None and self.proc.poll() is None:
                try:
                    if sys.platform == "win32":
                        _smoke().terminate_process(self.proc)
                    else:
                        self.proc.terminate()
                        try:
                            self.proc.wait(timeout=4)
                        except subprocess.TimeoutExpired:
                            self.proc.kill()
                except Exception:  # noqa: BLE001
                    try:
                        self.proc.kill()
                    except Exception:  # noqa: BLE001
                        pass
        finally:
            if self._log_file is not None:
                try:
                    self._log_file.close()
                except Exception:  # noqa: BLE001
                    pass
                self._log_file = None


def _require_gui_platform() -> Finding | None:
    if _platform() not in ("win32", "darwin"):
        return finding(
            "gui.platform",
            "真机 GUI 桌面平台",
            None,
            f"当前平台 {_platform()} 无桌面真窗口截图能力；需 Windows 隔离桌面或 macOS 夜间闭环",
        )
    if _platform() == "win32":
        smoke = _smoke()
        try:
            desktop_error = smoke.windows_input_desktop_error()
        except Exception:  # noqa: BLE001
            desktop_error = None
        if desktop_error:
            return finding("gui.desktop", "交互桌面可用", False, desktop_error)
    return None


def _focus_snapshot_state(state: dict) -> dict:
    return ((state.get("matrix") or {}).get("focus") or {})


def _run_focus_session(ctx) -> list[Finding]:
    lib, manifest = _ensure_fixture(ctx)
    articles = manifest["articles"]
    article_plain = articles[1]["id"] if len(articles) > 1 else articles[0]["id"]
    article_note = articles[2]["id"] if len(articles) > 2 else articles[0]["id"]
    video_article = manifest["video_article"]
    live_id = manifest["live"]["id"]
    session = AppSession(
        ctx,
        "m1-focus",
        lib,
        spec=f"space=clips;open={article_plain};state_delay_ms=250",
        settings={
            "space": "clips",
            "theme": "light",
            "gallery_inspector_open": False,
            "clips_inspector_open": False,
            "window_w": 1280,
            "window_h": 860,
        },
    )
    findings: list[Finding] = []
    timeline: list[dict] = []
    expectations: dict[str, dict] = {}
    stage = "启动"
    try:
        session.start()
        session.wait(
            lambda s: s.get("reader_ready") and s.get("reader_item") == article_plain,
            "剪藏阅读区就绪",
            timeout=20,
        )
        # 1) 网页快照原生视图 → 对话框输入中文（真实 Unicode 键盘）。
        stage = "快照对话框中文输入"
        session.send(
            "view=snapshot",
            wait=lambda s: s.get("reader_view") == "snapshot" and s.get("snapshot_state") == "Ready",
            desc="网页快照就绪",
            timeout=20,
        )
        session.send(
            "dialog=newfolder",
            wait=lambda s: (
                ((_focus_snapshot_state(s).get("dialog") or {}).get("kind") == "new_folder")
                and bool((_focus_snapshot_state(s).get("dialog") or {}).get("input_focused"))
            ),
            desc="新建文件夹对话框聚焦",
        )
        time.sleep(0.15)
        session.type_text("新建文件夹测试")
        state = session.wait(
            lambda s: (_focus_snapshot_state(s).get("dialog") or {}).get("input_text") == "新建文件夹测试",
            "新建文件夹中文写入",
            timeout=6,
        )
        timeline.append({"label": "snapshot-new-folder", "state": state})
        expectations["snapshot-new-folder"] = {
            "target": "new_folder",
            "text": "新建文件夹测试",
            "require_state": {"matrix.focus.dialog.kind": "new_folder"},
        }
        # 真实 Esc 关闭对话框（验证原生视图返回可用）。
        session.key(0x1B)
        try:
            session.wait(
                lambda s: ((_focus_snapshot_state(s).get("dialog") or None) is None),
                "Esc 关闭新建文件夹对话框",
                timeout=4,
            )
            findings.append(finding("focus.dialog-esc", "原生快照视图上 Esc 关闭对话框", True, "真实按键关闭成功"))
        except TimeoutError:
            findings.append(
                finding("focus.dialog-esc", "原生快照视图上 Esc 关闭对话框", False, "真实 Esc 未关闭对话框")
            )
            session.send("dialog=close")
        session.send("view=clean")

        # 2) 实况照片快看（原生图片预览）→ 返回后 Ctrl+F 搜索输入英文。
        stage = "实况快看返回后搜索输入"
        session.send(
            "space=gallery",
            wait=lambda s: s.get("space") == "gallery" and live_id in (s.get("item_ids") or []),
            desc="切到图库并加载实况样本",
        )
        session.send(
            f"open={live_id}",
            wait=lambda s: live_id in (s.get("selection_ids") or []),
            desc="选中实况照片样本",
        )
        session.send(
            "preview=selected",
            wait=lambda s: s.get("overlay") in ("quicklook", "detail") and s.get("overlay_item") == live_id,
            desc="打开实况照片快看",
        )
        time.sleep(0.45)
        shot = session.screenshot("focus-live-photo")
        findings.append(_shot_finding(shot, "focus.live-shot", "实况照片快看帧非空白"))
        session.send(
            "preview=close",
            wait=lambda s: s.get("overlay") is None,
            desc="关闭实况照片快看",
        )
        session.ctrl(0x46)
        session.wait(
            lambda s: bool(_focus_snapshot_state(s).get("search_open")) or bool(s.get("search_open")),
            "Ctrl+F 打开顶部内联搜索栏",
            timeout=8,
        )
        session.type_text("Matrix Focus 123")
        state = session.wait(
            lambda s: _focus_snapshot_state(s).get("search_text") == "Matrix Focus 123",
            "搜索框英文写入",
            timeout=6,
        )
        timeline.append({"label": "live-search", "state": state})
        expectations["live-search"] = {
            "target": "search",
            "text": "Matrix Focus 123",
            "require_state": {"search_open": True},
        }
        # 用产品同一清空入口（clear_search，等价搜索框聚焦按 Esc）清除过滤，
        # 避免真实按键偶发抢焦点导致后续切空间为空；清空后校验搜索栏/过滤全复位。
        session.send(
            "search_bar=clear",
            wait=lambda s: not s.get("search_open")
            and not _focus_snapshot_state(s).get("search_open")
            and not (_focus_snapshot_state(s).get("search_text") or "")
            and not s.get("search"),
            desc="清空搜索并关闭",
            timeout=6,
        )

        # 3) 原位视频播放（原生 WebView 子视图）→ 返回文章/标注备注框输入中英文。
        stage = "视频返回后标注备注输入"
        session.send(
            "space=clips",
            wait=lambda s: s.get("space") == "clips" and video_article in (s.get("item_ids") or []),
            desc="回到剪藏并加载条目",
            timeout=12,
        )
        session.send(
            f"open={video_article}",
            wait=lambda s: s.get("reader_item") == video_article and s.get("reader_ready"),
            desc="打开视频文章",
            timeout=15,
        )
        session.send(
            "video_play=first",
            wait=lambda s: bool((s.get("inline_video") or {}).get("active")),
            desc="启动原位视频",
            timeout=12,
        )
        try:
            session.wait(
                lambda s: bool(((s.get("video_tasks") or {}).get("playback") or {}).get("playing")),
                "原位视频实际播放",
                timeout=8,
            )
        except TimeoutError:
            findings.append(
                finding("focus.video-play", "原位视频真实播放", False, "8s 内未进入 playing 状态")
            )
        session.send(
            f"open={article_note}",
            wait=lambda s: s.get("reader_item") == article_note and s.get("reader_ready"),
            desc="切回普通文章",
            timeout=12,
        )
        session.send(
            "anno_hand_edit=1",
            wait=lambda s: bool(_focus_snapshot_state(s).get("editing_annotation")),
            desc="进入标注备注编辑",
        )
        time.sleep(0.15)
        session.type_text("备注 English 123")
        state = session.wait(
            lambda s: ((_focus_snapshot_state(s).get("editing_annotation") or {}).get("text"))
            == "备注 English 123",
            "标注备注写入",
            timeout=6,
        )
        timeline.append({"label": "video-note", "state": state})
        expectations["video-note"] = {"target": "annotation_note", "text": "备注 English 123"}
        session.send("anno=close")
        findings.extend(assertions.check_focus_return(timeline, expectations))
        findings.append(
            finding(
                "focus.timeline",
                "三类原生子视图返回后输入时间线齐全",
                len(timeline) == 3,
                f"已执行 {len(timeline)}/3 个输入回流步骤",
            )
        )
    except Exception as exc:  # noqa: BLE001
        findings.append(
            finding("focus.exception", "焦点回流真机执行", False, f"步骤「{stage}」执行异常：{exc}")
        )
        try:
            shot = session.screenshot("focus-failure")
            findings.append(_shot_finding(shot, "focus.failure-shot", "失败现场帧非空白"))
        except Exception:  # noqa: BLE001
            pass
    finally:
        session.stop()
    return findings


def _run_video_topbar_session(ctx) -> list[Finding]:
    lib, manifest = _ensure_fixture(ctx)
    video_article = manifest["video_article"]
    articles = manifest["articles"]
    article_plain = articles[1]["id"] if len(articles) > 1 else articles[0]["id"]
    session = AppSession(
        ctx,
        "m1-video-topbar",
        lib,
        spec=f"space=clips;open={video_article};state_delay_ms=250",
        settings={
            "space": "clips",
            "theme": "light",
            "gallery_inspector_open": False,
            "clips_inspector_open": False,
            "window_w": 1280,
            "window_h": 860,
        },
    )
    findings: list[Finding] = []
    try:
        session.start()
        session.wait(
            lambda s: s.get("reader_item") == video_article and s.get("reader_ready"),
            "视频文章就绪",
            timeout=20,
        )
        session.send(
            "video_play=first",
            wait=lambda s: bool((s.get("inline_video") or {}).get("active"))
            and bool(((s.get("inline_video") or {}).get("video_probe") or {}).get("size")),
            desc="原位视频挂载",
            timeout=12,
        )
        session.wait(
            lambda s: bool(((s.get("video_tasks") or {}).get("playback") or {}).get("playing"))
            and float(((s.get("video_tasks") or {}).get("playback") or {}).get("sec") or 0.0) >= 0.8,
            "视频播放推进到 0.8s",
            timeout=10,
        )
        timeline: list[dict] = []
        play_state = session.state()
        timeline.append({"label": "play", "state": play_state})
        topbar_states = [play_state]
        topbar_labels = ["video-play"]

        session.send(
            "video_menu=1",
            wait=lambda s: s.get("context_menu") == "inline-video",
            desc="视频 ··· 菜单",
            timeout=8,
        )
        time.sleep(0.2)
        menu_shot = session.screenshot("video-menu")
        menu_state = session.state()
        timeline.append({"label": "menu", "state": menu_state, "screenshot": str(menu_shot), "frame": {}})
        topbar_states.append(menu_state)
        topbar_labels.append("video-menu")
        findings.append(_shot_finding(menu_shot, "video.menu-shot", "视频菜单帧非空白"))
        findings.append(
            finding(
                "video.menu-layer",
                "视频 ··· 菜单真的被记录并保持帧可截",
                menu_state.get("context_menu") == "inline-video" and menu_shot.is_file(),
                f"context_menu={menu_state.get('context_menu')!r} probe={((menu_state.get('inline_video') or {}).get('video_probe'))}",
            )
        )
        session.send("context_menu=close", wait=lambda s: s.get("context_menu") is None, desc="关闭视频菜单")
        session.send("anno=open", wait=lambda s: bool(s.get("anno_open")), desc="视频中打开标注面板")
        time.sleep(0.35)
        anno_open_state = session.state()
        timeline.append({"label": "anno-open", "state": anno_open_state})
        topbar_states.append(anno_open_state)
        topbar_labels.append("video-anno-open")
        session.send("anno=close", wait=lambda s: not s.get("anno_open"), desc="视频中关闭标注面板")
        time.sleep(0.25)
        anno_close_state = session.state()
        timeline.append({"label": "anno-close", "state": anno_close_state})
        topbar_states.append(anno_close_state)
        topbar_labels.append("video-anno-close")

        before_top = int(session.state().get("reader_scroll_top") or 0)
        session.send("scroll_reader=520")
        try:
            scroll_state = session.wait(
                lambda s: int(s.get("reader_scroll_top") or 0) > before_top,
                "视频播放中滚动正文",
                timeout=5,
            )
            scrolled = True
        except TimeoutError:
            scroll_state = session.state()
            scrolled = False
        timeline.append({"label": "scroll", "state": scroll_state})
        topbar_states.append(scroll_state)
        topbar_labels.append("video-scroll")
        findings.append(
            finding(
                "video.scroll-reader",
                "视频播放中滚动正文实际推进",
                scrolled,
                f"reader_scroll_top {before_top} → {scroll_state.get('reader_scroll_top')}",
            )
        )
        findings.extend(
            assertions.check_video_interaction(
                timeline,
                menu_label="menu",
                anno_expect={"anno-open": True, "anno-close": False},
                min_progress_sec=0.3,
            )
        )
        findings.extend(
            assertions.check_topbar_lock(topbar_states, labels=topbar_labels, group_by="inspector_open")
        )

        # 反复开关信息栏/标注面板，校验顶栏坐标锁（同组比较 + 关闭恢复）。
        session.send("context_menu=close")
        session.send("anno=close")
        session.send("space=clips")
        session.send(
            f"open={article_plain}",
            wait=lambda s: s.get("reader_item") == article_plain and s.get("reader_ready"),
            desc="切到普通文章做面板开关",
            timeout=12,
        )
        session.wait(lambda s: not s.get("anno_open"), "标注面板收拢", timeout=5)
        time.sleep(0.45)
        states: list[dict] = []
        labels: list[str] = []
        states.append(session.state())
        labels.append("base")
        for cycle in (1, 2):
            session.send(
                "inspector=open",
                wait=lambda s: bool(s.get("inspector_open")),
                desc=f"展开信息栏 {cycle}",
            )
            time.sleep(0.75)
            states.append(session.state())
            labels.append(f"inspector-open-{cycle}")
            session.send(
                "inspector=close",
                wait=lambda s: not s.get("inspector_open"),
                desc=f"收起信息栏 {cycle}",
            )
            time.sleep(0.75)
            states.append(session.state())
            labels.append(f"inspector-close-{cycle}")
        for cycle in (1, 2):
            session.send(
                "anno=open",
                wait=lambda s: bool(s.get("anno_open")),
                desc=f"展开标注面板 {cycle}",
            )
            time.sleep(0.4)
            states.append(session.state())
            labels.append(f"anno-open-{cycle}")
            session.send(
                "anno=close",
                wait=lambda s: not s.get("anno_open"),
                desc=f"收起标注面板 {cycle}",
            )
            time.sleep(0.35)
            states.append(session.state())
            labels.append(f"anno-close-{cycle}")
        panel_locked = assertions.check_topbar_lock(states, labels=labels, group_by="inspector_open")
        findings.extend(panel_locked)
        findings.append(
            finding(
                "topbar.panel-recovery",
                "信息栏/标注面板开关后回到基线（关闭态坐标恢复）",
                not any(f.status == "fail" for f in panel_locked),
                "；".join(f"{f.id}:{f.status}" for f in panel_locked if f.status == "fail") or "关闭态与基线一致",
            )
        )
    except Exception as exc:  # noqa: BLE001
        findings.append(finding("video.exception", "视频交互/顶栏坐标锁真机执行", False, f"执行异常：{exc}"))
    finally:
        session.stop()
    return findings


def run_matrix1_gui(ctx) -> list[Finding]:
    out: list[Finding] = []

    def focus_runner(c):
        problem = _require_gui_platform()
        if problem is not None:
            return [problem]
        return _run_focus_session(c)

    def video_runner(c):
        problem = _require_gui_platform()
        if problem is not None:
            return [problem]
        return _run_video_topbar_session(c)

    out.extend(_cached(ctx, "m1-focus", focus_runner))
    out.extend(_cached(ctx, "m1-video-topbar", video_runner))
    return out


def run_core01_gui(ctx) -> list[Finding]:
    problem = _require_gui_platform()
    if problem is not None:
        return [problem]
    return _cached(ctx, "m1-focus", _run_focus_session)


def run_core02_gui(ctx) -> list[Finding]:
    problem = _require_gui_platform()
    if problem is not None:
        return [problem]
    return _cached(ctx, "m1-video-topbar", _run_video_topbar_session)


# ---------------------------------------------------------------------------
# 矩阵 2：真实量级缓存与闪烁（真机）
# ---------------------------------------------------------------------------


def _run_matrix2_session(ctx) -> list[Finding]:
    lib, manifest = _ensure_fixture(ctx)
    findings: list[Finding] = []
    article_ids = [item["id"] for item in manifest["articles"][:10]]
    for platform in ("xiaohongshu", "wechat"):
        ids = set(manifest.get("samples", {}).get(platform, []))
        findings.append(
            finding(
                f"m2.real.samples.{platform}",
                f"夹具挂载真实平台样本（{platform}）",
                bool(ids & set(article_ids)),
                f"{platform} 样本 {len(ids)} 篇，10 篇遍历覆盖 {len(ids & set(article_ids))} 篇",
            )
        )
    findings.append(
        finding(
            "m2.real.fixture-scale",
            "真实量级高分辨率多图夹具",
            len(manifest["gallery"]) >= 16
            and len(manifest["articles"]) >= 10
            and manifest["hero"] is not None,
            f"图库 {len(manifest['gallery'])}，最高分辨率大图 {manifest['hero']['width']}x{manifest['hero']['height']}，"
            f"多图文章 {len(manifest['articles'])} 篇（10 篇遍历）",
        )
    )
    session = AppSession(
        ctx,
        "m2-real",
        lib,
        spec="space=gallery;theme=light;state_delay_ms=250",
        settings={
            "space": "gallery",
            "theme": "light",
            "tile_scale": 300,
            "window_w": 1200,
            "window_h": 720,
            "gallery_inspector_open": False,
            "clips_inspector_open": False,
        },
    )
    try:
        session.start()
        session.wait(
            lambda s: s.get("space") == "gallery" and int(s.get("item_count") or 0) >= 16,
            "图库夹具挂载",
            timeout=25,
        )
        time.sleep(0.8)
        gallery_shot = session.screenshot("gallery-initial")
        findings.append(_shot_finding(gallery_shot, "m2.real.gallery-frame", "图库初始帧非空白"))
        baseline_state = session.state()

        session.send("scroll_list=520")
        before_state = session.wait(
            lambda s: float(((s.get("matrix") or {}).get("scroll") or {}).get("list_top") or 0.0) >= 120.0,
            "图库中段滚动",
            timeout=8,
        )
        target = float(((before_state.get("matrix") or {}).get("scroll") or {}).get("list_top") or 0.0)
        findings.append(
            finding(
                "m2.real.scroll-target",
                "图库中段滚动达到真实偏移",
                target >= 120.0,
                f"目标偏移 {target:.1f}px",
            )
        )
        scroll_shot = session.screenshot("gallery-scrolled")
        findings.append(_shot_finding(scroll_shot, "m2.real.scroll-frame", "图库中段帧非空白"))

        # 切到剪藏再切回图库：抓取首帧恢复探针与当前偏移。
        session.send(
            "space=clips",
            wait=lambda s: s.get("space") == "clips",
            desc="切到剪藏",
        )
        time.sleep(0.35)
        clips_shot = session.screenshot("clips-mid")
        findings.append(_shot_finding(clips_shot, "m2.real.clips-frame", "剪藏中段帧非空白"))
        session.send(
            "space=gallery",
            wait=lambda s: s.get("space") == "gallery"
            and ((s.get("matrix") or {}).get("scroll") or {}).get("restore") is not None,
            desc="切回图库首帧恢复探针",
            timeout=10,
        )
        return_state = session.state()
        time.sleep(0.25)
        settled_state = session.state()
        findings.extend(
            assertions.check_scroll_restore(before_state, [return_state, settled_state], target_top=target)
        )
        restore = ((return_state.get("matrix") or {}).get("scroll") or {}).get("restore") or {}
        first_top = restore.get("first_top")
        restore_target = restore.get("target")
        findings.append(
            finding(
                "m2.real.scroll-restore-probe",
                "切回图库首帧滚动偏移 = 目标偏移（layout 首帧探针）",
                isinstance(first_top, (int, float))
                and isinstance(restore_target, (int, float))
                and abs(float(restore_target) - target) <= 4.0
                and abs(float(first_top) - target) <= 4.0
                and float(first_top) > 4.0,
                f"target={restore_target} first_top={first_top} 期望≈{target:.1f}（0 偏移闪回会在此判失败）",
                {"restore": restore, "expected": target},
            )
        )
        return_shot = session.screenshot("gallery-returned")
        findings.append(_shot_finding(return_shot, "m2.real.return-frame", "切回图库帧非空白"))

        # 连续 10 篇多图剪藏（含小红书/公众号样本），打开快照滚动并抓帧。
        session.send(
            "space=clips",
            wait=lambda s: s.get("space") == "clips" and bool(s.get("item_ids")),
            desc="进入剪藏列表",
            timeout=12,
        )
        clip_states: list[dict] = []
        scrolled_clips = 0
        for idx, article_id in enumerate(article_ids):
            session.send(
                f"open={article_id}",
                wait=lambda s, aid=article_id: s.get("reader_ready") and s.get("reader_item") == aid,
                desc=f"打开多图剪藏 {article_id}",
                timeout=15,
            )
            session.send(
                "view=clean",
                wait=lambda s: s.get("reader_view") == "clean",
                desc="多图剪藏纯净阅读",
                timeout=10,
            )
            time.sleep(0.3)
            before_top = int(session.state().get("reader_scroll_top") or 0)
            session.send("scroll_reader=420")
            try:
                state = session.wait(
                    lambda s, before=before_top: int(s.get("reader_scroll_top") or 0) > before,
                    f"多图剪藏正文滚动 {article_id}",
                    timeout=4,
                )
                scrolled_clips += 1
            except TimeoutError:
                state = session.state()
            clip_states.append(state)
            if idx in (0, 3, 6, 9):
                shot = session.screenshot(f"clip-{idx:02d}-{article_id}")
                findings.append(
                    _shot_finding(shot, f"m2.real.clip-frame.{idx}", f"第 {idx + 1} 篇多图剪藏帧非空白")
                )
            findings.append(
                finding(
                    f"m2.real.clip-open.{idx}",
                    f"连续多图剪藏第 {idx + 1} 篇渲染就绪",
                    bool(state.get("reader_ready")) and state.get("reader_item") == article_id,
                    f"{article_id} view={state.get('reader_view')} scroll_top={state.get('reader_scroll_top')}",
                )
            )
        findings.append(
            finding(
                "m2.real.clip-scrolls",
                "多图剪藏正文真实滚动生效",
                scrolled_clips >= 8,
                f"{scrolled_clips}/10 篇正文滚动条目索引前进",
            )
        )
        after_clips = clip_states[-1] if clip_states else session.state()

        # 大图快看（真实 3600×2400 图）与缓存保护项淘汰=0。
        session.send(
            "space=gallery",
            wait=lambda s: s.get("space") == "gallery" and manifest["hero"]["id"] in (s.get("item_ids") or []),
            desc="回到图库",
            timeout=12,
        )
        session.send(
            f"open={manifest['hero']['id']}",
            wait=lambda s: manifest["hero"]["id"] in (s.get("selection_ids") or []),
            desc="选中大图夹具",
            timeout=10,
        )
        session.send(
            "preview=selected",
            wait=lambda s: s.get("overlay") in ("quicklook", "detail")
            and s.get("overlay_item") == manifest["hero"]["id"],
            desc="打开大图快看",
            timeout=12,
        )
        time.sleep(0.5)
        hero_shot = session.screenshot("hero-quicklook")
        findings.append(_shot_finding(hero_shot, "m2.real.hero-frame", "3600×2400 大图快看帧非空白"))
        session.send("preview=close", wait=lambda s: s.get("overlay") is None, desc="关闭大图快看")
        time.sleep(0.35)
        final_state = session.state()
        findings.extend(assertions.check_cache_no_protected_evictions(baseline_state, final_state))
        findings.extend(assertions.check_cache_no_protected_evictions(baseline_state, after_clips))
        findings.append(
            finding(
                "m2.real.icloud-quicklook",
                "大图 / iCloud 快看",
                None,
                "本机夹具仅覆盖本地大图快看；iCloud 快看需 macOS Photos 授权与真实图库（平台可选 skip，等待夜间闭环授权，不计入通过）",
                optional=True,
            )
        )
        blank_paths = []
        for shot in session.shots:
            stats = fixtures.analyze_frame(shot)
            if stats["blank"]:
                blank_paths.append(shot.name)
        findings.append(
            finding(
                "m2.real.frames-blank",
                "连续抓帧无异常空白帧",
                not blank_paths,
                f"共检查 {len(session.shots)} 张真实窗口截图，空白帧 {blank_paths or '0'}",
            )
        )
    except Exception as exc:  # noqa: BLE001
        findings.append(finding("m2.real.exception", "矩阵 2 真机执行", False, f"执行异常：{exc}"))
        try:
            shot = session.screenshot("m2-failure")
            findings.append(_shot_finding(shot, "m2.real.failure-shot", "失败现场帧非空白"))
        except Exception:  # noqa: BLE001
            pass
    finally:
        session.stop()
    return findings


def run_matrix2_gui(ctx) -> list[Finding]:
    problem = _require_gui_platform()
    if problem is not None:
        return [problem]
    return _cached(ctx, "m2-real", _run_matrix2_session)


def run_core03_gui(ctx) -> list[Finding]:
    problem = _require_gui_platform()
    if problem is not None:
        return [problem]
    return _cached(ctx, "m2-real", _run_matrix2_session)


# ---------------------------------------------------------------------------
# 矩阵 3：几何与主题适配（真机 8 组合 × 9 场景）
# ---------------------------------------------------------------------------


def _scene_by_id(scene_id: str) -> dict:
    return next(s for s in catalog.GEOMETRY_SCENES if s["id"] == scene_id)


def _run_matrix3_session(ctx) -> list[Finding]:
    lib, manifest = _ensure_fixture(ctx)
    findings: list[Finding] = []
    findings.append(
        finding(
            "m3.real.icloud",
            "iCloud 详情顶栏",
            None,
            "iCloud 详情顶栏需 macOS Photos 授权与真实图库；平台可选 skip（等待夜间闭环授权，不伪装通过）",
            optional=True,
        )
    )
    articles = manifest["articles"]
    article_plain = articles[1]["id"] if len(articles) > 1 else articles[0]["id"]
    article_ann = articles[2]["id"] if len(articles) > 2 else articles[0]["id"]
    video_article = manifest["video_article"]
    gallery_shots: dict[str, Path] = {}
    supported_platform = _platform() in ("win32", "darwin")

    for combo in catalog.geometry_combos():
        combo_id = combo["id"]
        width = int(combo["width"])
        height = 900
        theme = combo["theme"]
        material = combo["material"]
        settings = {
            "space": "gallery",
            "theme": theme,
            "translucent_glass": material == "glass",
            "gallery_inspector_open": True,
            "clips_inspector_open": False,
            "window_w": width,
            "window_h": height,
            "window_x": 25,
            "window_y": 25,
        }
        session = AppSession(
            ctx,
            f"m3-{combo_id}",
            lib,
            spec=f"space=gallery;theme={theme};state_delay_ms=250",
            settings=settings,
        )
        try:
            initial = session.start()
            vw = float(((initial.get("viewport") or {}).get("w")) or 0.0)
            if abs(vw - width) > 8.0:
                session.send(
                    f"window={width}x{height}",
                    wait=lambda s, w=width: abs(float(((s.get("viewport") or {}).get("w")) or 0.0) - w) <= 8.0,
                    desc=f"{combo_id} 窗口宽度 {width}",
                    timeout=8,
                )
            session.wait(
                lambda s: s.get("space") == "gallery" and int(s.get("total") or 0) >= 1,
                "图库场景就绪",
            )
            time.sleep(0.45)
            base_state = session.state()
            render = ((base_state.get("matrix") or {}).get("render") or {})
            theme_ok = base_state.get("theme") == theme and render.get("theme") == theme
            material_ok = bool(render.get("translucent_glass")) == (material == "glass")
            glass_supported = bool(render.get("glass_supported"))
            glass_ok = bool(render.get("glass")) == (material == "glass" and glass_supported)
            findings.append(
                finding(
                    f"m3.real.{combo_id}.render",
                    f"{combo_id} 主题与材质真实生效",
                    theme_ok and material_ok and glass_ok,
                    f"state.theme={base_state.get('theme')!r} render={render}",
                )
            )
            if material == "glass":
                findings.append(
                    finding(
                        f"m3.real.{combo_id}.glass-supported",
                        f"{combo_id} 玻璃材质平台支持",
                        True if glass_supported else (False if supported_platform else None),
                        f"glass_supported={glass_supported} platform={_platform()}",
                        optional=not supported_platform and not glass_supported,
                    )
                )

            def scene_state(scene_id: str) -> dict:
                session.reset_overlays()
                if scene_id == "gallery":
                    session.send("space=gallery", wait=lambda s: s.get("space") == "gallery" and bool(s.get("item_ids")), desc="gallery")
                    time.sleep(0.45)
                elif scene_id == "clips-reader":
                    session.send("space=clips", wait=lambda s: s.get("space") == "clips" and bool(s.get("item_ids")), desc="clips")
                    session.send(
                        f"open={article_plain}",
                        wait=lambda s: s.get("reader_ready") and s.get("reader_item") == article_plain,
                        desc="clips 打开文章",
                        timeout=15,
                    )
                    session.send("view=clean")
                    time.sleep(0.45)
                elif scene_id == "snapshot":
                    session.send("space=clips", wait=lambda s: s.get("space") == "clips" and bool(s.get("item_ids")), desc="snapshot space")
                    session.send(
                        f"open={article_plain}",
                        wait=lambda s: s.get("reader_ready") and s.get("reader_item") == article_plain,
                        desc="snapshot 打开文章",
                        timeout=15,
                    )
                    session.send(
                        "view=snapshot",
                        wait=lambda s: s.get("reader_view") == "snapshot" and s.get("snapshot_state") == "Ready",
                        desc="snapshot Ready",
                        timeout=20,
                    )
                    time.sleep(0.45)
                elif scene_id == "date-filter":
                    session.send("space=gallery", wait=lambda s: s.get("space") == "gallery" and bool(s.get("item_ids")), desc="date gallery")
                    session.send(
                        "popup=filter",
                        wait=lambda s: s.get("popup") == "filter",
                        desc="日期筛选弹层",
                        timeout=8,
                    )
                    time.sleep(0.35)
                elif scene_id == "annotation-panel":
                    session.send("space=clips", wait=lambda s: s.get("space") == "clips" and bool(s.get("item_ids")), desc="anno clips")
                    session.send(
                        f"open={article_ann}",
                        wait=lambda s: s.get("reader_ready") and s.get("reader_item") == article_ann,
                        desc="anno 打开文章",
                        timeout=15,
                    )
                    session.send("anno=open", wait=lambda s: bool(s.get("anno_open")), desc="展开标注面板")
                    time.sleep(0.4)
                elif scene_id == "video-menu":
                    session.send("space=clips", wait=lambda s: s.get("space") == "clips" and bool(s.get("item_ids")), desc="video clips")
                    session.send(
                        f"open={video_article}",
                        wait=lambda s: s.get("reader_ready") and s.get("reader_item") == video_article,
                        desc="video 打开文章",
                        timeout=15,
                    )
                    session.send(
                        "video_play=first",
                        wait=lambda s: bool((s.get("inline_video") or {}).get("active")),
                        desc="video 启动",
                        timeout=12,
                    )
                    session.wait(
                        lambda s: bool(((s.get("video_tasks") or {}).get("playback") or {}).get("playing")),
                        "video 播放",
                        timeout=10,
                    )
                    session.send(
                        "video_menu=1",
                        wait=lambda s: s.get("context_menu") == "inline-video",
                        desc="video 菜单",
                        timeout=8,
                    )
                    time.sleep(0.3)
                elif scene_id == "settings-disk-space":
                    session.send("space=gallery", wait=lambda s: s.get("space") == "gallery" and bool(s.get("item_ids")), desc="settings gallery")
                    session.send(
                        "settings=storage",
                        wait=lambda s: bool(s.get("settings_open")) and s.get("settings_tab") == "storage",
                        desc="设置存储页",
                        timeout=8,
                    )
                    time.sleep(0.45)
                return session.state()

            for scene in catalog.GEOMETRY_SCENES:
                scene_id = scene["id"]
                if scene_id in ("icloud-detail-header", "empty-two-pane"):
                    continue
                try:
                    state = scene_state(scene_id)
                    png = session.screenshot(f"{combo_id}-{scene_id}")
                    results = assertions.check_geometry_scene(state, scene)
                    fails = [item for item in results if item.status == "fail"]
                    shot_stats = fixtures.analyze_frame(png)
                    shot_ok = (
                        png.stat().st_size >= 10_000
                        and shot_stats["width"] >= 800
                        and shot_stats["height"] >= 500
                        and not shot_stats["blank"]
                    )
                    detail = (
                        f"几何 {len(results) - len(fails)}/{len(results)} 通过；"
                        f"截图 {shot_stats['width']}x{shot_stats['height']} mean={shot_stats['mean']} std={shot_stats['std']}"
                    )
                    if fails:
                        detail = "；".join(f"{f.id}: {f.detail}" for f in fails[:3]) + f"；{detail}"
                    findings.append(
                        finding(
                            f"m3.real.{combo_id}.{scene_id}",
                            f"{combo_id} / {scene['title']}",
                            not fails and shot_ok,
                            detail,
                            {
                                "screenshot": str(png),
                                "viewport": state.get("viewport"),
                                "failures": [f.to_dict() for f in fails],
                                "optional_skips": [f.detail for f in results if f.status == "skip"],
                            },
                        )
                    )
                    if scene_id == "gallery":
                        gallery_shots[f"{width}-{material}-{theme}"] = png
                except Exception as exc:  # noqa: BLE001
                    findings.append(
                        finding(
                            f"m3.real.{combo_id}.{scene_id}",
                            f"{combo_id} / {scene['title']}",
                            False,
                            f"真机场景异常：{exc}",
                        )
                    )
            session.reset_overlays()
        except Exception as exc:  # noqa: BLE001
            findings.append(
                finding(f"m3.real.{combo_id}.session", f"{combo_id} 真机会话", False, f"执行异常：{exc}")
            )
        finally:
            session.stop()

        # 空态双栏（独立空库 + 同一组合配置）
        empty_lib = ctx.work_dir / "gui" / f"empty-{combo_id}"
        if empty_lib.exists():
            shutil.rmtree(empty_lib)
        fixtures.generate_empty_library(empty_lib)
        empty_session = AppSession(
            ctx,
            f"m3-empty-{combo_id}",
            empty_lib,
            spec=f"space=gallery;theme={theme};state_delay_ms=250",
            settings=settings,
        )
        try:
            empty_session.start()
            empty_session.wait(lambda s: s.get("total") == 0, "空库就绪", timeout=15)
            vw = float(((empty_session.read_state() or {}).get("viewport") or {}).get("w") or 0.0)
            if abs(vw - width) > 8.0:
                empty_session.send(
                    f"window={width}x{height}",
                    wait=lambda s, w=width: abs(float(((s.get("viewport") or {}).get("w")) or 0.0) - w) <= 8.0,
                    desc=f"空态窗口宽度 {width}",
                    timeout=8,
                )
            time.sleep(0.4)
            state = empty_session.state()
            png = empty_session.screenshot(f"{combo_id}-empty-two-pane")
            scene = _scene_by_id("empty-two-pane")
            results = assertions.check_geometry_scene(state, scene)
            fails = [item for item in results if item.status == "fail"]
            shot_stats = fixtures.analyze_frame(png)
            shot_ok = (
                png.stat().st_size >= 10_000
                and shot_stats["width"] >= 800
                and shot_stats["height"] >= 500
                and not shot_stats["blank"]
            )
            detail = (
                f"total={state.get('total')} 几何 {len(results) - len(fails)}/{len(results)} 通过；"
                f"截图 {shot_stats['width']}x{shot_stats['height']}"
            )
            if fails:
                detail = "；".join(f"{f.id}: {f.detail}" for f in fails[:3]) + f"；{detail}"
            findings.append(
                finding(
                    f"m3.real.{combo_id}.empty-two-pane",
                    f"{combo_id} / 空态双栏",
                    not fails and shot_ok,
                    detail,
                    {"screenshot": str(png), "failures": [f.to_dict() for f in fails]},
                )
            )
        except Exception as exc:  # noqa: BLE001
            findings.append(
                finding(
                    f"m3.real.{combo_id}.empty-two-pane",
                    f"{combo_id} / 空态双栏",
                    False,
                    f"真机空库场景异常：{exc}",
                )
            )
        finally:
            empty_session.stop()

    # 浅色/深色真实截图像素亮度差（同窗宽同材质）。
    for width in catalog.GEOMETRY_WIDTHS:
        for material in catalog.GEOMETRY_MATERIALS:
            light = gallery_shots.get(f"{width}-{material}-light")
            dark = gallery_shots.get(f"{width}-{material}-dark")
            if not light or not dark:
                findings.append(
                    finding(
                        f"m3.real.luma.{width}-{material}",
                        f"{width} / {material} 浅深色亮度差",
                        False,
                        "缺少浅色或深色真实截图",
                    )
                )
                continue
            luma = assertions.check_theme_luma(str(light), str(dark))
            for item in luma:
                findings.append(
                    Finding(
                        f"m3.real.luma.{width}-{material}.{item.id}",
                        f"{width} / {material} {item.title}",
                        item.status,
                        item.detail,
                        item.data,
                    )
                )
    return findings


def run_matrix3_gui(ctx) -> list[Finding]:
    problem = _require_gui_platform()
    if problem is not None:
        return [problem]
    return _cached(ctx, "m3-real", _run_matrix3_session)


def run_core04_gui(ctx) -> list[Finding]:
    problem = _require_gui_platform()
    if problem is not None:
        return [problem]
    return _cached(ctx, "m3-real", _run_matrix3_session)
