#!/usr/bin/env bash
#
# 卸载 codebase-translate。
# 用法: deploy/uninstall.sh [--prefix DIR] [--config-dir DIR] [--purge] [--yes]
#
set -euo pipefail

if [[ "$(id -u)" -eq 0 ]]; then DEFAULT_PREFIX="/usr/local"; else DEFAULT_PREFIX="$HOME/.local"; fi
PREFIX="$DEFAULT_PREFIX"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/codebase-translate"
PURGE=0
YES=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix) PREFIX="${2:?--prefix 需要参数}"; shift 2 ;;
    --config-dir) CONFIG_DIR="${2:?--config-dir 需要参数}"; shift 2 ;;
    --purge) PURGE=1; shift ;;
    --yes|-y) YES=1; shift ;;
    -h|--help) sed -n '2,4p' "$0"; exit 0 ;;
    *) echo "未知参数: $1" >&2; exit 2 ;;
  esac
done

BIN="$PREFIX/bin/translator"
if [[ -f "$BIN" ]]; then
  rm -f "$BIN"
  echo "==> 已删除: $BIN"
else
  echo "==> 未找到: $BIN (跳过)"
fi

if [[ "$PURGE" == "1" && -d "$CONFIG_DIR" ]]; then
  if [[ "$YES" != "1" ]]; then
    if [[ -t 0 ]]; then
      read -r -p "将删除配置目录 $CONFIG_DIR（含密钥），确认? [y/N] " ans
      if [[ "$ans" != "y" && "$ans" != "Y" ]]; then
        echo "已取消清理配置目录。"
        exit 0
      fi
    else
      echo "非交互环境未指定 --yes，跳过清理配置目录: $CONFIG_DIR"
      exit 0
    fi
  fi
  rm -rf "$CONFIG_DIR"
  echo "==> 已删除配置目录: $CONFIG_DIR"
fi

echo "卸载完成。"
