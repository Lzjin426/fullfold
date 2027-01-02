#!/usr/bin/env bash
set -euo pipefail

# 候选阶段唯一一次 Linux x86_64 dist 正式包构建（手动 ci.yml candidate job 调用）。
# 产物只落平台原包与 SHA256SUMS.txt 片段；release.yml 发布环节只消费/校验同一原包，不再编译。
#
# 用法：scripts/package_linux_release.sh vX.Y.Z <out_dir>
# 默认 dist 瘦身档、固定正式版身份；构建参数与既有 release.yml Linux 步骤保持一致。

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAG="${1:-}"
OUT_DIR="${2:-}"
if [[ -z "$TAG" || -z "$OUT_DIR" ]]; then
  echo "Usage: scripts/package_linux_release.sh vX.Y.Z <out_dir>" >&2
  exit 1
fi

cd "$ROOT_DIR"

# 校验目标 tag 与当前提交 Cargo.toml 版本一致，并回读完整提交 SHA（错版/短 SHA 直接拒绝）。
RESOLVED="$(python3 scripts/release_candidate.py resolve-tag --tag "$TAG" --commit HEAD --format env)"
TAG=""
VERSION=""
COMMIT=""
eval "$RESOLVED"
if [[ -z "$TAG" || -z "$VERSION" || -z "$COMMIT" ]]; then
  echo "无法解析候选版本/tag/提交" >&2
  exit 1
fi
echo "Linux candidate source commit: ${COMMIT} (tag=${TAG}, version=${VERSION})"

export FULLFOLD_DEV_EDITION=0

REMAPPED=()
add_remap() {
  local target="$1"
  local from="${2%/}"
  if [[ -n "$from" ]]; then
    REMAPPED+=("--remap-path-prefix=${from}=${target}")
  fi
}
# 先父目录后更具体前缀；Rust 后匹配优先，更具体映射覆盖父目录映射。
add_remap "/build/home" "${HOME:-}"
add_remap "/build/workspace" "${GITHUB_WORKSPACE:-$ROOT_DIR}"
add_remap "/build/cargo" "${CARGO_HOME:-${HOME:-}/.cargo}"
add_remap "/build/rustup" "${RUSTUP_HOME:-${HOME:-}/.rustup}"
add_remap "/build/runner-temp" "${RUNNER_TEMP:-}"
ENCODED_FLAGS="${CARGO_ENCODED_RUSTFLAGS:-}"
if [[ -z "${ENCODED_FLAGS}" ]] && [[ -n "${RUSTFLAGS:-}" ]]; then
  read -r -a EXISTING_RUSTFLAGS <<< "${RUSTFLAGS}"
  for flag in "${EXISTING_RUSTFLAGS[@]}"; do
    ENCODED_FLAGS+="${ENCODED_FLAGS:+$'\x1f'}${flag}"
  done
fi
for flag in "${REMAPPED[@]}"; do
  ENCODED_FLAGS+="${ENCODED_FLAGS:+$'\x1f'}${flag}"
done
export CARGO_ENCODED_RUSTFLAGS="${ENCODED_FLAGS}"
unset RUSTFLAGS || true
echo "Build-machine path remap enabled for workspace/home/cargo/rustup/runner-temp"

cargo build --profile dist --locked -p fullfold-app -p fullfold-cli

mkdir -p "$OUT_DIR"
STAGE_ROOT="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/fullfold-linux-candidate.XXXXXX")"
trap 'rm -rf "$STAGE_ROOT"' EXIT
STAGE="${STAGE_ROOT}/fullfold-${TAG}-linux-x86_64"
mkdir -p "$STAGE"
cp target/dist/fullfold "${STAGE}/fullfold"
cp target/dist/fullfold-cli "${STAGE}/fullfold-cli"
chmod +x "${STAGE}/fullfold" "${STAGE}/fullfold-cli"
test -x "${STAGE}/fullfold-cli"
cp assets/icons/fullfold-512.png "${STAGE}/fullfold.png"
cp LICENSE "${STAGE}/LICENSE"
tar -czf "${OUT_DIR}/Fullfold-${TAG}-linux-x86_64.tar.gz" -C "$STAGE_ROOT" "fullfold-${TAG}-linux-x86_64"

(
  cd "$OUT_DIR"
  rm -f SHA256SUMS.txt
  sha256sum "Fullfold-${TAG}-linux-x86_64.tar.gz" > SHA256SUMS.txt
  cat SHA256SUMS.txt
)
