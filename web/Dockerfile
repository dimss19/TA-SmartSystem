FROM rust:1.99.0-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY public ./public
COPY migrations ./migrations
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN useradd -m app && mkdir -p /data/ota && chown app /data/ota
WORKDIR /app
COPY --from=build /src/target/release/smart-home-backend ./web
COPY resources ./resources
USER app
EXPOSE 8080
ENTRYPOINT ["./web"]
