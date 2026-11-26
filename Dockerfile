# syntax=docker/dockerfile:1
# Build a fully static binary on musl, then ship it in a scratch image
# that runs as a non-root user. ~7 MB total, no shell, no CA bundle
# (reqwest uses rustls with bundled webpki roots).
FROM rust:1.89-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY assets ./assets
COPY testdata ./testdata
RUN cargo build --release --locked

FROM scratch
COPY --from=build /app/target/release/scholarly /scholarly
USER 65534:65534
EXPOSE 8080
ENTRYPOINT ["/scholarly"]
HEALTHCHECK --interval=30s --timeout=5s --retries=3 CMD ["/scholarly", "healthcheck"]
