#!/usr/bin/env bash
set -euo pipefail

# Build and package Fullfold desktop (.dmg on macOS) + Chromium MV3 extension (.zip)
# Usage:
#   ./scripts/package_release.sh v0.0.1
#   ./scripts/package_release.sh v0.0.1 --skip-build
#   ./scripts/package_release.sh v0.0.1 --target x86_64-apple-darwin --only-app
#   ./scripts/package_release.sh v0.0.1 --profile release   # 临时用普通 release 档（体积大、编译快）
#   ./scripts/package_release.sh v0.0.1 --only-ext
#
# 默认用 Cargo.toml 的 `dist` 瘦身档（LTO + 单编译单元 + strip 符号）编译桌面端，
# 产物位于 target/dist（带 --target 时为 target/<triple>/dist）。

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAG="${1:-v0.0.1}"
shift || true

SKIP_BUILD=0
ONLY_APP=0
ONLY_EXT=0
RUST_TARGET=""
# dist: Cargo.toml 的面向分发瘦身档；可用 --profile release 退回普通 release。
BUILD_PROFILE="${FULLFOLD_BUILD_PROFILE:-dist}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build) SKIP_BUILD=1 ;;
    --only-app) ONLY_APP=1 ;;
    --only-ext) ONLY_EXT=1 ;;
    --profile)
      shift
      BUILD_PROFILE="${1:-}"
      ;;
    --target)
      shift
      RUST_TARGET="${1:-}"
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
  shift || true
done

if [[ ! "$TAG" =~ ^v?[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]]; then
  echo "Invalid version tag: $TAG (expected e.g. v0.0.1)" >&2
  exit 1
fi
[[ "$TAG" == v* ]] || TAG="v${TAG}"
SHORT_VER="${TAG#v}"

if [[ -z "$BUILD_PROFILE" ]]; then
  echo "Empty build profile" >&2
  exit 1
fi

OS="$(uname -s)"
if [[ "$RUST_TARGET" == "x86_64-apple-darwin" ]]; then
  ARCH="x86_64"
elif [[ "$RUST_TARGET" == "aarch64-apple-darwin" ]]; then
  ARCH="arm64"
else
  ARCH="$(uname -m)"
fi

OUT_DIR="${ROOT_DIR}/dist/${TAG}"
STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/fullfold-release.XXXXXX")"
trap 'rm -rf "$STAGE_DIR"' EXIT

mkdir -p "$OUT_DIR"

# 1. Package Chromium MV3 extension (.zip)
if [[ "$ONLY_APP" -eq 0 ]]; then
  if [[ "$SKIP_BUILD" -eq 0 ]]; then
    echo "==> Building Chromium MV3 browser extension..."
    (cd "$ROOT_DIR/extension" && npm run build)
  fi

  EXT_DIST="${ROOT_DIR}/extension/dist"
  if [[ ! -f "${EXT_DIST}/manifest.json" ]]; then
    echo "Missing ${EXT_DIST}/manifest.json — build extension first." >&2
    exit 1
  fi

  EXT_STAGE="${STAGE_DIR}/fullfold-extension"
  mkdir -p "$EXT_STAGE"
  cp -R "${EXT_DIST}/." "$EXT_STAGE/"
  find "$EXT_STAGE" -name '.DS_Store' -delete

  EXT_ZIP="${OUT_DIR}/fullfold-extension-chromium-${TAG}.zip"
  rm -f "$EXT_ZIP"
  (cd "$STAGE_DIR" && COPYFILE_DISABLE=1 zip -r -q "$EXT_ZIP" "fullfold-extension")
  echo "==> Created ${EXT_ZIP}"
fi

# 2. Package macOS .app + .dmg
if [[ "$ONLY_EXT" -eq 0 && "$OS" == "Darwin" ]]; then
  if [[ "$SKIP_BUILD" -eq 0 ]]; then
    echo "==> Building Fullfold desktop binary (profile=${BUILD_PROFILE}, ${RUST_TARGET:-host})..."
    if [[ -n "$RUST_TARGET" ]]; then
      (cd "$ROOT_DIR" && cargo build --profile "$BUILD_PROFILE" --locked -p fullfold-app --target "$RUST_TARGET")
    else
      (cd "$ROOT_DIR" && cargo build --profile "$BUILD_PROFILE" --locked -p fullfold-app)
    fi
  fi

  # cargo 把 dist 档放在 target/dist（自定义 profile 目录名即 profile 名）。
  if [[ -n "$RUST_TARGET" ]]; then
    BIN_PATH="${ROOT_DIR}/target/${RUST_TARGET}/${BUILD_PROFILE}/fullfold"
  else
    BIN_PATH="${ROOT_DIR}/target/${BUILD_PROFILE}/fullfold"
  fi
  ICNS_PATH="${ROOT_DIR}/assets/icons/fullfold.icns"

  if [[ ! -x "$BIN_PATH" ]]; then
    echo "Missing ${BUILD_PROFILE} binary at ${BIN_PATH}" >&2
    exit 1
  fi
  if [[ ! -f "$ICNS_PATH" ]]; then
    echo "Missing macOS icon at ${ICNS_PATH}" >&2
    exit 1
  fi

  DMG_ROOT="${STAGE_DIR}/dmg-root"
  APP_DIR="${DMG_ROOT}/Fullfold.app"
  mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"

  cp "$BIN_PATH" "${APP_DIR}/Contents/MacOS/fullfold"
  chmod +x "${APP_DIR}/Contents/MacOS/fullfold"
  cp "$ICNS_PATH" "${APP_DIR}/Contents/Resources/fullfold.icns"

  cat > "${APP_DIR}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Fullfold</string>
  <key>CFBundleDisplayName</key><string>Fullfold</string>
  <key>CFBundleIdentifier</key><string>com.lzjin.fullfold</string>
  <key>CFBundleExecutable</key><string>fullfold</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${SHORT_VER}</string>
  <key>CFBundleVersion</key><string>${SHORT_VER}</string>
  <key>CFBundleIconFile</key><string>fullfold.icns</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
</dict>
</plist>
EOF

  xattr -cr "$APP_DIR"
  codesign --force --deep --sign - "$APP_DIR"
  ln -s /Applications "${DMG_ROOT}/Applications"

  # 压缩算法：ULMO（LZMA，比 UDZO 小约 15–25%），需要 macOS 10.15+ 才能挂载，
  # 而 LSMinimumSystemVersion 已是 13.0，下限不受影响。FULLFOLD_DMG_FORMAT 可回退 UDZO。
  DMG_FORMAT="${FULLFOLD_DMG_FORMAT:-ULMO}"
  DMG_PATH="${OUT_DIR}/Fullfold-${TAG}-macos-${ARCH}.dmg"
  rm -f "$DMG_PATH"
  hdiutil create \
    -volname "Fullfold ${TAG}" \
    -srcfolder "$DMG_ROOT" \
    -ov \
    -fs HFS+ \
    -format "$DMG_FORMAT" \
    "$DMG_PATH" >/dev/null
  echo "==> Created ${DMG_PATH} (${DMG_FORMAT})"
fi

# 3. Generate SHA-256 checksums for all artifacts in OUT_DIR
(
  cd "$OUT_DIR"
  rm -f SHA256SUMS.txt
  shopt -s nullglob
  files=(*.dmg *.zip *.tar.gz)
  if [[ ${#files[@]} -gt 0 ]]; then
    shasum -a 256 -- "${files[@]}" > SHA256SUMS.txt
    echo "==> Checksums (${OUT_DIR}/SHA256SUMS.txt):"
    cat SHA256SUMS.txt
  fi
)
