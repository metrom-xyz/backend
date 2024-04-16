FROM rust:slim-bookworm AS base
RUN apt-get -y update
RUN apt-get -y install pkg-config libssl-dev

WORKDIR /metrom-backend
RUN cargo init
COPY Cargo.toml Cargo.toml
RUN cargo fetch
COPY src src
COPY abis abis
COPY migrations migrations
COPY graphql graphql 
COPY build.rs build.rs
RUN cargo build --release --offline

FROM rust:slim-bookworm AS runner
RUN apt-get -y update
RUN apt-get -y install libpq5
COPY --from=base /metrom-backend/target/release/metrom-backend /metrom-backend

ARG CONFIG_PATH
ENV CONFIG_PATH=$CONFIG_PATH

ARG LOG_LEVEL
ENV LOG_LEVEL=$LOG_LEVEL

CMD ["/metrom-backend"]
