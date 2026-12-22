# wasape-server image. Build: docker build -t wasape .
# Run:   docker run -p 8080:8080 -v wasape-data:/data -e WASAPE_API_KEY=... wasape
FROM rust:1.94-slim-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p wasape-server --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/wasape-server /usr/local/bin/wasape-server
# Sessions (private keys) and queues live in the database: keep /data on a
# persistent volume, and private.
ENV WASAPE_ADDR=[::]:8080 \
    WASAPE_DATABASE_URL=sqlite:///data/wasape.db \
    RUST_LOG=info
LABEL org.opencontainers.image.source=https://github.com/jeronimotech/wasape \
      org.opencontainers.image.url=https://wasape.com \
      org.opencontainers.image.documentation=https://wasape.com/docs/ \
      org.opencontainers.image.description="Unofficial, open-source WhatsApp API with its own engine in Rust" \
      org.opencontainers.image.licenses=Apache-2.0
EXPOSE 8080
CMD ["wasape-server"]
