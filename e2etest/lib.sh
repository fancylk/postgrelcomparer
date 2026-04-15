#!/usr/bin/env bash
# E2E 公共函数：由各 e2e 脚本 `source`（路径相对于仓库根目录）。
# shellcheck shell=bash

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "缺少命令: $1" >&2
    exit 1
  }
}

# 等待 PostgreSQL 可连接（最多约 90 秒）
wait_pg() {
  local url="$1"
  local name="$2"
  local i
  for i in $(seq 1 90); do
    if psql "$url" -v ON_ERROR_STOP=1 -c "SELECT 1" >/dev/null 2>&1; then
      echo "    $name 就绪"
      return 0
    fi
    sleep 1
  done
  echo "超时: 无法连接 $name ($url)" >&2
  exit 1
}
