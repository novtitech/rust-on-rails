# syntax=docker/dockerfile:1
# Gerado por `rors generate dockerfile` (RoRs 0.4.0). O arquivo é do projeto: edite à vontade.
#
#   docker build -t ecommerce .
#   docker run --rm -e RORS__DATABASE__URL=... ecommerce db migrate   # uma vez por release
#   docker run --rm -p 3000:3000 --read-only -e RORS__DATABASE__URL=... ecommerce
#
# Builds reproduzíveis: versione o Cargo.lock e fixe as imagens pelo digest (`imagem@sha256:…`).

ARG RUST_VERSION=1.94
# As imagens estão fixadas pelo digest (Scorecard Pinned-Dependencies): o digest de `rust` é o
# de 1.94; ao trocar a `RUST_VERSION`, troque também o digest. O Dependabot atualiza os digests.

# Frontend (web/): `npm run build` grava os assets e o manifest em public/build.
FROM node:22-bookworm-slim@sha256:bb1bfa8eeb0ecbb463fc52f1b689d147b73f53cc57ab6cf0d22eb27504e27070 AS web
WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# Dependências numa camada própria (cargo-chef): mudar só o código não recompila as crates.
FROM rust:${RUST_VERSION}-slim-bookworm@sha256:cf9dd0ec73e75f827fe59123fff9dc65af1a1c8363c3c31ee8d7f8ad0b6a5fb2 AS chef
RUN cargo install cargo-chef --locked --version 0.1.78
WORKDIR /app

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --recipe-path recipe.json
COPY . .
RUN cargo build --release --bin ecommerce \
    && mkdir -p /out/data \
    && cp target/release/ecommerce /out/ecommerce

# Imagem final: sem shell nem gerenciador de pacotes, usuário sem privilégios (65532).
FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
WORKDIR /app
COPY --from=builder /out/ecommerce /app/ecommerce
COPY rors.toml /app/rors.toml
COPY config /app/config
COPY --from=web /app/public/build /app/public/build
# Volume para dados locais, como um banco SQLite (RORS__DATABASE__URL=sqlite:///data/app.sqlite3?mode=rwc).
COPY --from=builder --chown=65532:65532 /out/data /data
ENV RORS_ENV=production RORS_ROOT=/app
USER 65532:65532
EXPOSE 3000
# Sem HEALTHCHECK: a imagem não tem curl. Aponte a sonda do orquestrador para GET /ready.
ENTRYPOINT ["/app/ecommerce"]
CMD ["serve"]
