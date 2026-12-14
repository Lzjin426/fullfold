#!/usr/bin/env bash
# 一键构建 Fullfold 网页在线演示包（WASM + 静态资源）。
#
# 产出：website/demo/（已被 .gitignore 忽略，线上由官网同目录托管）
#   index.html            页面与启动胶水
#   pkg/                  wasm-bindgen 生成的 JS 胶水与 .wasm
#   fonts/                Inter / JetBrains Mono（OFL）
#   assets/icons/         界面用到的图标子集（gpui-kit-assets）
#   demo-assets/showcase/ 内置 24 图样本；若本机存在官方演示素材库
#                         （FULLFOLD_SHOWCASE_KIT 或系统盘临时目录下的
#                         fullfold-showcase-kit），额外生成 63 图 WebP、
#                         精选剪藏与 manifest.json，运行时按需加载。
#
# 用法：
#   scripts/build_web_demo.sh            # 构建并组装
#   FULLFOLD_SHOWCASE_KIT=/path/to/kit scripts/build_web_demo.sh
#   WASM_BINDGEN=/path/to/wasm-bindgen scripts/build_web_demo.sh
#   WASM_OPT=/path/to/wasm-opt scripts/build_web_demo.sh   # 或 WASM_OPT=0 跳过
#
# 依赖：rustup target（wasm32-unknown-unknown）、wasm-bindgen CLI（版本需与
# Cargo.lock 里的 wasm-bindgen crate 一致，当前为 0.2.x 匹配 0.2.130）。
# 可选：binaryen 的 wasm-opt（自动探测 PATH 与 Windows 便携目录，缺失时跳过）。
# 外置演示素材库需要 Pillow；没有外置库时不会导入 Pillow，CI 照常出包。
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET=wasm32-unknown-unknown
PROFILE=web
OUT=website/demo
# Cargo 的 target 目录可能被全局 config.toml 重定向（本仓文档也推荐 sccache + 共享
# target-dir）；以 `cargo metadata` 的真相源定位 wasm，避免写死 target/。
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"].replace("\\", "/"))')"
WASM="$TARGET_DIR/$TARGET/$PROFILE/fullfold_web.wasm"

if ! rustup target list --installed | grep -qx "$TARGET"; then
  echo "缺少 wasm 目标，先执行：rustup target add $TARGET" >&2
  exit 1
fi

BINDGEN="${WASM_BINDGEN:-}"
if [[ -z "$BINDGEN" ]]; then
  BINDGEN="$(command -v wasm-bindgen || true)"
fi
if [[ -z "$BINDGEN" || ! -x "$BINDGEN" ]]; then
  echo "找不到 wasm-bindgen CLI：安装与 Cargo.lock 匹配的版本，例如" >&2
  echo "  cargo install wasm-bindgen-cli --version 0.2.130" >&2
  echo "或用 WASM_BINDGEN=/path/to/wasm-bindgen 指定二进制。" >&2
  exit 1
fi

echo "==> cargo build -p fullfold-web ($PROFILE, $TARGET)"
cargo build -p fullfold-web --lib --target "$TARGET" --profile "$PROFILE" --locked

echo "==> wasm-bindgen"
rm -rf "$OUT"
mkdir -p "$OUT"
"$BINDGEN" --target web \
  --out-dir "$OUT/pkg" \
  --out-name fullfold_web \
  --no-typescript \
  "$WASM"

echo "==> 静态资源"
cp crates/web/index.html "$OUT/index.html"
python3 scripts/web_demo_assets.py "$OUT"
python3 scripts/web_demo_showcase.py "$OUT"

