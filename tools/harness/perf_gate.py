#!/usr/bin/env python3
"""矩阵核心回归与性能红线评估（纯标准库，可离线自测）。

阈值写在 `tools/harness/thresholds.json`：按平台与 CI 环境给容差，避免慢机器/慢 CI
被误伤；可消费 `tools/perf` 产出的 metrics.json 或矩阵剧本报告里的帧/耗时样本。

用法：
  python tools/harness/perf_gate.py --self-test
  python tools/harness/perf_gate.py --report <matrix-report.json> [--platform win32] [--ci]
  python tools/harness/perf_gate.py --perf-report <tools/perf metrics.json> [--mode smoke]
"""

from __future__ import annotations

import argparse
import json
import math
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_THRESHOLDS = Path(__file__).resolve().parent / "thresholds.json"
FRAME_DT_RE = re.compile(r"^FRAME_DT\s+([0-9]+(?:\.[0-9]+)?)\s*$")
BOOT_RE = re.compile(r"^BOOT\s+([A-Za-z0-9_-]+)\s+([0-9]+(?:\.[0-9]+)?)ms\s*$")


class PerfConfigError(RuntimeError):
    pass


def load_thresholds(path: Path = DEFAULT_THRESHOLDS) -> dict:
    try:
        data = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise PerfConfigError(f"无法读取性能阈值文件 {path}: {exc}") from exc
    if not isinstance(data.get("modes"), dict):
        raise PerfConfigError(f"阈值文件缺少 modes：{path}")
    return data


def tolerance_pct(config: dict, platform: str, *, ci: bool = False, override: float | None = None) -> float:
    if override is not None:
        return max(0.0, float(override))
    platform_map = config.get("platform_tolerance_pct") or {}
    pct = float(platform_map.get(platform, platform_map.get("default", 30)))
    if ci:
        pct += float(config.get("ci_extra_tolerance_pct", 50))
    return pct


def effective_limits(
    config: dict,
    mode: str = "smoke",
    *,
    platform: str | None = None,
    ci: bool = False,
    override_tolerance_pct: float | None = None,
) -> tuple[dict[str, dict], dict]:
    platform = platform or sys.platform
    modes = config.get("modes") or {}
    if mode not in modes:
        raise PerfConfigError(f"阈值文件缺少档位 {mode!r}（可选：{', '.join(sorted(modes))}）")
    pct = tolerance_pct(config, platform, ci=ci, override=override_tolerance_pct)
    factor = 1.0 + pct / 100.0
    limits: dict[str, dict] = {}
    for key, rule in modes[mode].items():
        item = {"required": bool(rule.get("required", False)), "unit": rule.get("unit", "")}
        if rule.get("max") is not None:
            item["max"] = round(float(rule["max"]) * factor, 3)
            item["base_max"] = rule["max"]
        if rule.get("min") is not None:
            item["min"] = round(float(rule["min"]) / factor, 6)
            item["base_min"] = rule["min"]
        limits[key] = item
    return limits, {"platform": platform, "ci": ci, "tolerance_pct": pct, "factor": round(factor, 4), "mode": mode}


def p95(values: list[float]) -> float | None:
    """最近秩法 p95（确定性、不插值）。"""
    cleaned = sorted(float(v) for v in values if isinstance(v, (int, float)) and math.isfinite(v))
    if not cleaned:
        return None
    index = max(0, math.ceil(0.95 * len(cleaned)) - 1)
    return cleaned[min(index, len(cleaned) - 1)]


def parse_frame_dt(text: str) -> dict:
    frames: list[float] = []
    boots: dict[str, float] = {}
    for line in text.splitlines():
        match = FRAME_DT_RE.match(line.strip())
        if match:
            frames.append(float(match.group(1)))
            continue
        boot = BOOT_RE.match(line.strip())
        if boot:
            boots[boot.group(1)] = float(boot.group(2))
    return {"frames": frames, "boots": boots}


def metrics_from_harness_report(report: dict) -> dict[str, float]:
    """从矩阵/剧本报告收集帧间隔与耗时样本（兼容 metrics 显式字段与 logs 里的 FRAME_DT）。"""
    metrics: dict[str, float] = {}
    if not isinstance(report, dict):
        return metrics
    explicit = report.get("metrics")
    if isinstance(explicit, dict):
        for key, value in explicit.items():
            if isinstance(value, (int, float)):
                metrics[key] = float(value)
    frame_samples: list[float] = []
    scroll_samples: list[float] = []
    for step in report.get("steps") or []:
        reply = step.get("reply") if isinstance(step, dict) else None
        if isinstance(reply, dict):
            bench = reply.get("bench")
            if isinstance(bench, str) and bench.startswith("scroll") and "since_last_ms" in reply:
                scroll_samples.append(float(reply["since_last_ms"]))
    for source in (report.get("log_text"), report.get("stdout"), report.get("logs")):
        if isinstance(source, str):
            parsed = parse_frame_dt(source)
            frame_samples.extend(parsed["frames"])
            boots = parsed["boots"]
            for key, value in boots.items():
                if key.lower() in ("warm", "first_frame", "opened", "ready"):
                    metrics.setdefault(f"boot_{key.lower()}_ms", value)
        elif isinstance(source, list):
            parsed = parse_frame_dt("\n".join(str(x) for x in source))
            frame_samples.extend(parsed["frames"])
    for step in report.get("steps") or []:
        logs = step.get("logs") if isinstance(step, dict) else None
        if isinstance(logs, list):
            parsed = parse_frame_dt("\n".join(str(x) for x in logs))
            frame_samples.extend(parsed["frames"])
            for key, value in parsed["boots"].items():
                if key.lower() in ("warm", "first_frame", "opened", "ready"):
                    metrics.setdefault(f"boot_{key.lower()}_ms", value)
    if frame_samples:
        metrics["frame_interval_p95_ms"] = round(p95(frame_samples) or 0.0, 3)
    if scroll_samples:
        metrics["scroll_response_p95_ms"] = round(p95(scroll_samples) or 0.0, 3)
    return metrics


