# ---- Build stage ----
FROM rust:1-alpine AS builder

RUN apk add --no-cache musl-dev
RUN rustup target add x86_64-unknown-linux-musl

WORKDIR /build

COPY Cargo.toml Cargo.lock* ./

COPY src ./src
RUN cargo build --release --target x86_64-unknown-linux-musl

# ---- Runtime stage ----
FROM alpine:latest

RUN apk add --no-cache ffmpeg python3 yt-dlp


WORKDIR /app

COPY --from=builder /build/target/x86_64-unknown-linux-musl/release/wavelen /app/wavelen
COPY static /app/static

EXPOSE 5000

ENV STATIC_DIR=/app/static
ENV PORT=5000

CMD ["/app/wavelen"]
