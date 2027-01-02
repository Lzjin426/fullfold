#!/usr/bin/env bash
set -euo pipefail

# Package Fullfold desktop (.dmg on macOS) 或 Chromium MV3 extension (.zip)
# 两个入口显式分离，必须二选一：
#   ./scripts/package_release.sh vx.y.z --only-app --expected-commit <40-char SHA>
#   ./scripts/package_release.sh vx.y.z --only-app --expected-commit <40-char SHA> --target x86_64-apple-darwin --profile release
#   ./scripts/package_release.sh vx.y.z --only-ext
#   ./scripts/package_release.sh vx.y.z --only-ext --skip-build
#   （--profile 只接受 dist | release | dev，其他值直接报错；tag 必须等于当前 Cargo.toml 版本）
#
# 正式桌面发布必须显式传 --expected-commit 证明构建源是候选完整 SHA，且禁止 --skip-build
# 复用来历不明/旧提交的二进制；开发便携包走 scripts/build_app.sh，Trial 入口不受影响。
# 扩展独立发布入口保留 --only-ext --skip-build（仅复用已通过 extension_version 校验的 dist）。
#
# 桌面端与扩展独立编号：--only-app 只打包桌面端，绝不构建/校验/打包扩展，也不要求
# 扩展升号；--only-ext 只打正式扩展 zip，要求源码版本恰好是已发布基线的下一号
# （0.2.8）且产物无开发标记，否则直接拒绝（含 --skip-build 复用旧 dist 的情况）。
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
EXPECTED_COMMIT=""
# dist: Cargo.toml 的面向分发瘦身档；--profile release 退回普通 release，dev 仅用于本地验证。
BUILD_PROFILE="${FULLFOLD_BUILD_PROFILE:-dist}"

# 正式发包固定正式版身份：即使本机 shell 里留着 FULLFOLD_DEV_EDITION=1，
# 打出来的 dmg/app 也必须是 Fullfold（不是 Fullfold Dev）。开发版走 scripts/build_app.sh。
export FULLFOLD_DEV_EDITION=0
# macOS 正式包最低系统版本固定 13.0（与 release.yml / build_app.sh 保持一致）。
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"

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
    --expected-commit)
      shift
      EXPECTED_COMMIT="${1:-}"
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

# 同版核对：目标 tag 必须等于当前提交 Cargo.toml 的 workspace 版本，避免错版包。
CARGO_VERSION="$(python3 - "$ROOT_DIR/Cargo.toml" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8").read()
match = re.search(r'^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"', text, re.MULTILINE | re.DOTALL)
print(match.group(1) if match else "")
PY
)"
if [[ -z "$CARGO_VERSION" ]]; then
  echo "Cannot read workspace version from Cargo.toml" >&2
  exit 1
fi
if [[ "$SHORT_VER" != "$CARGO_VERSION" ]]; then
  echo "Wrong release version: tag ${TAG} != Cargo.toml workspace version ${CARGO_VERSION}" >&2
  exit 1
fi

# 可选同提交核对：发布/编排显式传入候选完整 SHA 时，拒绝错提交或已跟踪改动构建。
if [[ -n "$EXPECTED_COMMIT" ]]; then
  if [[ ! "$EXPECTED_COMMIT" =~ ^[0-9a-f]{40}$ ]]; then
    echo "Invalid --expected-commit (want 40-char lowercase SHA): ${EXPECTED_COMMIT}" >&2
    exit 1
  fi
  ACTUAL_COMMIT="$(git -C "$ROOT_DIR" rev-parse HEAD 2>/dev/null || true)"
  if [[ "$ACTUAL_COMMIT" != "$EXPECTED_COMMIT" ]]; then
    echo "Wrong source commit: HEAD ${ACTUAL_COMMIT:-<unavailable>} != expected ${EXPECTED_COMMIT}" >&2
    exit 1
  fi
  DIRTY_TRACKED="$(git -C "$ROOT_DIR" status --porcelain --untracked-files=no 2>/dev/null || true)"
  if [[ -n "$DIRTY_TRACKED" ]]; then
    echo "Dirty tracked workspace for release package build:" >&2
    printf '%s\n' "$DIRTY_TRACKED" >&2
    exit 1
  fi
fi

if [[ "$ONLY_APP" -eq 1 && "$ONLY_EXT" -eq 1 ]]; then
  echo "Choose exactly one of --only-app or --only-ext" >&2
  exit 1
fi
if [[ "$ONLY_APP" -eq 0 && "$ONLY_EXT" -eq 0 ]]; then
  echo "Choose an explicit entry: --only-app (desktop release) or --only-ext (extension release)" >&2
  exit 1
