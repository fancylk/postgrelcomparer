#!/usr/bin/env bash
# 端到端验证：双 PostgreSQL 15、场景 SQL、运行工具、对源执行 DDL+DML、用 pg_dump 比对数据
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=e2etest/lib.sh
source "$ROOT/e2etest/lib.sh"

SOURCE_URL="${SOURCE_URL:-postgres://postgres:postgres@127.0.0.1:55432/postgres}"
TARGET_URL="${TARGET_URL:-postgres://postgres:postgres@127.0.0.1:55433/postgres}"
OUT_DIR="${OUT_DIR:-$ROOT/e2etest/out}"

need_cmd docker
need_cmd psql
need_cmd pg_dump

echo "==> 启动 PostgreSQL 15 (docker compose)"
docker compose -f "$ROOT/e2etest/docker-compose.e2e.yml" up -d

echo "==> 等待实例可连接"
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

echo "==> 断言：须生成对仅源表 app.only_source 的幂等 DROP（删除源侧多余基表）"
if ! grep -Fq 'DROP TABLE IF EXISTS "app"."only_source" CASCADE;' "$DDL_SQL"; then
  echo "失败: incremental_schema.sql 中缺少对 app.only_source 的 DROP 语句" >&2
  head -30 "$DDL_SQL" >&2 || true
  exit 1
fi

echo "==> 对源执行 DDL"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$DDL_SQL"

echo "==> 对源执行 DML"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$DML_SQL"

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
