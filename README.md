# postgrelcomparer

使用 Rust 编写的 PostgreSQL 数据库对比工具：在**源库与目标库的 `server_version_num` 一致**的前提下，对比用户基表的结构与数据，生成可在**源库**审阅执行、使其对齐**目标库**状态的增量 **DDL**、**DML**，以及中文 **summary.txt**。

## 版本与兼容性

- 设计上面向 **PostgreSQL 14+**（通过 `information_schema` / `pg_catalog` 元数据与标准 SQL 生成语句）。
- 当前生态中较常见的大版本为 **16 / 17 / 18**（云厂商通常提供多版本可选；13 已在社区 EOL）。本仓库第一步里程碑：**若源与目标 `server_version_num` 不一致则直接报错退出**，避免跨主版本方言差异导致误生成。

## 构建

需要 **Rust 1.83+**（本仓库 `Cargo.lock` 固定了部分依赖版本，以避免新版 crate 使用 `edition2024` 导致旧版 Cargo 无法解析）。

```bash
cargo build --release
```

## Docker 部署

镜像在容器内仅包含 **`postgrelcomparer` 二进制**与 **CA 证书**（用于 TLS）。数据库仍在你的网络中，通过连接串访问；**不要把密码写进镜像**，用环境变量或挂载的配置文件传入。

### 构建镜像

**方式一：本机 `docker build`**

```bash
docker build -t postgrelcomparer:latest .
```

**方式二：`docker compose` 在构建阶段打包（与仓库 `docker-compose.yml` 一致）**

```bash
docker compose build
```

多阶段构建基于 **`rust:1.83-bookworm`**，与仓库 `Cargo.lock` / MSRV 说明一致；构建上下文由根目录 **`.dockerignore`** 精简（不发送本地 `target/`、`out/` 等）。

### 使用 docker compose（推荐）

仓库根目录 **`docker-compose.yml`** 为完整示例：构建镜像 `postgrelcomparer:local`、挂载 `./out` 与 `postgrelcomparer.toml`。

1. 复制并编辑配置：`cp postgrelcomparer.toml.example postgrelcomparer.toml`，填写 `source_url`、`target_url`，并将 `output_dir` 设为 **`/work/out`**（与 compose 挂载目录一致）。若**只打算用环境变量**、不挂载配置文件，请先在 `docker-compose.yml` 中注释掉指向 `postgrelcomparer.toml` 的 `volumes` 行，否则在文件不存在时 `docker compose` 会报错。
2. 在项目根目录执行：

```bash
mkdir -p out
docker compose build
docker compose run --rm postgrelcomparer
```

结果会出现在宿主机 **`./out/`**，默认文件名（前缀 `incremental`、`both` + `split`）为：

- `incremental_schema.sql`、`incremental_data.sql`：结构 / 数据分文件
- `summary.txt`：中文汇总

可通过环境变量或 CLI 调整（与本地 `cargo run` 相同），例如合并单文件、关闭幂等以减小体积：

```bash
docker compose run --rm \
  -e SQL_OUTPUT_MODE=merged \
  -e IDEMPOTENT=false \
  postgrelcomparer
```

容器内支持的环境变量包括：`SOURCE_URL`、`TARGET_URL`、`OUTPUT_DIR`、`COMPARE_CONTENT`（`schema` / `data` / `both`）、`SQL_OUTPUT_MODE`（`split` / `merged`）、`OUTPUT_PREFIX`、`IDEMPOTENT`（`true` / `false`）。配置文件与 CLI 参数仍可覆盖上述默认值。

**仅环境变量、不用配置文件**时：

```bash
docker compose run --rm \
  -e SOURCE_URL='postgres://user:pass@host.docker.internal:5432/srcdb' \
  -e TARGET_URL='postgres://user:pass@host.docker.internal:5432/dstdb' \
  -e OUTPUT_DIR=/work/out \
  postgrelcomparer
```

- **Docker Desktop（macOS / Windows）**：访问宿主机上的 PostgreSQL 常用主机名 **`host.docker.internal`**。
- **Linux**：若 `host.docker.internal` 不可用，可在 `docker-compose.yml` 中取消注释 `extra_hosts`：

  ```yaml
  extra_hosts:
    - "host.docker.internal:host-gateway"
  ```

  或直接把连接串里的主机改为可解析的 IP / 服务名（如同一 compose 网络内的 `pg_source:5432`）。