# 体积优化：binaryen 的 wasm-opt 在 wasm-bindgen 之后运行（不影响特性探测），
# -Oz + 去调试/名称段通常能再小 6–8 MB。查找顺序：
#   1) WASM_OPT 环境变量指向的二进制；
#   2) PATH 里的 wasm-opt；
#   3) Windows 便携版默认目录 <系统盘>\temp\ff-binaryen\*\bin\wasm-opt.exe
#      （下载解压用，绝不入库）。WASM_OPT=0|none|skip 显式跳过，
#      用于模拟没有 binaryen 的普通 CI/开发机。
# 没有 wasm-opt 时优雅跳过并照常出包（退出 0）。
WASM_OPT_BIN="${WASM_OPT:-}"
if [[ -z "$WASM_OPT_BIN" ]]; then
  WASM_OPT_BIN="$(command -v wasm-opt || true)"
fi
if [[ -z "$WASM_OPT_BIN" ]]; then
  shopt -s nullglob
  for candidate in \
    "${SystemDrive:-C:}/temp/ff-binaryen"/*/bin/wasm-opt.exe \
    "/c/temp/ff-binaryen"/*/bin/wasm-opt.exe; do
    if [[ -x "$candidate" ]]; then
      WASM_OPT_BIN="$candidate"
      break
    fi
  done
  shopt -u nullglob
fi
WASM_OPT_SKIP=""
if [[ "$WASM_OPT_BIN" =~ ^(0|none|skip)$ ]]; then
  WASM_OPT_SKIP="$WASM_OPT_BIN"
  WASM_OPT_BIN=""
fi

WASM_FILE="$OUT/pkg/fullfold_web_bg.wasm"
if [[ -n "$WASM_OPT_BIN" && -x "$WASM_OPT_BIN" ]]; then
  BEFORE_BYTES="$(wc -c < "$WASM_FILE")"
  echo "==> wasm-opt -Oz（$WASM_OPT_BIN）"
  # 只开启 Rust 默认会发出的 wasm 特性；`--all-features` 会启用 compact-imports
  # 等新提案，导致常见浏览器 instantiate 失败。
  "$WASM_OPT_BIN" \
    --enable-bulk-memory --enable-mutable-globals --enable-sign-ext \
    --enable-nontrapping-float-to-int --enable-multivalue --enable-reference-types \
    -Oz --strip-debug --strip-dwarf --strip-producers \
    "$WASM_FILE" -o "$WASM_FILE"
  AFTER_BYTES="$(wc -c < "$WASM_FILE")"
  echo "wasm-opt: $BEFORE_BYTES -> $AFTER_BYTES bytes" \
    "（$((BEFORE_BYTES / 1024)) -> $((AFTER_BYTES / 1024)) KiB）"
elif [[ -n "$WASM_OPT_SKIP" ]]; then
  echo "提示：已按 WASM_OPT=$WASM_OPT_SKIP 跳过 wasm-opt" >&2
elif [[ -n "${WASM_OPT:-}" ]]; then
  echo "提示：WASM_OPT=${WASM_OPT} 不可执行，跳过 wasm-opt" >&2
else
  echo "提示：未找到 wasm-opt（binaryen），跳过 wasm-opt" >&2
fi

# 缓存版本：用最终 wasm 内容哈希替换 demo 页占位符（JS 胶水与 wasm 同版本），
# 老访客不会命中旧的 23 MB wasm 缓存。官网根页的 preload/iframe 版本串保持同一值。
WEB_VERSION="$(python3 -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest()[:12])' "$WASM_FILE")"
python3 - "$OUT/index.html" "$WEB_VERSION" <<'PY'
import pathlib
import sys

path = pathlib.Path(sys.argv[1])
path.write_text(
    path.read_text(encoding="utf-8").replace("__FULLFOLD_WEB_VERSION__", sys.argv[2]),
    encoding="utf-8",
)
PY
echo "缓存版本：$WEB_VERSION"

echo "==> 完成：$OUT"
du -sh "$OUT"
du -h "$OUT/pkg/fullfold_web_bg.wasm"
echo
echo "本地预览："
echo "  python3 -m http.server 8017 -d $OUT"
echo "  打开 http://127.0.0.1:8017/"
