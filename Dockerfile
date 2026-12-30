FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY crates ./crates
RUN cargo build --release -p fitness-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/fitness-server /usr/local/bin/fitness-server
ENV FITNESS_PORT=8080 FITNESS_DB=/data/fitness.db
EXPOSE 8080
ENTRYPOINT ["fitness-server"]