### 直接使用 docker run

```bash
docker build -t postgrelcomparer:latest .
docker run --rm \
  -v "$(pwd)/out:/work/out" \
  -v "$(pwd)/postgrelcomparer.toml:/work/postgrelcomparer.toml:ro" \
  -w /work \
  postgrelcomparer:latest
```

工作目录为 `/work` 时，会自动读取 **`postgrelcomparer.toml`**（与本地行为一致）。也可追加参数，例如 `--config /work/my.toml`、`--migration-naming`（启用迁移目录命名时，`both` 模式需配合 `--sql-output-mode merged`，详见下文）。

### 与集成测试 compose 的区别

- **`docker-compose.yml`**：构建并运行本工具，用于生产/日常对比。
- **`docker-compose.e2e.yml`**：拉起两个 PostgreSQL 15，用于仓库自带 E2E 脚本，**不是**本工具的默认运行方式。

## 用法

### 配置文件（推荐）

在项目目录放置 `postgrelcomparer.toml`，或使用 `--config /path/to/file.toml`。文件中可写 `source_url`、`target_url`、`output_dir`，以及可选的 `tables`、**分维度**的 `[schema]` / `[data]`（各自 `include` / `exclude` 表名数组）。参见 `postgrelcomparer.toml.example`。

**连接语义（重要）**

- `source_url`：待迁移库（将执行生成 SQL）
- `target_url`：目标状态库（作为对齐基准）
- 生成物执行后，预期结果为：`source_url` 的结构和数据向 `target_url` 对齐

**表名筛选（结构与数据可分别指定）**

- **结构对比**与**数据对比**各自一套规则：在目标库用户基表集合上，先按 **include**（若未指定则视为「全部」），再减去 **exclude**（排除法）。
- 顶层 **`tables`**：在未为该维度单独配置 `[schema].include` / `[data].include` 时，**同时**作为结构与数据的 include 列表。
- 若配置文件中已写 `[schema].include` 或 `[data].include`，则顶层 `tables` **不再**合并到该维度的 include（仍可作为另一维度的默认值：例如只配了 `[schema].include` 时，`tables` 仍可作用于数据维度）。

**命令行**：`--schema-tables`、`--schema-exclude-tables`、`--data-tables`、`--data-exclude-tables`（均为逗号分隔 `schema.table` 或 `table`，默认 schema `public`）。`--schema-tables` / `--data-tables` 会覆盖对应维度的 include（含配置文件）；exclude 由 CLI 与配置文件合并。

**优先级**：配置文件提供默认值；**环境变量** `SOURCE_URL` / `TARGET_URL` / `OUTPUT_DIR` 与**命令行** `--source-url` 等可覆盖配置文件。同一键在命令行与环境变量同时出现时，以命令行为准。

`output_dir` 若三处都未设置，默认为 `./out`。

**对比维度与 SQL 文件名**：`--compare-content`（`schema` / `data` / `both`，默认 `both`）与 `--sql-output-mode`（`split` / `merged`，默认 `split`，仅在 `both` 时生效）。`--output-prefix` 默认 `incremental`，生成文件后缀均为 **`.sql`**：

- `both` + `split`：`{prefix}_schema.sql`（结构）、`{prefix}_data.sql`（数据）
- `both` + `merged`：`{prefix}.sql`（结构 + 数据合并）
- 仅 `schema` 或仅 `data`：`{prefix}.sql` 单文件

**迁移目录命名**：`--migration-naming` 在迁移根目录（`--migration-root-dir`，默认与 `output_dir` 相同）下查找最新 `Vx.y.z[.w]__*.sql`，在同目录生成下一版文件名（后缀默认 `__upgradesql.sql`，可由 `--migration-suffix` 配置）。**启用迁移命名时，`both` 不支持 `split`**，需使用 `merged` 或仅对比结构/数据。

**幂等 SQL**：`--idempotent` 默认 **开启**（生成 `IF NOT EXISTS`、`ON CONFLICT`、条件 `UPDATE` 等）；`--idempotent false` 可显著减小 SQL 体积，适合一次性执行场景。

