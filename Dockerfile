FROM rust:1.100-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY web ./web
RUN cargo build --release --locked

FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /src/target/release/router-map /router-map
ENTRYPOINT ["/router-map"]
CMD ["--config", "/config/config.toml", "--output", "/out", "--changes-output", "/out"]
