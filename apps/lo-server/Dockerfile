# syntax=docker/dockerfile:1
FROM rust:1.89-bookworm AS build
WORKDIR /src
ENV RUSTUP_TOOLCHAIN=1.89.0
COPY . .
RUN cargo build --locked --release -p lo-server

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 --home-dir /var/lib/lo-server lo \
    && mkdir -p /var/lib/lo-server \
    && chown lo:lo /var/lib/lo-server
COPY --from=build /src/target/release/lo-server /usr/local/bin/lo-server
USER lo
VOLUME ["/var/lib/lo-server"]
EXPOSE 8787
ENTRYPOINT ["/usr/local/bin/lo-server"]
CMD ["serve", "--state-dir", "/var/lib/lo-server", "--bind", "0.0.0.0:8787", "--allow-public", "--trusted-proxy", "127.0.0.1/32"]