`summary.txt` 开头的 **「对比范围（按表名）」** 会分别打印结构、数据维度的 include / exclude 说明，便于核对是否按表名同步了预期范围。

### 命令行

```bash
export SOURCE_URL='postgres://user:pass@host:5432/srcdb'
export TARGET_URL='postgres://user:pass@host:5432/dstdb'

cargo run --release -- \
  --source-url "$SOURCE_URL" \
  --target-url "$TARGET_URL" \
  --output-dir ./out \
  --tables public.t1,schema2.t2   # 可选：结构与数据同时限定

# 结构全量对比，但数据排除大表
cargo run --release -- \
  --source-url "$SOURCE_URL" --target-url "$TARGET_URL" \
  --data-exclude-tables public.large_events

# 或仅使用配置文件（且当前目录有 postgrelcomparer.toml）
cargo run --release

# 或显式指定配置路径
cargo run --release -- --config ./my-config.toml
```

输出（`summary.txt` 始终写入 `output_dir`）：

- **结构 SQL**（`{prefix}_schema.sql` 或合并文件中的结构段）：在**源库**执行，使其结构向目标库对齐；包含 `CREATE TABLE`、列级 `ALTER`、表/列 **COMMENT**、索引/约束/触发器/序列归属等
- **数据 SQL**（`{prefix}_data.sql` 或合并文件中的数据段）：在**源库**执行，使其数据向目标库对齐；有主键使用 `INSERT`/`UPDATE`/`DELETE`（幂等模式含 `ON CONFLICT`），无主键走 `ctid` + 行 `md5` multiset 对齐
- `summary.txt`：中文汇总（版本号、表结构变化描述、按表的增删改条数及对比模式说明）

## 集成测试（Docker Compose + PostgreSQL 15）

仓库提供 `docker-compose.e2e.yml` 启动**两个** `postgres:15-alpine`（源 `55432`，目标 `55433`），以及 `e2e/sql/` 下的场景脚本，覆盖：

| 场景 | 说明 |
|------|------|
| 列增删改 | 源缺列 `email`，目标有 `NOT NULL DEFAULT` |
| 主键表数据 | `parents`：更新、删除多余行、插入目标新增行 |
| 外键 + CHECK | `children`：按目标状态补齐行与 `CHECK` |
| 索引 | 源缺二级索引，目标有 `CREATE INDEX` |
| 无主键 multiset | `no_pk`：重复行 + 行数对齐（`DELETE`/`INSERT`） |
| 触发器 | 源缺 `BEFORE UPDATE` 触发器 |
| serial / OWNED BY | `serial_t` 多一行 + 序列归属 |
| 仅目标存在的表 | `app.only_source`：`CREATE` + 全量 `INSERT` |

```bash
./scripts/e2e-docker.sh
```

**幂等 SQL 端到端**（对生成物二次执行源库、校验无漂移）：

```bash
./scripts/e2e-docker-idempotent.sh
```

**表名筛选端到端**（`--schema-tables` / `--schema-exclude-tables` / `--data-tables` / `--data-exclude-tables`）：

```bash
./scripts/e2e-table-filters.sh
```

输出目录默认为 `e2e/out-filters`。Rust 包装（默认 `#[ignore]`，需 Docker）：

```bash
cargo test --test e2e_table_filters -- --ignored --nocapture
```

依赖：本机 **Docker**、**psql**、**pg_dump**、已能 `cargo build --release`。脚本会在 `e2e/out` 生成对比结果，对源库执行 DDL/DML 后，用 **排序后的 `INSERT` 语句** 与目标库做 diff 校验。

单元测试：`cargo test`（`tests/emit_tests.rs` 等）。

## 说明与限制

- 数据对比默认覆盖**目标库中全部用户基表**；`--tables` 可限定表集合（`schema.table` 或默认 `public` 下的表名）。
- 无主键表使用物理 `ctid` 定位需删除的多余行；**重复执行同一批 DML 前应确保源表未被 VACUUM FULL 等改写 ctid**，否则需重新生成。
- 跨类型 `ALTER ... TYPE ... USING` 等复杂场景可能需要人工复核。
