FROM node:24-alpine AS viewer
WORKDIR /src/viewer
COPY viewer/package.json viewer/package-lock.json ./
RUN npm ci
COPY viewer/ ./
RUN npm run build

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY . .
COPY --from=viewer /src/viewer/dist viewer/dist
RUN cargo build --release -p hoshizora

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
