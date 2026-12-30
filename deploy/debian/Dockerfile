# Build with repository root as context. No owner OAuth files enter the image.
FROM oven/bun:1.3.4 AS web
USER root
RUN apt-get update && apt-get install -y --no-install-recommends nodejs npm python3 ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN bun install --frozen-lockfile --filter @sd/web && cd apps/web && bun run build && cd /src && python3 scripts/fork/web-dependency-notices.py

FROM rust:1.97.1-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends build-essential pkg-config libssl-dev cmake clang libclang-dev python3 nasm libfontconfig1-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
COPY --from=web /src/apps/web/dist ./apps/web/dist
ARG SD_GIT_SHA=unrecorded
ARG CARGO_BUILD_JOBS=4
ENV SD_GIT_SHA=${SD_GIT_SHA}
ENV SD_SKIP_WEB_BUILD=1 CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_OPT_LEVEL=2
RUN cargo build --locked --release -p sd-server && install -Dm755 target/release/sd-server /output/sd-server && cargo metadata --locked --filter-platform "$(rustc -vV | sed -n 's/^host: //p')" --format-version 1 > /tmp/cargo-metadata.json && python3 scripts/fork/dependency-notices.py --metadata /tmp/cargo-metadata.json --out /output/licenses/rust

ARG RUN_TESTS=0
RUN if [ "$RUN_TESTS" = "1" ]; then cargo test --locked --release -p sd-server --bin sd-server cloud:: && cargo test --locked --release -p sd-core --no-default-features --test direct_cloud_browsing_test --test native_wire_test; fi

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 libfontconfig1 curl && rm -rf /var/lib/apt/lists/* && useradd --system --uid 1000 --home-dir /data spacedrive && mkdir -p /data /storage /usr/share/doc/spacedrive-da && chown spacedrive /data
COPY --from=build /output/sd-server /usr/local/bin/sd-server
COPY LICENSE NOTICE /usr/share/doc/spacedrive-da/
COPY --from=build /output/licenses /usr/share/doc/spacedrive-da/dependencies/
COPY --from=web /src/web-dependency-notices /usr/share/doc/spacedrive-da/dependencies/web/
ARG SD_GIT_SHA=unrecorded
LABEL org.opencontainers.image.source="https://github.com/lordforbes/spacedrive" org.opencontainers.image.revision="$SD_GIT_SHA"
USER spacedrive
ENV DATA_DIR=/data SD_HOST=0.0.0.0 PORT=8080 SD_P2P=false SD_INDEX_DEFAULT_SOURCES=false XDG_CACHE_HOME=/data/cache RUST_LOG=info
EXPOSE 8080
VOLUME ["/data"]
ENTRYPOINT ["/usr/local/bin/sd-server"]
