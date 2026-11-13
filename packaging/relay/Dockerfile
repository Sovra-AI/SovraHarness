# Sovra's own Iroh relay for phone control. Same iroh-relay version as the desktop and the
# phone apps (root Cargo.toml pins iroh 1.4.1). Plain HTTP on $PORT: Cloud Run terminates
# TLS and carries the WebSocket upgrade. See README.md in this folder.
FROM rust:1.91-slim-bookworm AS build
RUN cargo install iroh-relay --version =1.4.1 --locked --features server

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 relay
COPY --from=build /usr/local/cargo/bin/iroh-relay /usr/local/bin/iroh-relay
COPY relay.toml /etc/iroh-relay.toml
USER relay
EXPOSE 8080
CMD ["iroh-relay", "--config-path", "/etc/iroh-relay.toml"]
