#!/usr/bin/env bash
# Fullfold 一键自检（薄封装）：逻辑都在 scripts/check.py，任何平台行为一致。
# 用法：./scripts/check.sh [--fast] [--install] [--skip-extension]
set -euo pipefail
cd "$(dirname "$0")/.."

if command -v python3 >/dev/null 2>&1; then
    PY=python3
elif command -v python >/dev/null 2>&1; then
    PY=python
elif command -v py >/dev/null 2>&1; then
    PY="py -3"
else
    echo "找不到 Python 3（需要 3.8+）" >&2
    exit 2
fi

exec $PY scripts/check.py "$@"
