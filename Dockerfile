# 构建阶段：与仓库 Cargo.lock / MSRV 说明一致（Rust 1.83）
FROM rust:1.83-bookworm AS builder

WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --release --locked

# 运行阶段：仅保留二进制与 CA 证书（连接 postgres:// 时解析主机名等）
FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/postgrelcomparer /usr/local/bin/postgrelcomparer

WORKDIR /work
ENTRYPOINT ["/usr/local/bin/postgrelcomparer"]
