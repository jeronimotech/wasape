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
ENV WASAPE_ADDR=0.0.0.0:8080 \
    WASAPE_DATABASE_URL=sqlite:///data/wasape.db \
    RUST_LOG=info
VOLUME /data
EXPOSE 8080
CMD ["wasape-server"]
