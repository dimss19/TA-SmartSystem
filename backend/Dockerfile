FROM rust:1-alpine AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
COPY migrations ./migrations
RUN apk add --no-cache musl-dev perl && cargo build --release --locked 2>/dev/null || cargo build --release

FROM alpine:3.20
RUN adduser -D app
WORKDIR /app
COPY --from=build /src/target/release/smart-home-backend ./backend
USER app
EXPOSE 8080
ENTRYPOINT ["./backend"]