def metrics_from_perf_report(report: dict) -> dict[str, float]:
    """把 tools/perf 的 metrics.json 映射到矩阵性能红线指标。"""
    raw = report.get("metrics") if isinstance(report, dict) else None
    if not isinstance(raw, dict):
        return {}
    values: dict[str, float] = {}

    def value_of(entry) -> float | None:
        if isinstance(entry, dict):
            val = entry.get("value")
            return float(val) if isinstance(val, (int, float)) else None
        return float(entry) if isinstance(entry, (int, float)) else None

    if (v := value_of(raw.get("open.warm_ms"))) is not None:
        values["startup_warm_open_ms"] = v
    query_values = [
        value_of(entry)
        for key, entry in raw.items()
        if key.startswith("query.") and key.endswith(".p95_ms")
    ]
    query_clean = [v for v in query_values if v is not None]
    if query_clean:
        values["filter_query_p95_ms"] = max(query_clean)
    if (v := value_of(raw.get("scene.reader-scroll.article_first_open_ms"))) is not None:
        values["article_first_open_ms"] = v
    if "frame_interval_p95_ms" in raw:
        if (v := value_of(raw["frame_interval_p95_ms"])) is not None:
            values["frame_interval_p95_ms"] = v
    return values


def merge_metrics(*sources: dict) -> dict[str, float]:
    merged: dict[str, float] = {}
    for source in sources:
        if isinstance(source, dict):
            for key, value in source.items():
                if isinstance(value, (int, float)):
                    merged[key] = float(value)
    return merged


def evaluate(
    metrics: dict[str, float],
    config: dict,
    *,
    mode: str = "smoke",
    platform: str | None = None,
    ci: bool = False,
    override_tolerance_pct: float | None = None,
) -> dict:
    limits, env = effective_limits(
        config,
        mode,
        platform=platform,
        ci=ci,
        override_tolerance_pct=override_tolerance_pct,
    )
    rows: list[dict] = []
    violations: list[str] = []
    skipped: list[str] = []
    for key, limit in limits.items():
        raw = metrics.get(key)
        if raw is None:
            if limit.get("required"):
                status = "missing"
                violations.append(f"{key}: 缺测（必需指标）")
            else:
                status = "skip"
                skipped.append(key)
            rows.append({"metric": key, "value": None, "status": status, "limit": limit})
            continue
        value = float(raw)
        ok = True
        if limit.get("max") is not None and value > limit["max"]:
            ok = False
        if limit.get("min") is not None and value < limit["min"]:
            ok = False
        status = "pass" if ok else "fail"
        rows.append({"metric": key, "value": round(value, 3), "status": status, "limit": limit})
        if not ok:
            bounds = []
            if limit.get("max") is not None:
                bounds.append(f"≤ {limit['max']:g}{limit.get('unit', '')}")
            if limit.get("min") is not None:
                bounds.append(f"≥ {limit['min']:g}{limit.get('unit', '')}")
            violations.append(f"{key}: 实测 {value:g} 超出 {' / '.join(bounds)}")
    return {
        "ok": not violations,
        "environment": env,
        "rows": rows,
        "violations": violations,
        "skipped": skipped,
    }


