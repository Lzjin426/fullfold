#!/bin/bash
# Builds Fullfold Dev.app for local development and debugging (releases go through package_release.sh).
# Like the release bundle, it carries the fullfold-cli command line tool at Contents/MacOS/fullfold-cli.
#
#   scripts/build_app.sh                     this Mac's architecture, ad-hoc signed, into ./dist
#   scripts/build_app.sh --install           …copy it to /Applications/Fullfold Dev.app, then remove the ./dist copy
#   ARCH=x86_64 scripts/build_app.sh         for Intel Macs only (ARCH=arm64: Apple Silicon only; unset: this Mac's)
#   UNIVERSAL=1 scripts/build_app.sh         an arm64 + x86_64 binary
#   STRIP=0 scripts/build_app.sh             keep the symbols in the binary
#
# Other knobs, all from the environment:
#   SIGN_IDENTITY="Developer ID Application: …"   sign with that certificate, never with --deep (default: ad-hoc)
#   HARDENED_RUNTIME=1                            hardened runtime and a secure timestamp (notarization needs both)
#   ENTITLEMENTS=path                             the app's entitlements
#   OUTPUT_DIR=path                               where Fullfold Dev.app goes (default: ./dist; --install removes an in-repo copy)
#   VERSION / BUILD_NUMBER                        default: [workspace.package] version in Cargo.toml / 1
#
# This script always builds the DEV edition: name "Fullfold Dev", bundle id com.lzjin.fullfold.dev,
# a DEV-badged icon, and the dev bridge port range (47810–47819). It never writes
# /Applications/Fullfold.app, so a local install cannot overwrite the release app. The dev edition
# uses isolated fullfold-dev settings, log and data directories: it never reads or writes the
# release settings, last/recent library state or the user's real library.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Resolved once so the install step can tell whether a path really lives inside the repository.
ROOT_PHYS="$(cd "$ROOT" && pwd -P)"
cd "$ROOT"

INSTALL=0
for arg in "$@"; do
    case "$arg" in
        --install) INSTALL=1 ;;
        *) echo "error: unknown option: $arg" >&2; exit 1 ;;
    esac
done

NAME="Fullfold Dev"
EXECUTABLE="fullfold"
CLI_EXECUTABLE="fullfold-cli"
# Every binary the bundle ships; the first is the app's main executable.
BINARIES=("$EXECUTABLE" "$CLI_EXECUTABLE")
PACKAGES=(-p fullfold-app -p fullfold-cli)
BUNDLE_ID="com.lzjin.fullfold.dev"
ICNS_PATH="$ROOT/assets/icons/fullfold-dev.icns"
OUTPUT_DIR="${OUTPUT_DIR:-$ROOT/dist}"
APP="$OUTPUT_DIR/$NAME.app"
BUILD="${BUILD_NUMBER:-1}"
SIGN_IDENTITY="${SIGN_IDENTITY:--}"
HARDENED_RUNTIME="${HARDENED_RUNTIME:-0}"
ENTITLEMENTS="${ENTITLEMENTS:-}"
# 明确告诉 build.rs：这个包是开发版。正式发包脚本会显式设置为 0。
export FULLFOLD_DEV_EDITION=1
# Same floor as CI, so a local build does not link against symbols the release build would not have.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"

# 防手改：这个脚本只产开发版，正式包必须走 package_release.sh。
if [ "$NAME" = "Fullfold" ] || [ "$BUNDLE_ID" = "com.lzjin.fullfold" ]; then
    echo "error: build_app.sh only builds the dev edition (Fullfold Dev / com.lzjin.fullfold.dev)" >&2
    exit 1
fi

