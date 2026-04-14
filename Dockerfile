# 构建阶段：与仓库 Cargo.lock / MSRV 说明一致（Rust 1.83）
FROM rust:1.83-bookworm AS builder

# 使用 sparse 协议加速 crates.io 访问
ENV CARGO_REGISTRIES_CRATES_IO_PROTOCOL=sparse

WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --release --locked

# 运行阶段：distroless（更小体积，保留 glibc 运行时）
FROM gcr.io/distroless/cc-debian12

COPY --from=builder /app/target/release/postgrelcomparer /usr/local/bin/postgrelcomparer

WORKDIR /work
ENTRYPOINT ["/usr/local/bin/postgrelcomparer"]
