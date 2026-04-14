# AGENTS.md — postgrelcomparer

Rust CLI that compares two PostgreSQL databases and emits incremental DDL, DML, and a Chinese `summary.txt`. Requires source and target `server_version_num` to match.

## Build & Run

- **Rust 1.83+** required (Cargo.lock pins dependency versions to avoid `edition2024` parse failures on older Cargo).
- Build: `cargo build --release`
- Run: `cargo run --release -- [ARGS]` (note `--` separator)
- No special env setup beyond Rust toolchain.

## Testing

- **Unit tests**: `cargo test` (runs `tests/emit_tests.rs`, `tests/table_filter_tests.rs`; no DB needed)
- **E2E tests** (require Docker + `psql` + `pg_dump` on host):
 - Main scenario: `./e2etest/e2e-docker.sh`
 - Table-filter scenario: `./e2etest/e2e-table-filters.sh`
  - Rust wrapper (ignored by default): `cargo test --test e2e_table_filters -- --ignored --nocapture`
- E2E spins up two `postgres:15-alpine` containers via `e2etest/docker-compose.e2e.yml` (source on 55432, target on 55433).

## Project Structure

- `src/main.rs` — CLI entrypoint, config/CLI/env merging, `#[tokio::main]`
- `src/cli.rs` — clap `Args` struct + `ResolvedArgs`
- `src/config_file.rs` — TOML config deserialization (`FileConfig`)
- `src/conn.rs` — `tokio-postgres` connection helper
- `src/introspect.rs` — `TableId`, `ServerInfo`, `TableSchema`, `ColumnDef`; queries `pg_catalog` for table metadata
- `src/schema_diff.rs` — column-level diff, CREATE TABLE, ALTER COLUMN, primary key realignment
- `src/data_diff.rs` — PK-based INSERT/UPDATE/DELETE; no-PK fallback via `ctid` + `md5` multiset alignment
- `src/relation_objects.rs` — indexes, CHECK constraints, foreign keys, triggers, sequence OWNED BY
- `src/emit.rs` — `quote_ident` / `quote_literal` SQL escaping utilities
- `src/summary.rs` — Chinese-language summary report builder
- `src/table_filter.rs` — `TableFilter` (include/exclude logic) and `parse_table_specs`
- `src/run.rs` — main orchestration: connect, introspect, diff, write `incremental.ddl`/`incremental.dml`/`summary.txt`

## Key Design Decisions

- **Single binary, no ORM** — uses `tokio-postgres` directly with raw SQL against `pg_catalog`.
- **Version gate** — exits with error if source and target `server_version_num` differ.
- **No-PK tables** — use physical `ctid` + row `md5` for multiset diff; generated DML is sensitive to VACUUM FULL changing ctids.
- **Foreign keys deferred** — FK `ADD CONSTRAINT` statements are collected and emitted at the end of DDL to avoid ordering issues.
- **Table filtering** — schema and data dimensions have independent include/exclude; see `--schema-tables`, `--data-tables`, `--schema-exclude-tables`, `--data-exclude-tables`, and `[schema]`/`[data]` TOML sections.
- **Config priority** — CLI args > env vars (`SOURCE_URL`/`TARGET_URL`/`OUTPUT_DIR`) > TOML config file > defaults (`./out`).
- **SQL generation** — column literals use `quote_nullable()` server-side; identifier quoting uses `"double-quote"` convention.

## Output Files

All written to `output_dir` (default `./out`):
- `incremental.ddl` — schema alignment DDL (CREATE TABLE, ALTER COLUMN, indexes, constraints, triggers, sequence OWNED BY)
- `incremental.dml` — data alignment DML (INSERT/UPDATE/DELETE)
- `summary.txt` — Chinese summary with version info, filter scope, and per-table change counts

## Conventions

- `anyhow` for error handling throughout; `thiserror` not used.
- `BTreeMap`/`BTreeSet` for deterministic ordering.
- All public types live in `src/lib.rs` module re-exports.
- Edition 2021, no async runtime other than tokio.