# The first `version = "…"` inside [workspace.package]; the workspace is the single source of the app's version.
workspace_version() {
    awk '
        /^\[/ { in_section = ($0 == "[workspace.package]"); next }
        in_section && /^version[[:space:]]*=/ {
            gsub(/^[^"]*"|".*$/, "")
            print
            exit
        }
    ' "$ROOT/Cargo.toml"
}

VERSION="${VERSION:-$(workspace_version)}"
if [ -z "$VERSION" ]; then
    echo "error: no version: set VERSION or [workspace.package] version in Cargo.toml" >&2
    exit 1
fi

if [ ! -f "$ICNS_PATH" ]; then
    echo "error: missing macOS icon at $ICNS_PATH" >&2
    exit 1
fi

# cargo would try to download a missing std and fail with a less helpful message.
require_rust_target() {
    local sysroot
    sysroot="$(rustc --print sysroot)"
    [ -d "$sysroot/lib/rustlib/$1" ] && return 0
    echo "error: Rust target $1 is not installed; run: rustup target add $1" >&2
    exit 1
}

build_target() {
    require_rust_target "$1"
    cargo build --release --locked "${PACKAGES[@]}" --target "$1"
}

# BIN_DIR ends up holding every binary in BINARIES for the requested architecture.
if [ "${UNIVERSAL:-0}" = "1" ]; then
    build_target aarch64-apple-darwin
    build_target x86_64-apple-darwin
    # Only the merged binaries need a scratch directory; the other builds are copied straight out of target/.
    BIN_DIR="$(mktemp -d "${TMPDIR:-/tmp}/fullfold-build-app.XXXXXX")"
    trap 'rm -rf "$BIN_DIR"' EXIT
    for binary in "${BINARIES[@]}"; do
        lipo -create \
            "$ROOT/target/aarch64-apple-darwin/release/$binary" \
            "$ROOT/target/x86_64-apple-darwin/release/$binary" \
            -output "$BIN_DIR/$binary"
    done
elif [ -n "${ARCH:-}" ]; then
    case "$ARCH" in
        arm64) RUST_TARGET="aarch64-apple-darwin" ;;
        x86_64) RUST_TARGET="x86_64-apple-darwin" ;;
        *) echo "error: ARCH must be arm64 or x86_64" >&2; exit 1 ;;
    esac
    build_target "$RUST_TARGET"
    BIN_DIR="$ROOT/target/$RUST_TARGET/release"
else
    cargo build --release --locked "${PACKAGES[@]}"
    BIN_DIR="$ROOT/target/release"
fi

# 清理陈旧中间产物（旧 .app / partial / 验真回执），再做全量重建，杜绝误测旧包。
python3 "$ROOT/scripts/artifact_verify.py" --clean \
    "$APP" "$OUTPUT_DIR/.${NAME}.app.partial" "$OUTPUT_DIR/.${NAME}.verify.json" \
    >/dev/null
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
for binary in "${BINARIES[@]}"; do
    cp "$BIN_DIR/$binary" "$APP/Contents/MacOS/$binary"
    chmod 755 "$APP/Contents/MacOS/$binary"
    # 装包后立刻校验「复制进 .app 的产物 == 刚编译出的产物」SHA-256 完全一致；
    # 这一步必须在 strip 之前做（strip 会合法改变字节）。
    python3 "$ROOT/scripts/artifact_verify.py" \
        --built "$BIN_DIR/$binary" \
        --bundled "$APP/Contents/MacOS/$binary" \
        --label "$binary" \
        --require-executable
    # Local-only symbols are dead weight in an app bundle; STRIP=0 keeps them, e.g. to profile a local build.
    if [ "${STRIP:-1}" = "1" ]; then
        strip -x "$APP/Contents/MacOS/$binary"
    fi
done

# strip / 签名前校验关键配置确已编入主二进制（开发版身份与独立配置目录），
# 防止拿着正式版或旧内核误当 Fullfold Dev 测试。
python3 "$ROOT/scripts/artifact_verify.py" \
    --bundled-only \
    --bundled "$APP/Contents/MacOS/$EXECUTABLE" \
    --label "$EXECUTABLE (dev identity)" \
    --needle fullfold-dev --needle "Fullfold Dev" \
    --require-executable
cp "$ICNS_PATH" "$APP/Contents/Resources/fullfold-dev.icns"

# 随应用包内置浏览器扩展：设置页「打开扩展文件夹」直接指向这里，
# 用户无需知道仓库或 extension/dist 的存在。未构建扩展时跳过并提示。
EXT_DIST="$ROOT/extension/dist"
if [ -f "$EXT_DIST/manifest.json" ]; then
    rm -rf "$APP/Contents/Resources/extension"
    cp -R "$EXT_DIST" "$APP/Contents/Resources/extension"
    EXT_VERSION="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["version"])' "$EXT_DIST/manifest.json" 2>/dev/null || echo '?')"
    echo "Bundled browser extension: v$EXT_VERSION"