fi
if [[ "$ONLY_APP" -eq 1 ]]; then
  if [[ "$SKIP_BUILD" -eq 1 ]]; then
    echo "Formal desktop release packaging cannot use --skip-build (cannot prove existing binaries come from the candidate commit); rebuild instead or use scripts/build_app.sh for development." >&2
    exit 1
  fi
  if [[ -z "$EXPECTED_COMMIT" ]]; then
    echo "Formal desktop release packaging requires --expected-commit <40-char candidate SHA>." >&2
    exit 1
  fi
fi

if [[ -z "$BUILD_PROFILE" ]]; then
  echo "Empty build profile" >&2
  exit 1
fi

# cargo 的 profile 名与输出目录名不一定一致（dev 输出到 target/debug），且只接受下面几个；
# 这里把 profile 映射成目录名，其他值直接报错，避免拼出不存在的 target/<profile> 路径。
case "$BUILD_PROFILE" in
  dist) BIN_DIR="dist" ;;
  release) BIN_DIR="release" ;;
  dev) BIN_DIR="debug" ;;
  *)
    echo "Unsupported profile: ${BUILD_PROFILE} (expected dist, release or dev)" >&2
    exit 1
    ;;
esac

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

# 1. Package Chromium MV3 extension (.zip) — 仅在明确扩展正式发版入口执行。
if [[ "$ONLY_EXT" -eq 1 ]]; then
  # 正式发布校验：源码必须恰好是已发布基线下一号（0.2.8，拒绝旧号/跳号），且来源一致。
  python3 "$ROOT_DIR/scripts/extension_version.py" --mode release

  if [[ "$SKIP_BUILD" -eq 0 ]]; then
    echo "==> Building Chromium MV3 browser extension (release manifest, no dev marker)..."
    # 正式产物固定去除开发 version_name；即使 shell 里留有开发环境变量也不影响。
    (cd "$ROOT_DIR/extension" && npm run build:release)
  fi

  EXT_DIST="${ROOT_DIR}/extension/dist"
  if [[ ! -f "${EXT_DIST}/manifest.json" ]]; then
    echo "Missing ${EXT_DIST}/manifest.json — build extension first." >&2
    exit 1
  fi

  # 拒绝误用开发构建（带 version_name）或过期版本产物打正式包。
  python3 "$ROOT_DIR/scripts/extension_version.py" --mode release --check-dist "$EXT_DIST"

  EXT_STAGE="${STAGE_DIR}/fullfold-extension"
  mkdir -p "$EXT_STAGE"
  cp -R "${EXT_DIST}/." "$EXT_STAGE/"
  find "$EXT_STAGE" -name '.DS_Store' -delete

  EXT_ZIP="${OUT_DIR}/fullfold-extension-chromium-${TAG}.zip"
  rm -f "$EXT_ZIP"
  (cd "$STAGE_DIR" && COPYFILE_DISABLE=1 zip -r -q "$EXT_ZIP" "fullfold-extension")
  # 校验实际 zip 内清单：必须是正式版本且不带开发标记，并与 dist 完全一致。
  python3 "$ROOT_DIR/scripts/extension_version.py" \
    --mode release --check-zip "$EXT_ZIP" --dist "$EXT_DIST"
  echo "==> Created ${EXT_ZIP}"
fi

