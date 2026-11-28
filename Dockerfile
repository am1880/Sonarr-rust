# syntax=docker/dockerfile:1.7
#
# Sonarr (Rust) container image: a drop-in replacement for the official,
# linuxserver/sonarr and hotio/sonarr images. Same port (8989), same /config
# volume, same PUID / PGID / UMASK / TZ variables.
#
#   docker build -t sonarr .
#   docker buildx build --platform linux/amd64,linux/arm64 -t ghcr.io/am1880/sonarr-rust .
#
# The binary is cross-compiled on the build host (no emulation) to a static
# musl executable with cargo-zigbuild, and the web UI (upstream's v4
# frontend, see frontend/README.md) is built once on the build host too;
# only the small runtime stage runs on the target platform.

ARG RUST_VERSION=1.97
ARG ALPINE_VERSION=3.22
ARG NODE_VERSION=20

# ---------------------------------------------------------------------------
# UI: upstream's webpack production build (platform independent)
# ---------------------------------------------------------------------------
FROM --platform=$BUILDPLATFORM node:${NODE_VERSION}-alpine AS ui

WORKDIR /src/frontend
COPY frontend/package.json frontend/yarn.lock frontend/.yarnrc ./
RUN --mount=type=cache,target=/usr/local/share/.cache/yarn,sharing=locked \
    yarn install --frozen-lockfile --network-timeout 600000
COPY frontend/ ./
# Source maps are left out of the image to keep it small.
RUN yarn build --env production \
 && find _output/UI -name '*.map' -delete \
 && test -f _output/UI/index.html && test -f _output/UI/login.html

# ---------------------------------------------------------------------------
# Build: static musl binary for $TARGETARCH
# ---------------------------------------------------------------------------
FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-slim-trixie AS build

ARG TARGETARCH
# The version reported by /api/v3/system/status and written to package_info:
# VERSION when it is a dotted number (e.g. 4.0.20.15), else
# <workspace version>.<BUILD_NUMBER> (e.g. 4.0.20.0; see crates/sonarr/build.rs).
ARG VERSION=
ARG BUILD_NUMBER=0
ARG ZIG_VERSION=0.15.2
ARG CARGO_ZIGBUILD_VERSION=0.23.4

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates python3 python3-pip \
 && rm -rf /var/lib/apt/lists/* \
 && pip3 install --no-cache-dir --break-system-packages \
      "ziglang==${ZIG_VERSION}" "cargo-zigbuild==${CARGO_ZIGBUILD_VERSION}" \
 && rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl

WORKDIR /src
COPY . .

# sqlx query macros must not need a live database inside the build.
ENV SQLX_OFFLINE=true

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    set -eu; \
    case "${TARGETARCH}" in \
      amd64) triple=x86_64-unknown-linux-musl ;; \
      arm64) triple=aarch64-unknown-linux-musl ;; \
      *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    SONARR_VERSION="${VERSION}" SONARR_BUILD_NUMBER="${BUILD_NUMBER}" \
      cargo zigbuild --release --locked -p sonarr --target "${triple}"; \
    install -D -m 0755 "target/${triple}/release/sonarr" /out/sonarr; \
    version="${VERSION}"; \
    case "${version}" in \
      [0-9]*.[0-9]*) ;; \
      *) version="$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml | head -n 1).${BUILD_NUMBER}" ;; \
    esac; \
    printf 'PackageVersion=%s\nPackageAuthor=[am1880](https://github.com/am1880/Sonarr-rust)\nUpdateMethod=Docker\nBranch=main\n' "${version}" \
      > /out/package_info

# ---------------------------------------------------------------------------
# Runtime
# ---------------------------------------------------------------------------
FROM alpine:${ALPINE_VERSION}

ARG VERSION=
ARG REVISION=unknown
ARG BUILD_DATE

LABEL org.opencontainers.image.title="Sonarr" \
      org.opencontainers.image.description="Sonarr, the TV series PVR, rewritten in Rust. Drop-in replacement for the Sonarr container images." \
      org.opencontainers.image.source="https://github.com/am1880/Sonarr-rust" \
      org.opencontainers.image.url="https://github.com/am1880/Sonarr-rust" \
      org.opencontainers.image.licenses="GPL-3.0-only" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}" \
      org.opencontainers.image.created="${BUILD_DATE}"

# tzdata: TZ; su-exec + shadow: PUID/PGID; tini: signal forwarding and zombie
# reaping (Sonarr runs custom scripts); busybox wget serves the healthcheck.
# ffmpeg: ffprobe, which reads media info (resolution, codecs, languages,
# run time) from video files; upstream bundles its own ffprobe build.
RUN apk add --no-cache ca-certificates tzdata su-exec shadow tini ffmpeg \
 && ffprobe -version >/dev/null \
 && addgroup -g 1000 abc \
 && adduser -D -H -u 1000 -G abc -h /config -s /sbin/nologin abc \
 && mkdir -p /config /app/sonarr/bin \
 && chown abc:abc /config

COPY --from=build /out/sonarr /app/sonarr/bin/sonarr
# Upstream's layout: the UI folder next to the binary (<startup folder>/UI).
COPY --from=ui /src/frontend/_output/UI /app/sonarr/bin/UI
COPY --chmod=0755 docker/entrypoint.sh /usr/local/bin/docker-entrypoint.sh
COPY --chmod=0755 docker/healthcheck.sh /usr/local/bin/docker-healthcheck

# package_info tells Sonarr it is managed by Docker, so built-in updates stay off
# (upstream's DeploymentInfoProvider reads this file next to the bin folder).
COPY --from=build /out/package_info /app/sonarr/package_info
RUN ln -s /app/sonarr/bin/sonarr /usr/local/bin/sonarr

ENV TZ=Etc/UTC

# 8989: HTTP; 9898: HTTPS (default SslPort, only with EnableSsl and a
# certificate under /config, e.g. SslCertPath=/config/sonarr.pfx).
EXPOSE 8989 9898
VOLUME /config
WORKDIR /config

HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --retries=3 \
  CMD ["/usr/local/bin/docker-healthcheck"]

ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/docker-entrypoint.sh"]
CMD ["/app/sonarr/bin/sonarr", "-nobrowser", "-data=/config"]
