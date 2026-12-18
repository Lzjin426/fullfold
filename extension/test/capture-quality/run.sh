#!/usr/bin/env bash
set -euo pipefail

EXTENSION_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$EXTENSION_DIR"

if [ ! -x node_modules/.bin/vitest ]; then
  echo "未找到 extension/node_modules，请先在 extension 目录执行 npm ci" >&2
  exit 1
fi

exec node_modules/.bin/vitest run test/capture-quality "$@"
