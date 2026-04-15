#!/usr/bin/env bash
# 最小场景：目标仅有 public.keep，源多 app.extra_only；验证生成 DROP 且执行后源与目标一致。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=e2etest/lib.sh
source "$ROOT/e2etest/lib.sh"

SOURCE_URL="${SOURCE_URL:-postgres://postgres:postgres@127.0.0.1:55432/postgres}"
TARGET_URL="${TARGET_URL:-postgres://postgres:postgres@127.0.0.1:55433/postgres}"
OUT_DIR="${OUT_DIR:-$ROOT/e2etest/out-drop-extra-small}"

need_cmd docker
need_cmd psql
need_cmd pg_dump

echo "==> 清理并启动 PostgreSQL 15"
docker compose -f "$ROOT/e2etest/docker-compose.e2e.yml" down -v >/dev/null 2>&1 || true
docker compose -f "$ROOT/e2etest/docker-compose.e2e.yml" up -d

wait_pg "$TARGET_URL" "目标库"
wait_pg "$SOURCE_URL" "源库"

echo "==> 灌入最小 schema / 数据"
psql "$TARGET_URL" -v ON_ERROR_STOP=1 <<'SQL'
DROP SCHEMA IF EXISTS app CASCADE;
CREATE SCHEMA app;
CREATE TABLE public.keep (id int PRIMARY KEY);
INSERT INTO public.keep (id) VALUES (1);
SQL

psql "$SOURCE_URL" -v ON_ERROR_STOP=1 <<'SQL'
DROP SCHEMA IF EXISTS app CASCADE;
CREATE SCHEMA app;
CREATE TABLE public.keep (id int PRIMARY KEY);
INSERT INTO public.keep (id) VALUES (1);
CREATE TABLE app.extra_only (x int PRIMARY KEY);
INSERT INTO app.extra_only (x) VALUES (42);
SQL

echo "==> 运行 postgrelcomparer（默认启用删除源侧多余表）"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"
cargo run --quiet --release -- \
  --source-url "$SOURCE_URL" \
  --target-url "$TARGET_URL" \
  --output-dir "$OUT_DIR" \
  --compare-content both \
  --sql-output-mode split

DDL_SQL="$OUT_DIR/incremental_schema.sql"
DML_SQL="$OUT_DIR/incremental_data.sql"
test -f "$DDL_SQL"
test -f "$DML_SQL"

echo "==> 断言：结构 SQL 含 app.extra_only 的 DROP"
if ! grep -Fq 'DROP TABLE IF EXISTS "app"."extra_only" CASCADE;' "$DDL_SQL"; then
  echo "失败: 未生成对 app.extra_only 的 DROP" >&2
  head -40 "$DDL_SQL" >&2 || true
  exit 1
fi

echo "==> 对源执行 DDL + DML"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$DDL_SQL"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$DML_SQL"

echo "==> 断言：源侧多余表已删除"
reg=$(psql "$SOURCE_URL" -tAc "SELECT to_regclass('app.extra_only');" | tr -d '[:space:]')
if [[ -n "$reg" ]]; then
  echo "失败: app.extra_only 仍存在 (to_regclass=$reg)" >&2
  exit 1
fi

echo "==> 断言：源与目标 public 数据一致"
dump_keep() {
  local url="$1"
  pg_dump "$url" --data-only --column-inserts --no-owner --no-privileges \
    -n public -t public.keep 2>/dev/null \
    | grep -E '^INSERT INTO' \
    | sort
}

dump_keep "$SOURCE_URL" > "$OUT_DIR/src_keep.sql"
dump_keep "$TARGET_URL" > "$OUT_DIR/tgt_keep.sql"
if ! diff -q "$OUT_DIR/src_keep.sql" "$OUT_DIR/tgt_keep.sql" >/dev/null; then
  echo "失败: public.keep INSERT 不一致" >&2
  diff -u "$OUT_DIR/src_keep.sql" "$OUT_DIR/tgt_keep.sql" | head -40 >&2 || true
  exit 1
fi

echo "==> 场景二：--drop-extra-source-tables false 时不生成对多余表的 DROP"
docker compose -f "$ROOT/e2etest/docker-compose.e2e.yml" down -v >/dev/null 2>&1 || true
docker compose -f "$ROOT/e2etest/docker-compose.e2e.yml" up -d
wait_pg "$TARGET_URL" "目标库"
wait_pg "$SOURCE_URL" "源库"

psql "$TARGET_URL" -v ON_ERROR_STOP=1 <<'SQL'
DROP SCHEMA IF EXISTS app CASCADE;
CREATE SCHEMA app;
CREATE TABLE public.keep (id int PRIMARY KEY);
INSERT INTO public.keep (id) VALUES (1);
SQL

psql "$SOURCE_URL" -v ON_ERROR_STOP=1 <<'SQL'
DROP SCHEMA IF EXISTS app CASCADE;
CREATE SCHEMA app;
CREATE TABLE public.keep (id int PRIMARY KEY);
INSERT INTO public.keep (id) VALUES (1);
CREATE TABLE app.extra_only (x int PRIMARY KEY);
INSERT INTO app.extra_only (x) VALUES (99);
SQL

OUT_DIR2="$ROOT/e2etest/out-drop-extra-small-flag-off"
rm -rf "$OUT_DIR2"
mkdir -p "$OUT_DIR2"
cargo run --quiet --release -- \
  --source-url "$SOURCE_URL" \
  --target-url "$TARGET_URL" \
  --output-dir "$OUT_DIR2" \
  --compare-content both \
  --sql-output-mode split \
  --drop-extra-source-tables false

DDL2="$OUT_DIR2/incremental_schema.sql"
if grep -Fq 'DROP TABLE IF EXISTS "app"."extra_only" CASCADE;' "$DDL2"; then
  echo "失败: 关闭删除源侧多余表时不应出现 app.extra_only 的 DROP" >&2
  head -50 "$DDL2" >&2 || true
  exit 1
fi

echo "==> [e2e-drop-extra-source-small] 通过"
