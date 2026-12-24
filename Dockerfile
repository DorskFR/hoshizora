FROM node:24-alpine AS viewer
WORKDIR /src/viewer
COPY viewer/package.json viewer/package-lock.json ./
RUN npm ci
COPY viewer/ ./
RUN npm run build

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
ADD --checksum=sha256:6de0005fc0d414551da45d679bca258565d521ff8ee51c9da10ceed6b957a033 https://github.com/rust-secure-code/cargo-auditable/releases/download/v0.7.8/cargo-auditable-x86_64-unknown-linux-musl.tar.xz /tmp/cargo-auditable.tar.xz
RUN tar -xJf /tmp/cargo-auditable.tar.xz -C /usr/local/cargo/bin --strip-components=1 cargo-auditable-x86_64-unknown-linux-musl/cargo-auditable
WORKDIR /src
COPY . .
COPY --from=viewer /src/viewer/dist viewer/dist
RUN cargo auditable build --release -p hoshizora

FROM ghcr.io/dorskfr/base-alpine:3.24@sha256:362703c19ee8e3004e86b0d787dd333e590a4ec8bdf4301b8423a714a56e33a1
USER root
RUN apk add --no-cache git \
    && git config --system --add safe.directory '*' \
    && adduser -D -u 10001 hoshizora \
    && install -d -o hoshizora -g hoshizora /work
COPY --from=build /src/target/release/hoshizora /usr/local/bin/hoshizora
WORKDIR /work
USER 10001:10001
EXPOSE 7317 4318
ENTRYPOINT ["hoshizora"]
CMD ["serve", "--host", "0.0.0.0", "--data-dir", "/work", "--root", "/src", "--reindex"]
