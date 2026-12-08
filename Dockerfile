# ifcnext HTTP API + MCP server, self-hosted.
#
#   docker build -t ifcnext .
#   docker run -p 8080:8080 -v /path/to/models:/data -e IFCNEXT_TOKEN=change-me ifcnext
#
# The container serves the IFC files in /data. It refuses to start without a
# token (IFCNEXT_TOKEN) because it listens on all interfaces.

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p ifcnext-cli && strip target/release/ifcnext

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 --home-dir /data --no-create-home ifcnext \
 && mkdir -p /data && chown ifcnext /data
COPY --from=build /src/target/release/ifcnext /usr/local/bin/ifcnext
USER ifcnext
WORKDIR /data
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["ifcnext"]
CMD ["serve", "--root", "/data", "--bind", "0.0.0.0:8080"]
