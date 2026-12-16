#!/usr/bin/env bash
set -euo pipefail

# 普通开发打包：构建并压出带开发后缀的扩展 zip，便于本机解压预览/试装。
# 默认（不带任何参数）就带开发后缀与产物内容短指纹，显示版本与包名一致，例如：
#   fullfold-extension-chromium-0.2.7-dev+g<短 sha>[.dirty].c<8位指纹>.zip
# 无 git 环境仍带内容指纹：fullfold-extension-chromium-0.2.7-dev+c<8位指纹>.zip。
#
# 用法：
#   ./scripts/package_extension_dev.sh
#   ./scripts/package_extension_dev.sh --skip-build
#   ./scripts/package_extension_dev.sh --out-dir dist/extension-dev
#
# 约束：源码版本必须等于 release/extension-version.json 的已发布基线（当前 0.2.7）；
# 正式发版（patch +1 到 0.2.8）走 scripts/package_release.sh，并拒绝开发标记。

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SKIP_BUILD=0
OUT_DIR="${ROOT_DIR}/dist/extension-dev"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build) SKIP_BUILD=1 ;;
    --out-dir)
      shift
      OUT_DIR="${1:-}"
      if [[ -z "$OUT_DIR" ]]; then
        echo "--out-dir 需要目录参数" >&2
        exit 1
      fi
      ;;
    -h|--help)
      sed -n '3,16p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
  shift || true
done

EXT_DIR="${ROOT_DIR}/extension"
EXT_DIST="${EXT_DIR}/dist"

# 先核对来源：只允许已发布基线，拒绝待发布版本或漂移。
python3 "${ROOT_DIR}/scripts/extension_version.py" --mode dev --require-published

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "==> Building Chromium MV3 browser extension (dev stamp)..."
  (cd "$EXT_DIR" && npm run build)
fi

if [[ ! -f "${EXT_DIST}/manifest.json" ]]; then
  echo "Missing ${EXT_DIST}/manifest.json — build extension first." >&2
  exit 1
fi

# 构建产物必须带开发 version_name，且源码与构建版本一致。
python3 "${ROOT_DIR}/scripts/extension_version.py" --mode dev --require-published --check-dist "$EXT_DIST"

read -r VERSION VERSION_NAME < <(python3 - "${EXT_DIST}/manifest.json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    manifest = json.load(handle)
print(manifest.get("version", ""), manifest.get("version_name", ""))
PY
)

if [[ -z "$VERSION_NAME" || "$VERSION_NAME" != "${VERSION}-dev"* ]]; then
  echo "Refusing dev package: ${EXT_DIST}/manifest.json 缺少开发后缀 version_name（请先 npm run build）" >&2
  exit 1
fi

STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/fullfold-extension-dev.XXXXXX")"
trap 'rm -rf "$STAGE_DIR"' EXIT
EXT_STAGE="${STAGE_DIR}/fullfold-extension"
mkdir -p "$EXT_STAGE"
cp -R "${EXT_DIST}/." "$EXT_STAGE/"
find "$EXT_STAGE" -name '.DS_Store' -delete

mkdir -p "$OUT_DIR"
EXT_ZIP="${OUT_DIR}/fullfold-extension-chromium-${VERSION_NAME}.zip"
rm -f "$EXT_ZIP"
(cd "$STAGE_DIR" && COPYFILE_DISABLE=1 zip -r -q "$EXT_ZIP" "fullfold-extension")
echo "==> Created ${EXT_ZIP}"

# 校验 zip 内清单与 dist 一致（开发标记确实在包里，版本仍为纯数字）。
python3 "${ROOT_DIR}/scripts/extension_version.py" \
  --mode dev --require-published \
  --check-zip "$EXT_ZIP" --dist "$EXT_DIST"

(
  cd "$OUT_DIR"
  shasum -a 256 -- "$(basename "$EXT_ZIP")" > "$(basename "$EXT_ZIP").sha256"
  echo "==> Checksum: $(cat "$(basename "$EXT_ZIP").sha256")"
)
