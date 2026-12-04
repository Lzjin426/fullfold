#!/usr/bin/env bash
set -euo pipefail

# Build and package Fullfold desktop (.dmg on macOS) + Chromium MV3 extension (.zip)
# Usage:
#   ./scripts/package_release.sh v0.0.1
#   ./scripts/package_release.sh v0.0.1 --skip-build

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAG="${1:-v0.0.1}"
SKIP_BUILD="${2:-}"

if [[ ! "$TAG" =~ ^v?[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]]; then
  echo "Invalid version tag: $TAG (expected e.g. v0.0.1)" >&2
  exit 1
fi
[[ "$TAG" == v* ]] || TAG="v${TAG}"
SHORT_VER="${TAG#v}"

ARCH="$(uname -m)"
OS="$(uname -s)"
OUT_DIR="${ROOT_DIR}/dist/${TAG}"
STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/fullfold-release.XXXXXX")"
trap 'rm -rf "$STAGE_DIR"' EXIT

mkdir -p "$OUT_DIR"

if [[ "$SKIP_BUILD" != "--skip-build" ]]; then
  echo "==> Building Fullfold desktop release binary..."
  (cd "$ROOT_DIR" && cargo build --release -p fullfold-app)

  echo "==> Building Chromium MV3 browser extension..."
  (cd "$ROOT_DIR/extension" && npm run build)
fi

# 1. Package Chromium MV3 extension (.zip)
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

# 2. Package macOS .app + .dmg
if [[ "$OS" == "Darwin" ]]; then
  BIN_PATH="${ROOT_DIR}/target/release/fullfold"
  ICNS_PATH="${ROOT_DIR}/assets/icons/fullfold.icns"
  if [[ ! -x "$BIN_PATH" ]]; then
    echo "Missing release binary at ${BIN_PATH}" >&2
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

  DMG_PATH="${OUT_DIR}/Fullfold-${TAG}-macos-${ARCH}.dmg"
  rm -f "$DMG_PATH"
  hdiutil create \
    -volname "Fullfold ${TAG}" \
    -srcfolder "$DMG_ROOT" \
    -ov \
    -format UDZO \
    "$DMG_PATH" >/dev/null
  echo "==> Created ${DMG_PATH}"
fi

# 3. Generate SHA-256 checksums
(
  cd "$OUT_DIR"
  rm -f SHA256SUMS.txt
  shasum -a 256 -- *.dmg *.zip 2>/dev/null > SHA256SUMS.txt || shasum -a 256 -- *.zip > SHA256SUMS.txt
)
echo "==> Checksums (${OUT_DIR}/SHA256SUMS.txt):"
cat "${OUT_DIR}/SHA256SUMS.txt"
