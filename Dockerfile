# Multi-stage production Dockerfile for bucketup-backend (Rust + Axum + SQLx)
FROM rust:1.86-slim-bookworm AS builder

WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY db ./db

RUN cargo build --release --bin bucketup-backend --bin migrate --bin seed

FROM debian:bookworm-slim AS runtime
WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 1001 bucketup

COPY --from=builder /app/target/release/bucketup-backend /usr/local/bin/bucketup-backend
COPY --from=builder /app/target/release/migrate /usr/local/bin/migrate
COPY --from=builder /app/target/release/seed /usr/local/bin/seed
COPY --from=builder /app/db /app/db

USER bucketup
EXPOSE 8080

CMD ["bucketup-backend"]
