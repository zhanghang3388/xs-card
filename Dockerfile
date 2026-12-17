FROM rust:1.88-bookworm AS build
WORKDIR /src
COPY Cargo.lock Cargo.toml ./
COPY src ./src
COPY migrations ./migrations
COPY templates ./templates
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && useradd --system --uid 10001 --create-home xs
WORKDIR /app
COPY --from=build /src/target/release/xs-card /usr/local/bin/xs-card
COPY static ./static
RUN install -d -o xs -g xs -m 700 /app/.local /app/.local/objects
USER xs
EXPOSE 3080
ENTRYPOINT ["xs-card"]