else
    echo "warning: extension/dist not built; skipping bundled browser extension (run: cd extension && npm run build)" >&2
fi

# Same plist keys as package_release.sh; only the dev name, bundle id and icon differ.
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>$EXECUTABLE</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$BUILD</string>
  <key>CFBundleIconFile</key><string>fullfold-dev.icns</string>
  <key>NSPhotoLibraryUsageDescription</key><string>用于只读浏览你的 Apple / iCloud 照片库，并按需将选中的照片或视频复制到本地 Fullfold 图库，不会修改或删除你的系统相册。</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
</dict>
</plist>
PLIST
plutil -lint -s "$APP/Contents/Info.plist"

# Sign inside out instead of with --deep: first the command line tool, then the bundle, whose seal covers it.
SIGN_ARGS=(--force --sign "$SIGN_IDENTITY")
if [ "$HARDENED_RUNTIME" = "1" ]; then
    SIGN_ARGS+=(--options runtime --timestamp)
fi
xattr -cr "$APP"
codesign "${SIGN_ARGS[@]}" "$APP/Contents/MacOS/$CLI_EXECUTABLE"
# The entitlements are the app's; the command line tool gets none.
if [ -n "$ENTITLEMENTS" ]; then
    SIGN_ARGS+=(--entitlements "$ENTITLEMENTS")
fi
codesign "${SIGN_ARGS[@]}" "$APP"
codesign --verify --strict "$APP"

echo "Built $APP (dev edition: $NAME, $VERSION ($BUILD), $(du -sh "$APP" | awk '{ print $1 }'))"

if [ "$INSTALL" = "0" ]; then
    exit 0
fi
INSTALL_PATH="/Applications/$NAME.app"
# 双保险：开发版永远不碰正式版的安装位置。
if [ "$INSTALL_PATH" = "/Applications/Fullfold.app" ]; then
    echo "error: refusing to overwrite /Applications/Fullfold.app (release)" >&2
    exit 1
fi

# 装好后删掉仓库里这份构建副本：Spotlight 会把 dist 里的 .app 也登记成第二个
# “Fullfold Dev”，搜索时出现两个同名图标。只清理仓库内的产物；仓库外（例如
# OUTPUT_DIR=/Applications）和正式版安装位置一律不碰。
cleanup_build_copy() {
    [ -d "$APP" ] || return 0
    [ "$APP" != "$INSTALL_PATH" ] || return 0
    local app_dir
    app_dir="$(cd "$(dirname "$APP")" 2>/dev/null && pwd -P)" || return 0
    case "$app_dir/" in
        "$ROOT_PHYS"/*) ;;
        *)
            echo "Kept the build copy at $APP (outside the repository); delete it yourself so Spotlight shows one $NAME"
            return 0
            ;;
    esac
    rm -rf "$APP"
    echo "Removed the build copy at $APP; only $INSTALL_PATH remains, so Spotlight lists one $NAME"
    # dist 里只剩空目录时顺手收掉，不留空壳。
    if [ -d "$app_dir" ] && [ -z "$(ls -A "$app_dir")" ] && rmdir "$app_dir" 2>/dev/null; then
        echo "Removed the empty $app_dir"
    fi
}

# OUTPUT_DIR=/Applications 时构建产物本身就是安装目标，不能再删了重拷。
if [ "$APP" != "$INSTALL_PATH" ]; then
    rm -rf "$INSTALL_PATH"
    cp -R "$APP" "$INSTALL_PATH"
fi
# 装完先确认目标 app 和它的主可执行文件都就位，没装成功就不动构建副本。
if [ ! -d "$INSTALL_PATH" ] || [ ! -x "$INSTALL_PATH/Contents/MacOS/$EXECUTABLE" ]; then
    echo "error: install failed: $INSTALL_PATH/Contents/MacOS/$EXECUTABLE is missing; kept the build copy at $APP" >&2
    exit 1
fi
echo "Installed $INSTALL_PATH"
cleanup_build_copy
