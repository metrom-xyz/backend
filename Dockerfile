FROM rust:latest AS builder

WORKDIR /metrom-backend

COPY Cargo.toml Cargo.toml
COPY src src
COPY abis abis
COPY graphql graphql
COPY build.rs build.rs

RUN cargo fetch
RUN cargo build --release --offline

FROM debian:latest

RUN apt-get update
RUN apt-get install -y libpq5
RUN apt-get install -y ca-certificates
RUN update-ca-certificates

COPY --from=builder /metrom-backend/target/release/metrom-backend /metrom-backend

ARG CONFIG_PATH
ENV CONFIG_PATH=$CONFIG_PATH

ARG LOG_LEVEL
ENV LOG_LEVEL=$LOG_LEVEL

CMD ["/metrom-backend"]