def self_test() -> int:
    import tempfile

    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

    with tempfile.TemporaryDirectory(prefix="fullfold-perf-selftest-") as tmp:
        config_path = Path(tmp) / "thresholds.json"
        config_path.write_text(
            json.dumps(
                {
                    "schema_version": 1,
                    "platform_tolerance_pct": {"darwin": 0, "win32": 50, "linux": 100},
                    "ci_extra_tolerance_pct": 50,
                    "modes": {
                        "smoke": {
                            "frame_interval_p95_ms": {"max": 40},
                            "startup_warm_open_ms": {"max": 100, "required": True},
                            "idle_cpu_pct": {"max": 8},
                        }
                    },
                }
            ),
            encoding="utf-8",
        )
        config = load_thresholds(config_path)
        expect("mac 标准差值为 0%", tolerance_pct(config, "darwin", ci=False) == 0)
        expect("win32 容差 50%", tolerance_pct(config, "win32", ci=False) == 50)
        expect("CI 追加 50% 容差", tolerance_pct(config, "win32", ci=True) == 100)
        limits, env = effective_limits(config, "smoke", platform="darwin", ci=False)
        expect("mac effective 阈值不放宽", limits["frame_interval_p95_ms"]["max"] == 40)
        win_limits, _ = effective_limits(config, "smoke", platform="win32", ci=False)
        expect("win effective 阈值放宽到 60", win_limits["frame_interval_p95_ms"]["max"] == 60)
        ci_limits, _ = effective_limits(config, "smoke", platform="win32", ci=True)
        expect("CI 阈值放宽到 80", ci_limits["frame_interval_p95_ms"]["max"] == 80)

        ok = evaluate({"frame_interval_p95_ms": 35, "startup_warm_open_ms": 80}, config, platform="darwin")
        expect("达标通过", ok["ok"])
        fail = evaluate({"frame_interval_p95_ms": 41, "startup_warm_open_ms": 80}, config, platform="darwin")
        expect("超标失败", not fail["ok"] and any("frame_interval_p95_ms" in v for v in fail["violations"]))
        slow_win = evaluate({"frame_interval_p95_ms": 55, "startup_warm_open_ms": 80}, config, platform="win32")
        expect("慢平台在容差内不误伤", slow_win["ok"])
        missing = evaluate({"frame_interval_p95_ms": 10}, config, platform="darwin")
        expect("必需指标缺测失败", not missing["ok"] and any("startup_warm_open_ms" in v for v in missing["violations"]))
        optional = evaluate({"startup_warm_open_ms": 90}, config, platform="darwin")
        expect("非必需缺测只跳过", optional["ok"] and "idle_cpu_pct" in optional["skipped"])

        expect("p95 最近秩法", p95([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 100]) == 19.0)
        expect("p95 空列表返回 None", p95([]) is None)
        parsed = parse_frame_dt("FRAME_DT 16.666\nBOOT first_frame 420ms\nnoise\nFRAME_DT 33.3\n")
        expect("FRAME_DT/BOOT 解析", parsed["frames"] == [16.666, 33.3] and parsed["boots"]["first_frame"] == 420)
        harness_metrics = metrics_from_harness_report(
            {"steps": [{"reply": {"bench": "scroll-mid", "since_last_ms": 42}}, {"logs": ["FRAME_DT 17.0", "FRAME_DT 50.0"]}]}
        )
        expect(
            "harness 报告提取帧间隔与滚动耗时",
            harness_metrics.get("frame_interval_p95_ms") == 50.0
            and harness_metrics.get("scroll_response_p95_ms") == 42.0,
        )
        perf_metrics = metrics_from_perf_report(
            {
                "metrics": {
                    "open.warm_ms": {"value": 66},
                    "query.中文两字 风景.p95_ms": {"value": 120},
                    "query.中文四字 海边日落.p95_ms": {"value": 45},
                    "scene.reader-scroll.article_first_open_ms": {"value": 1200},
                }
            }
        )
        expect(
            "tools/perf metrics 映射",
            perf_metrics
            == {
                "startup_warm_open_ms": 66.0,
                "filter_query_p95_ms": 120.0,
                "article_first_open_ms": 1200.0,
            },
        )
        expect("环境信息带容差", env["tolerance_pct"] == 0 and env["mode"] == "smoke")

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项", file=sys.stderr)
        return 1
    print(f"perf_gate 自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 矩阵性能红线评估")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--thresholds", type=Path, default=DEFAULT_THRESHOLDS)
    parser.add_argument("--mode", choices=["smoke", "full"], default="smoke")
    parser.add_argument("--platform", default=None)
    parser.add_argument("--ci", action="store_true")
    parser.add_argument("--tolerance-pct", type=float, default=None)
    parser.add_argument("--report", type=Path, help="矩阵/剧本 report.json")
    parser.add_argument("--perf-report", type=Path, help="tools/perf metrics.json")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    if not args.report and not args.perf_report:
        parser.print_help(sys.stderr)
        return 2
    try:
        config = load_thresholds(args.thresholds)
    except PerfConfigError as exc:
        print(str(exc), file=sys.stderr)
        return 2
    metrics: dict[str, float] = {}
    if args.report:
        metrics = merge_metrics(metrics, metrics_from_harness_report(json.loads(args.report.read_text(encoding="utf-8"))))
    if args.perf_report:
        metrics = merge_metrics(
            metrics, metrics_from_perf_report(json.loads(args.perf_report.read_text(encoding="utf-8")))
        )
    report = evaluate(
        metrics,
        config,
        mode=args.mode,
        platform=args.platform,
        ci=args.ci,
        override_tolerance_pct=args.tolerance_pct,
    )
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(f"性能红线（{report['environment']['mode']} · {report['environment']['platform']} · 容差 {report['environment']['tolerance_pct']}%）")
        for row in report["rows"]:
            limit = row["limit"]
            bound = f"≤{limit.get('max')}" if limit.get("max") is not None else f"≥{limit.get('min')}"
            print(f"  {row['status']:7} {row['metric']}: {row['value']} ({bound}{limit.get('unit', '')})")
        for violation in report["violations"]:
            print(f"  ✗ {violation}", file=sys.stderr)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
