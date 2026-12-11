#!/usr/bin/env bash
#
# 构建 codebase-translate 发布包。
# 用法: deploy/build.sh [--target <triple>] [--no-package] [--profile <release|debug>] [--no-strip]
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$ROOT_DIR"

TARGET=""
PACKAGE=1
PROFILE="release"
STRIP=1

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) TARGET="${2:?--target 需要参数}"; shift 2 ;;
    --no-package) PACKAGE=0; shift ;;
    --profile) PROFILE="${2:?--profile 需要参数}"; shift 2 ;;
    --no-strip) STRIP=0; shift ;;
    -h|--help) sed -n '2,5p' "$0"; exit 0 ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done

if ! command -v cargo >/dev/null 2>&1; then
  echo "错误: 未找到 cargo，请先安装 Rust 工具链 (https://rustup.rs)。" >&2
  exit 1
fi

# 版本号：优先 git describe，回退 Cargo.toml version
VERSION="$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"(.*)".*/\1/')"
if git rev-parse --git-dir >/dev/null 2>&1; then
  GIT_VER="$(git describe --tags --always --dirty 2>/dev/null || true)"
  if [[ -n "$GIT_VER" ]]; then VERSION="$GIT_VER"; fi
fi

echo "==> 构建 codebase-translate profile=$PROFILE version=$VERSION target=${TARGET:-host}"
BUILD_ARGS=(build)
if [[ "$PROFILE" == "release" ]]; then BUILD_ARGS+=(--release); fi
if [[ -n "$TARGET" ]]; then BUILD_ARGS+=(--target "$TARGET"); fi
cargo "${BUILD_ARGS[@]}"

# 定位构建产物
BIN_NAME="translator"
if [[ -n "$TARGET" ]]; then
  BIN_PATH="$ROOT_DIR/target/$TARGET/$PROFILE/$BIN_NAME"
else
  BIN_PATH="$ROOT_DIR/target/$PROFILE/$BIN_NAME"
fi
if [[ ! -f "$BIN_PATH" ]]; then
  echo "错误: 未找到构建产物 $BIN_PATH" >&2
  exit 1
fi

if [[ "$STRIP" == "1" && "$PROFILE" == "release" ]] && command -v strip >/dev/null 2>&1; then
  echo "==> strip $BIN_PATH"
  strip "$BIN_PATH" || true
fi

if [[ "$PACKAGE" == "0" ]]; then
  echo "==> 跳过打包。产物: $BIN_PATH"
  exit 0
fi

# 平台标记
OS_RAW="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH_RAW="$(uname -m)"
case "$OS_RAW" in
  linux) OS="linux" ;;
  darwin) OS="macos" ;;
  *) OS="$OS_RAW" ;;
esac
PLATFORM="${OS}-${ARCH_RAW}"

PKG_NAME="codebase-translate-${VERSION}-${PLATFORM}"
DIST_DIR="$ROOT_DIR/dist"
STAGE="$DIST_DIR/$PKG_NAME"
rm -rf "$STAGE"
mkdir -p "$STAGE/bin" "$STAGE/config"

cp "$BIN_PATH" "$STAGE/bin/$BIN_NAME"
chmod 0755 "$STAGE/bin/$BIN_NAME"
cp "$SCRIPT_DIR/config/translator.toml.example" "$STAGE/config/" 2>/dev/null || true
cp "$SCRIPT_DIR/config/translator.project.toml.example" "$STAGE/config/" 2>/dev/null || true
cp "$SCRIPT_DIR/config/env.example" "$STAGE/config/" 2>/dev/null || true
cp "$ROOT_DIR/README.md" "$STAGE/" 2>/dev/null || true
cp "$SCRIPT_DIR/README.md" "$STAGE/deploy-README.md" 2>/dev/null || true

( cd "$STAGE" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS )

TARBALL="$DIST_DIR/${PKG_NAME}.tar.gz"
tar -C "$DIST_DIR" -czf "$TARBALL" "$PKG_NAME"
echo "==> 发布包: $TARBALL"
sha256sum "$TARBALL" || true
