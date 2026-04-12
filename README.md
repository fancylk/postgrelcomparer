# postgrelcomparer

使用 Rust 编写的 PostgreSQL 数据库对比工具：在**源库与目标库的 `server_version_num` 一致**的前提下，对比用户基表的结构与数据，生成可在目标库审阅执行的增量 **DDL**、**DML**，以及中文 **summary.txt**。

## 版本与兼容性

- 设计上面向 **PostgreSQL 14+**（通过 `information_schema` / `pg_catalog` 元数据与标准 SQL 生成语句）。
- 当前生态中较常见的大版本为 **16 / 17 / 18**（云厂商通常提供多版本可选；13 已在社区 EOL）。本仓库第一步里程碑：**若源与目标 `server_version_num` 不一致则直接报错退出**，避免跨主版本方言差异导致误生成。

## 构建

需要 **Rust 1.83+**（本仓库 `Cargo.lock` 固定了部分依赖版本，以避免新版 crate 使用 `edition2024` 导致旧版 Cargo 无法解析）。

```bash
cargo build --release
```

## 用法

### 配置文件（推荐）

在项目目录放置 `postgrelcomparer.toml`，或使用 `--config /path/to/file.toml`。文件中可写 `source_url`、`target_url`、`output_dir`，以及可选的 `tables` 数组。参见仓库根目录的 `postgrelcomparer.toml.example`。

**优先级**：配置文件提供默认值；**环境变量** `SOURCE_URL` / `TARGET_URL` / `OUTPUT_DIR` 与**命令行** `--source-url` 等可覆盖配置文件。同一键在命令行与环境变量同时出现时，以命令行为准。

`output_dir` 若三处都未设置，默认为 `./out`。

### 命令行

```bash
export SOURCE_URL='postgres://user:pass@host:5432/srcdb'
export TARGET_URL='postgres://user:pass@host:5432/dstdb'

cargo run --release -- \
  --source-url "$SOURCE_URL" \
  --target-url "$TARGET_URL" \
  --output-dir ./out \
  --tables public.t1,schema2.t2   # 可选；不传则对比源库中全部用户基表

# 或仅使用配置文件（且当前目录有 postgrelcomparer.toml）
cargo run --release

# 或显式指定配置路径
cargo run --release -- --config ./my-config.toml
```

输出：

- `incremental.ddl`：结构对齐（`CREATE TABLE`、列级 `ALTER`、注释掉的 `DROP` 提示等），**主键列不一致**时会生成 `DROP CONSTRAINT`（若能在目标库解析到主键约束名）及按源库定义的 `ADD CONSTRAINT … PRIMARY KEY`（尽量沿用源库约束名）；并包含**索引**、**CHECK 约束**、**外键**（靠后集中输出）、**用户触发器**、**序列 OWNED BY** 等对象的增量语句
- `incremental.dml`：数据对齐（有主键：`INSERT`/`UPDATE`/`DELETE`；无主键：按 `ctid` + 行 `md5`  multiset 对齐，生成逐行 `DELETE` 与从源库取值字面量的 `INSERT`）
- `summary.txt`：中文汇总（版本号、表结构变化描述、按表的增删改条数）

## 集成测试（Docker Compose + PostgreSQL 15）

仓库提供 `docker-compose.e2e.yml` 启动**两个** `postgres:15-alpine`（源 `55432`，目标 `55433`），以及 `e2e/sql/` 下的场景脚本，覆盖：

| 场景 | 说明 |
|------|------|
| 列增删改 | 目标缺列 `email`，源有 `NOT NULL DEFAULT` |
| 主键表数据 | `parents`：更新、删除多余行、插入新行 |
| 外键 + CHECK | `children`：增行、加 `CHECK` |
| 索引 | 目标缺二级索引，源有 `CREATE INDEX` |
| 无主键 multiset | `no_pk`：重复行 + 行数对齐（`DELETE`/`INSERT`） |
| 触发器 | 目标缺 `BEFORE UPDATE` 触发器 |
| serial / OWNED BY | `serial_t` 多一行 + 序列归属 |
| 仅源存在的表 | `app.only_source`：`CREATE` + 全量 `INSERT` |

```bash
./scripts/e2e-docker.sh
```

依赖：本机 **Docker**、**psql**、**pg_dump**、已能 `cargo build --release`。脚本会在 `e2e/out` 生成对比结果，对目标执行 DDL/DML 后，用 **排序后的 `INSERT` 语句** 与源库做 diff 校验。

单元测试：`cargo test`（`tests/emit_tests.rs` 等）。

## 说明与限制

- 数据对比默认覆盖**源库中全部用户基表**；`--tables` 可限定表集合（`schema.table` 或默认 `public` 下的表名）。
- 无主键表使用物理 `ctid` 定位需删除的多余行；**重复执行同一批 DML 前应确保目标表未被 VACUUM FULL 等改写 ctid**，否则需重新生成。
- 跨类型 `ALTER ... TYPE ... USING` 等复杂场景可能需要人工复核。
