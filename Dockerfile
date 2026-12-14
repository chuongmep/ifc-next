# ifcnext HTTP API + MCP server, self-hosted.
#
# Prebuilt image (linux/amd64, linux/arm64): ghcr.io/chuongmep/ifc-next
#   docker run -d -p 8080:8080 -v /path/to/models:/data -e IFCNEXT_TOKEN="$(openssl rand -hex 32)" ghcr.io/chuongmep/ifc-next
#
# Build it yourself:
#   docker build -t ifcnext .
#
# The container serves the IFC files in /data on port 8080. It refuses to start without a
# token (IFCNEXT_TOKEN, at least 16 characters, not a placeholder) because it listens on all interfaces.

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p ifcnext-cli && strip target/release/ifcnext

FROM debian:bookworm-slim
LABEL org.opencontainers.image.title="ifcnext" \
      org.opencontainers.image.description="IFC (BIM) HTTP API and MCP server" \
      org.opencontainers.image.source="https://github.com/chuongmep/ifc-next" \
      org.opencontainers.image.licenses="LGPL-3.0-or-later"
RUN useradd --system --uid 10001 --home-dir /data --no-create-home ifcnext \
 && mkdir -p /data /cache && chown ifcnext /data /cache
COPY --from=build /src/target/release/ifcnext /usr/local/bin/ifcnext
# the license (LGPL-3.0-or-later with the GPL it builds on) and the licenses of the
# Rust crates compiled into the binary (packaging/third_party.py)
COPY COPYING COPYING.LESSER THIRD-PARTY-LICENSES.txt /usr/share/licenses/ifcnext/
USER ifcnext
WORKDIR /data
VOLUME /data
EXPOSE 8080
# settings as variables, so `docker run -e` and compose can change any of them;
# IFCNEXT_ROOT can be a bucket (s3://, gs://, az://), IFCNEXT_CONFIG an ifcnext.toml
ENV IFCNEXT_ROOT=/data \
    IFCNEXT_BIND=0.0.0.0:8080 \
    IFCNEXT_CACHE_DIR=/cache
# /health needs no token; bash's /dev/tcp avoids adding curl to the image
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8080 && printf 'GET /health HTTP/1.0\\r\\nHost: 127.0.0.1:8080\\r\\n\\r\\n' >&3 && head -n1 <&3 | grep -q ' 200 '"]
ENTRYPOINT ["ifcnext"]
CMD ["serve"]
