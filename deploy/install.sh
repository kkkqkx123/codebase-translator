#!/usr/bin/env bash
#
# 安装 codebase-translate 到目标前缀，并落位示例配置。
# 用法: deploy/install.sh [--prefix DIR] [--config-dir DIR] [--bin PATH] [--no-config] [--force]
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

if [[ "$(id -u)" -eq 0 ]]; then DEFAULT_PREFIX="/usr/local"; else DEFAULT_PREFIX="$HOME/.local"; fi
PREFIX="$DEFAULT_PREFIX"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/codebase-translate"
BIN=""
DO_CONFIG=1
FORCE=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix) PREFIX="${2:?--prefix 需要参数}"; shift 2 ;;
    --config-dir) CONFIG_DIR="${2:?--config-dir 需要参数}"; shift 2 ;;
    --bin) BIN="${2:?--bin 需要参数}"; shift 2 ;;
    --no-config) DO_CONFIG=0; shift ;;
    --force) FORCE=1; shift ;;
    -h|--help) sed -n '2,4p' "$0"; exit 0 ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done

# 定位二进制
if [[ -z "$BIN" ]]; then
  for c in "$ROOT_DIR"/dist/*/bin/translator "$ROOT_DIR/target/release/translator" "$ROOT_DIR/target/debug/translator"; do
    if [[ -f "$c" ]]; then BIN="$c"; break; fi
  done
fi
if [[ -z "$BIN" || ! -f "$BIN" ]]; then
  echo "错误: 未找到二进制，请先运行 deploy/build.sh，或用 --bin 指定路径。" >&2
  exit 1
fi

INSTALL_BIN="$PREFIX/bin/translator"
if [[ -e "$INSTALL_BIN" && "$FORCE" != "1" ]]; then
  echo "错误: $INSTALL_BIN 已存在，使用 --force 覆盖。" >&2
  exit 1
fi
mkdir -p "$PREFIX/bin"
install -m 0755 "$BIN" "$INSTALL_BIN"
echo "==> 已安装二进制: $INSTALL_BIN"

if [[ "$DO_CONFIG" == "1" ]]; then
  mkdir -p "$CONFIG_DIR"
  CFG="$CONFIG_DIR/translator.toml"
  if [[ ! -e "$CFG" || "$FORCE" == "1" ]]; then
    cp "$SCRIPT_DIR/config/translator.toml.example" "$CFG"
    echo "==> 已写入全局配置示例: $CFG"
  else
    echo "==> 已存在全局配置，跳过: $CFG"
  fi
  ENVF="$CONFIG_DIR/.env"
  if [[ ! -e "$ENVF" ]]; then
    cp "$SCRIPT_DIR/config/env.example" "$ENVF"
    chmod 0600 "$ENVF"
    echo "==> 已写入环境变量示例: $ENVF (请填入真实密钥)"
  else
    echo "==> 已存在 .env，跳过（保留已有密钥）: $ENVF"
  fi
fi

echo
echo "安装完成。下一步："
echo "  1) 编辑 $CONFIG_DIR/.env 填入 API 密钥"
echo "  2) 确保 $PREFIX/bin 在 PATH 中"
echo "  3) 运行: translator validate && translator translate . --target-lang en"
