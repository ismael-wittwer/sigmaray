# syntax=docker/dockerfile:1.7
#
# Headless Sigmaray for agents and pipelines: the CLI, the MCP server (stdio) and the HTTP API.
#
#   docker build -t sigmaray .                                   # CPU
#   docker build -t sigmaray:cuda --build-arg VARIANT=cuda .      # NVIDIA, ONNX Runtime CUDA provider
#
#   docker run --rm -v "$PWD:/work" sigmaray pbr rock.png -o maps --json
#   docker run --rm -p 7878:7878 -e SIGMARAY_TOKEN=secret sigmaray serve --addr 0.0.0.0:7878 --allow-remote
#   docker run --rm -i -v "$PWD:/work" sigmaray mcp
#   docker run --rm --gpus all -v "$PWD:/work" sigmaray:cuda height rock.png --ai-model depth-anything-v2-small --json

ARG VARIANT=cpu

FROM rust:1-bookworm AS build
ARG VARIANT
RUN apt-get update \
 && apt-get install -y --no-install-recommends pkg-config libssl-dev libdbus-1-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    features=""; [ "$VARIANT" = "cuda" ] && features="--features cuda"; \
    cargo build --release --locked -p sigmaray-cli $features \
 && mkdir -p /out \
 && cp target/release/sigmaray /out/ \
 && find target/release -maxdepth 1 -name 'lib*.so*' -exec cp {} /out/ \;

FROM debian:bookworm-slim AS runtime-cpu
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates libssl3 libdbus-1-3 \
 && rm -rf /var/lib/apt/lists/*
ENV SIGMARAY_DEVICE=cpu

FROM nvidia/cuda:12.8.1-cudnn-runtime-ubuntu24.04 AS runtime-cuda
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates libssl3 libdbus-1-3 libvulkan1 \
 && rm -rf /var/lib/apt/lists/*
ENV NVIDIA_DRIVER_CAPABILITIES=compute,utility,graphics \
    SIGMARAY_EP=cuda

FROM runtime-${VARIANT}
COPY --from=build /out/ /opt/sigmaray/
RUN ln -s /opt/sigmaray/sigmaray /usr/local/bin/sigmaray \
 && useradd --create-home --uid 1000 sigmaray \
 && mkdir -p /work /models && chown sigmaray /work /models
USER sigmaray
ENV LD_LIBRARY_PATH=/opt/sigmaray \
    SIGMARAY_CONFIG_DIR=/home/sigmaray/.config/sigmaray \
    SIGMARAY_MODEL_DIR=/models \
    SIGMARAY_AUTO_DOWNLOAD=1
WORKDIR /work
# Mount a volume here to keep downloaded models between runs: -v sigmaray-models:/models
VOLUME ["/models"]
EXPOSE 7878
ENTRYPOINT ["sigmaray"]
CMD ["--help"]