# 2. Package macOS .app + .dmg — 桌面独立入口，不读取也不要求扩展版本。
if [[ "$ONLY_APP" -eq 1 && "$OS" == "Darwin" ]]; then
  # 构建门禁（仅在 macOS 桌面打包路径触发）：SDK >= 26 且产物 minos == 13.0。
  if ! sdk_version="$(xcrun --show-sdk-version 2>/dev/null)"; then
    echo "Cannot read macOS SDK version via xcrun --show-sdk-version" >&2
    exit 1
  fi
  if ! python3 "$ROOT_DIR/scripts/macos_release_gate.py" --check-sdk "$sdk_version"; then
    exit 1
  fi
  echo "==> macOS SDK ${sdk_version}"

  if [[ "$SKIP_BUILD" -eq 0 ]]; then
    echo "==> Building Fullfold desktop and fullfold-cli binaries (profile=${BUILD_PROFILE}, ${RUST_TARGET:-host})..."
    if [[ -n "$RUST_TARGET" ]]; then
      (cd "$ROOT_DIR" && cargo build --profile "$BUILD_PROFILE" --locked -p fullfold-app -p fullfold-cli --target "$RUST_TARGET")
    else
      (cd "$ROOT_DIR" && cargo build --profile "$BUILD_PROFILE" --locked -p fullfold-app -p fullfold-cli)
    fi
  fi

  # cargo 把自定义档放在 target/<profile>；dev 档例外（target/debug），上方的 BIN_DIR 已归一。
  if [[ -n "$RUST_TARGET" ]]; then
    BIN_PATH="${ROOT_DIR}/target/${RUST_TARGET}/${BIN_DIR}/fullfold"
    CLI_BIN_PATH="${ROOT_DIR}/target/${RUST_TARGET}/${BIN_DIR}/fullfold-cli"
  else
    BIN_PATH="${ROOT_DIR}/target/${BIN_DIR}/fullfold"
    CLI_BIN_PATH="${ROOT_DIR}/target/${BIN_DIR}/fullfold-cli"
  fi
  ICNS_PATH="${ROOT_DIR}/assets/icons/fullfold.icns"

  if [[ ! -x "$BIN_PATH" ]]; then
    echo "Missing ${BUILD_PROFILE} binary at ${BIN_PATH}" >&2
    exit 1
  fi
  if [[ ! -x "$CLI_BIN_PATH" ]]; then
    echo "Missing fullfold-cli binary at ${CLI_BIN_PATH}" >&2
    exit 1
  fi
  if [[ ! -f "$ICNS_PATH" ]]; then
    echo "Missing macOS icon at ${ICNS_PATH}" >&2
    exit 1
  fi

  for bin_check in "fullfold:${BIN_PATH}" "fullfold-cli:${CLI_BIN_PATH}"; do
    bin_label="${bin_check%%:*}"
    bin_path="${bin_check#*:}"
    if ! otool_output="$(otool -l "$bin_path" 2>/dev/null)"; then
      echo "Cannot read load commands via otool -l: ${bin_path}" >&2
      exit 1
    fi
    if ! printf '%s\n' "$otool_output" | python3 "$ROOT_DIR/scripts/macos_release_gate.py" --check-minos "$bin_label"; then
      exit 1
    fi
  done

  DMG_ROOT="${STAGE_DIR}/dmg-root"
  APP_DIR="${DMG_ROOT}/Fullfold.app"
  mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"

  cp "$BIN_PATH" "${APP_DIR}/Contents/MacOS/fullfold"
  chmod +x "${APP_DIR}/Contents/MacOS/fullfold"
  # 随包自带的命令行工具，与桌面程序同目录，方便 AI 与 shell 直接调用。
  cp "$CLI_BIN_PATH" "${APP_DIR}/Contents/MacOS/fullfold-cli"
  chmod +x "${APP_DIR}/Contents/MacOS/fullfold-cli"
  # 打包后立刻核对 .app 内二进制与最新编译产物 SHA-256 一致（签名前；签名会追加签名段）。
  python3 "$ROOT_DIR/scripts/artifact_verify.py" \
    --built "$BIN_PATH" --bundled "${APP_DIR}/Contents/MacOS/fullfold" --label fullfold \
    --built "$CLI_BIN_PATH" --bundled "${APP_DIR}/Contents/MacOS/fullfold-cli" --label fullfold-cli \
    --require-executable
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
  <key>NSPhotoLibraryUsageDescription</key><string>用于只读浏览你的 Apple / iCloud 照片库，并按需将选中的照片或视频复制到本地 Fullfold 图库，不会修改或删除你的系统相册。</string>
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
  # 卷名带上架构，避免同一 runner 连续打 arm64 / x86_64 时撞上同名挂载卷；
  # GitHub macOS runner 偶发 diskarbitrationd 未释放，短暂重试即可。
  DMG_VOLNAME="Fullfold ${TAG} ${ARCH}"
  rm -f "$DMG_PATH"
  dmg_created=0
  for attempt in 1 2 3; do
    if hdiutil create \
      -volname "$DMG_VOLNAME" \
      -srcfolder "$DMG_ROOT" \
      -ov \
      -fs HFS+ \
      -format "$DMG_FORMAT" \
      "$DMG_PATH" >/dev/null; then
      dmg_created=1
      break
    fi
    rm -f "$DMG_PATH"
    if [[ "$attempt" -lt 3 ]]; then
      echo "hdiutil create attempt ${attempt} failed, retrying..." >&2
      sleep 3
    fi
  done
  if [[ "$dmg_created" -ne 1 ]]; then
    echo "hdiutil create failed for ${DMG_PATH}" >&2
    exit 1
  fi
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

# 4. Release artifact self-check: feature whitelist + final binary endpoints + checksum/asset manifest
python3 "$ROOT_DIR/scripts/release_features.py"
VERIFY_ARGS=(
  --tag "$TAG"
  --dist "$OUT_DIR"
  --partial
  --profile "$BUILD_PROFILE"
  --feedback-endpoint "${FULLFOLD_FEEDBACK_ENDPOINT:-}"
)
if [[ "$ONLY_EXT" -eq 1 ]]; then
  VERIFY_ARGS+=(--require-extension)
fi
if [[ "$ONLY_APP" -eq 1 && "$OS" == "Darwin" ]]; then
  # 桌面端二进制校验全部线上地址；fullfold-cli 只校验 crates/core/ 地址子集。
  VERIFY_ARGS+=(--binary "$BIN_PATH" --cli-binary "$CLI_BIN_PATH")
fi
python3 "$ROOT_DIR/scripts/release_verify.py" "${VERIFY_ARGS[@]}"
