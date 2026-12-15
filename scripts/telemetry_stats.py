#!/usr/bin/env python3
"""查看 Fullfold 匿名每日统计与更新检查聚合数据。

用法：
  # 必填：Worker Secret 里配置的 STATS_READ_TOKEN（只从环境变量读取，不接受命令行明文）
  export FULLFOLD_STATS_TOKEN="..."

  # 可选：自定义接口地址（默认 https://api.fullfold.xyz/v1/stats）
  export FULLFOLD_STATS_URL="https://api.fullfold.xyz/v1/stats"

  python3 scripts/telemetry_stats.py
  python3 scripts/telemetry_stats.py --json   # 直接打印原始 JSON

只读接口，不修改任何数据；脚本只发送 Bearer Token，不记录、不打印 Token。
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.error
import urllib.request
from typing import Any

DEFAULT_URL = "https://api.fullfold.xyz/v1/stats"
TOKEN_ENV = "FULLFOLD_STATS_TOKEN"
URL_ENV = "FULLFOLD_STATS_URL"
TIMEOUT_SECS = 15

COUNTER_LABELS = [
    ("app_open", "每日打开"),
    ("clip_save", "保存剪藏"),
    ("image_save", "保存图片"),
    ("export_quiet", "导出到 Quiet"),
    ("export_obsidian", "导出到 Obsidian"),
    ("external_vault_open", "打开外部仓库"),
    ("search_open", "打开全局搜索"),
]


def fetch_stats(url: str, token: str) -> dict[str, Any]:
    request = urllib.request.Request(
        url,
        headers={
            "Authorization": f"Bearer {token}",
            "Accept": "application/json",
            "User-Agent": "Fullfold-Telemetry-Stats/1",
        },
        method="GET",
    )
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECS) as response:
            raw = response.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as exc:
        if exc.code == 401:
            raise RuntimeError("鉴权失败（401）：请检查 FULLFOLD_STATS_TOKEN 是否与 Worker Secret 一致") from exc
        if exc.code == 503:
            raise RuntimeError("服务端尚未配置 STATS_READ_TOKEN（503）") from exc
        detail = ""
        try:
            detail = exc.read().decode("utf-8", errors="replace")[:200]
        except OSError:
            pass
        raise RuntimeError(f"请求失败（HTTP {exc.code}）{('：' + detail) if detail else ''}") from exc
    except urllib.error.URLError as exc:
        raise RuntimeError(f"连接不上统计接口：{exc.reason}") from exc
    except TimeoutError as exc:
        raise RuntimeError("请求统计接口超时") from exc
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise RuntimeError(f"接口返回的不是合法 JSON：{exc}") from exc
    if not isinstance(data, dict):
        raise RuntimeError("接口返回结构异常：顶层不是 JSON 对象")
    return data


def fmt_rate(rate: Any) -> str:
    if rate is None:
        return "—"
    try:
        return f"{float(rate) * 100:.1f}%"
    except (TypeError, ValueError):
        return "—"


def fmt_int(value: Any) -> str:
    try:
        return f"{int(value):,}"
    except (TypeError, ValueError):
        return "0"


def print_table(headers: list[str], rows: list[list[str]], indent: str = "") -> None:
    if not rows:
        print(f"{indent}（暂无数据）")
        return
    widths = [len(h) for h in headers]
    for row in rows:
        for i, cell in enumerate(row):
            widths[i] = max(widths[i], len(cell))
    line = "  ".join(h.ljust(widths[i]) for i, h in enumerate(headers))
    print(f"{indent}{line}")
    print(f"{indent}" + "  ".join("-" * w for w in widths))
    for row in rows:
        print(f"{indent}" + "  ".join(cell.ljust(widths[i]) for i, cell in enumerate(row)))


def render(data: dict[str, Any]) -> None:
    day = data.get("day", "?")
    window = data.get("window_days", 30)
    print(f"Fullfold 匿名使用统计 · 数据日 {day} · 近 {window} 天")
    print("=" * 56)

    active = data.get("active") or {}
    print("\n[活跃用户]")
    print(
        f"  今日 DAU：{fmt_int(active.get('dau_today'))}    "
        f"7 日 WAU：{fmt_int(active.get('wau_7d'))}    "
        f"30 日 MAU：{fmt_int(active.get('mau_30d'))}"
    )

    dau = data.get("dau_30d") or []
    print("\n[近 30 天日活]")
    peak = max((int(row.get("dau") or 0) for row in dau), default=0)
    rows: list[list[str]] = []
    for row in dau:
        count = int(row.get("dau") or 0)
        bar_len = 0 if peak <= 0 else round(count * 20 / peak)
        rows.append([str(row.get("day", "")), fmt_int(count), "█" * bar_len])
    print_table(["日期", "DAU", "趋势"], rows, indent="  ")

    retention = data.get("retention") or {}
    print("\n[留存率]")
    retention_rows = []
    for key, label in [("next_day", "次日"), ("day_7", "7 日"), ("day_30", "30 日")]:
        cell = retention.get(key) or {}
        retention_rows.append(
            [
                label,
                fmt_int(cell.get("returned")),
                fmt_int(cell.get("eligible")),
                fmt_rate(cell.get("rate")),
            ]
        )
    print_table(["窗口", "回访", "可观察队列", "留存率"], retention_rows, indent="  ")

    distributions = data.get("distributions") or {}
    print("\n[系统 / 架构 / 版本 / 语言分布（近 30 天独立 install 数）]")
    for title, key in [("系统", "os"), ("架构", "arch"), ("版本", "version"), ("语言", "locale")]:
        items = distributions.get(key) or []
        rows = [[str(item.get("value", "")), fmt_int(item.get("installs"))] for item in items]
        print(f"  · {title}")
        print_table(["取值", "用户数"], rows, indent="    ")

    feature_counts = data.get("feature_counts") or {}
    print("\n[白名单功能计数（近 30 天累计次数）]")
    rows = [
        [label, key, fmt_int(feature_counts.get(key))]
        for key, label in COUNTER_LABELS
    ]
    print_table(["功能", "字段", "次数"], rows, indent="  ")

    updates = data.get("update_checks") or {}
    print("\n[更新检查聚合（独立口径，不含 install_id 与 IP）]")
    print(f"  历史总检查次数：{fmt_int(updates.get('total'))}")
    daily = updates.get("daily_30d") or []
    rows = [[str(row.get("day", "")), fmt_int(row.get("checks"))] for row in daily]
    print("  · 近 30 天每日检查")
    print_table(["日期", "次数"], rows, indent="    ")
    for title, key in [("版本", "by_version"), ("系统", "by_os"), ("架构", "by_arch")]:
        items = updates.get(key) or []
        rows = [[str(item.get("value", "")), fmt_int(item.get("checks"))] for item in items]
        print(f"  · 按{title}")
        print_table(["取值", "次数"], rows, indent="    ")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="查看 Fullfold 匿名使用统计")
    parser.add_argument("--json", action="store_true", help="直接打印原始 JSON")
    args = parser.parse_args(argv)

    token = os.environ.get(TOKEN_ENV, "").strip()
    if not token:
        print(f"缺少环境变量 {TOKEN_ENV}（Worker Secret STATS_READ_TOKEN 的只读凭据）", file=sys.stderr)
        return 2
    url = os.environ.get(URL_ENV, "").strip() or DEFAULT_URL
    try:
        data = fetch_stats(url, token)
    except RuntimeError as exc:
        print(f"读取统计失败：{exc}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(data, ensure_ascii=False, indent=2))
    else:
        render(data)
    return 0


if __name__ == "__main__":
    if hasattr(sys.stdout, "reconfigure"):
        try:
            sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        except OSError:
            pass
    raise SystemExit(main(sys.argv[1:]))
