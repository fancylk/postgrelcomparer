#!/usr/bin/env bash
# 端到端验证：双 PostgreSQL 15、场景 SQL、运行工具、对目标执行 DDL+DML、用 pg_dump 比对数据
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SOURCE_URL="${SOURCE_URL:-postgres://postgres:postgres@127.0.0.1:55432/postgres}"
TARGET_URL="${TARGET_URL:-postgres://postgres:postgres@127.0.0.1:55433/postgres}"
OUT_DIR="${OUT_DIR:-$ROOT/e2etest/out}"

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "缺少命令: $1" >&2
    exit 1
  }
}

need_cmd docker
need_cmd psql
need_cmd pg_dump

echo "==> 启动 PostgreSQL 15 (docker compose)"
docker compose -f "$ROOT/e2etest/docker-compose.e2e.yml" up -d

echo "==> 等待实例可连接"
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

wait_pg "$TARGET_URL" "目标库"
wait_pg "$SOURCE_URL" "源库"

echo "==> 初始化目标库"
psql "$TARGET_URL" -v ON_ERROR_STOP=1 -f "$ROOT/e2etest/sql/01_target.sql"

echo "==> 初始化源库"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$ROOT/e2etest/sql/02_source.sql"

echo "==> 运行 postgrelcomparer"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"
cargo run --quiet --release -- \
  --source-url "$SOURCE_URL" \
  --target-url "$TARGET_URL" \
  --output-dir "$OUT_DIR"

test -f "$OUT_DIR/summary.txt"

DDL_SQL="$OUT_DIR/incremental_schema.sql"
DML_SQL="$OUT_DIR/incremental_data.sql"
test -f "$DDL_SQL"
test -f "$DML_SQL"

echo "==> 对目标执行 DDL"
psql "$TARGET_URL" -v ON_ERROR_STOP=1 -f "$DDL_SQL"

echo "==> 对目标执行 DML"
psql "$TARGET_URL" -v ON_ERROR_STOP=1 -f "$DML_SQL"

echo "==> 校验：public + app 数据与源一致（pg_dump --column-inserts，排序后 diff）"
dump_inserts() {
  local url="$1"
  pg_dump "$url" --data-only --column-inserts --no-owner --no-privileges \
    -n public -n app 2>/dev/null \
    | grep -E '^INSERT INTO' \
    | sort
}

dump_inserts "$SOURCE_URL" > "$OUT_DIR/source_inserts_sorted.sql"
dump_inserts "$TARGET_URL" > "$OUT_DIR/target_inserts_sorted.sql"

if ! diff -q "$OUT_DIR/source_inserts_sorted.sql" "$OUT_DIR/target_inserts_sorted.sql" >/dev/null; then
  echo "失败: INSERT 集合与源不一致" >&2
  diff -u "$OUT_DIR/source_inserts_sorted.sql" "$OUT_DIR/target_inserts_sorted.sql" | head -80 >&2 || true
  exit 1
fi

echo "==> 通过: 目标库 public/app 行数据与源库一致"
echo "输出目录: $OUT_DIR"
