#!/usr/bin/env bash
# 构建 Android 目标 Rust 动态库并生成 UniFFI Kotlin 绑定（不依赖 cargo-ndk）。
#
# 用法:
#   android/scripts/build_rust.sh                  # 默认 x86_64-linux-android
#   android/scripts/build_rust.sh all              # x86_64 + arm64-v8a
#   android/scripts/build_rust.sh aarch64-linux-android
#
# 环境变量:
#   ANDROID_HOME / ANDROID_SDK_ROOT   Android SDK 根目录（未设时尝试本机常见位置）
#   ANDROID_NDK_HOME                  NDK 根目录（未设时取 $ANDROID_HOME/ndk 下最高版本）
#   ANDROID_API                       目标 API 级别（默认 29，与 minSdk 对齐）
#
# 产物（均不入库，见 android/.gitignore）:
#   android/app/src/main/jniLibs/<abi>/libfullfold_android_ffi.so
#   android/app/src/main/java/uniffi/fullfold_android_ffi/fullfold_android_ffi.kt
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

TARGETS=("${1:-x86_64-linux-android}")
if [[ "${1:-}" == "all" ]]; then
  TARGETS=("x86_64-linux-android" "aarch64-linux-android")
fi
API="${ANDROID_API:-29}"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

if [[ -z "${ANDROID_HOME:-}" ]]; then
  for candidate in "${ANDROID_SDK_ROOT:-}" "$HOME/AppData/Local/Android/Sdk" "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
    if [[ -n "$candidate" && -d "$candidate" ]]; then
      ANDROID_HOME="$candidate"
      break
    fi
  done
fi
if [[ -z "${ANDROID_HOME:-}" || ! -d "$ANDROID_HOME" ]]; then
  echo "找不到 Android SDK：请设置 ANDROID_HOME" >&2
  exit 1
fi

if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
  if [[ -d "$ANDROID_HOME/ndk" ]]; then
    ANDROID_NDK_HOME="$(ls -d "$ANDROID_HOME/ndk"/* | sort -V | tail -1)"
  fi
fi
if [[ -z "${ANDROID_NDK_HOME:-}" || ! -d "$ANDROID_NDK_HOME" ]]; then
  echo "找不到 Android NDK：请通过 sdkmanager 安装 ndk;29.x 或设置 ANDROID_NDK_HOME" >&2
  exit 1
fi

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) HOST_TAG="windows-x86_64"; EXE=".exe"; CLANG_SUFFIX=".cmd" ;;
  Darwin*) HOST_TAG="darwin-x86_64"; EXE=""; CLANG_SUFFIX="" ;;
  *) HOST_TAG="linux-x86_64"; EXE=""; CLANG_SUFFIX="" ;;
esac
NDK_BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG/bin"
if [[ ! -d "$NDK_BIN" ]]; then
  echo "NDK 工具链目录不存在：$NDK_BIN" >&2
  exit 1
fi

echo "NDK=$ANDROID_NDK_HOME"
echo "API=$API TARGETS=${TARGETS[*]}"
BUILT_LIBS=()

for triple in "${TARGETS[@]}"; do
  case "$triple" in
    x86_64-linux-android) abi="x86_64"; clang_prefix="x86_64-linux-android" ;;
    aarch64-linux-android) abi="arm64-v8a"; clang_prefix="aarch64-linux-android" ;;
    *) echo "不支持的 target: $triple" >&2; exit 1 ;;
  esac
  upper="$(echo "$triple" | tr '[:lower:]-' '[:upper:]_')"
  lower="$(echo "$triple" | tr '-' '_')"
  cc="$NDK_BIN/${clang_prefix}${API}-clang${CLANG_SUFFIX}"
  cxx="$NDK_BIN/${clang_prefix}${API}-clang++${CLANG_SUFFIX}"
  ar="$NDK_BIN/llvm-ar$EXE"
  export "CC_${lower}=$cc"
  export "CXX_${lower}=$cxx"
  export "AR_${lower}=$ar"
  export "CARGO_TARGET_${upper}_LINKER=$cc"
  # 16 KB 页对齐（Android 15+ 设备要求）并丢弃无用段。
  export "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,--gc-sections"
  echo "==> cargo build --release --target $triple"
  cargo build -p fullfold-android-ffi --release --target "$triple" --locked
  out_dir="$ROOT/android/app/src/main/jniLibs/$abi"
  mkdir -p "$out_dir"
  cp "$TARGET_DIR/$triple/release/libfullfold_android_ffi.so" "$out_dir/libfullfold_android_ffi.so"
  BUILT_LIBS+=("$TARGET_DIR/$triple/release/libfullfold_android_ffi.so")
done

echo "==> 构建 uniffi-bindgen 并生成 Kotlin 绑定"
cargo build -p fullfold-android-ffi --release --features cli --bin uniffi-bindgen --locked
BINDGEN="$TARGET_DIR/release/uniffi-bindgen$EXE"
OUT_JAVA="$ROOT/android/app/src/main/java"
rm -rf "$OUT_JAVA/uniffi"
"$BINDGEN" generate --library "${BUILT_LIBS[0]}" --language kotlin --out-dir "$OUT_JAVA"
echo "绑定已生成："
find "$OUT_JAVA/uniffi" -type f -maxdepth 4 -print
for lib in "${BUILT_LIBS[@]}"; do
  echo "库：$lib ($(wc -c < "$lib") bytes)"
done
