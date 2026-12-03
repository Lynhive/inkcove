# syntax=docker/dockerfile:1
FROM golang:1.27.4-alpine3.24 AS build
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download && go mod verify
COPY . .
ARG VERSION=dev
RUN CGO_ENABLED=0 go build -trimpath \
      -ldflags "-s -w -X mochi/sync-server/internal/api.Version=${VERSION}" \
      -o /out/inkcove-sync-server ./cmd/inkcove-sync-server \
 && mkdir -p /out/data

# Static binary on a minimal non-root base: no shell, no package manager.
FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /out/inkcove-sync-server /usr/local/bin/inkcove-sync-server
COPY --from=build --chown=nonroot:nonroot /out/data /data
# Legacy defaults keep existing container overrides working; INKCOVE_SYNC_*
# variables take precedence when supplied by new deployments.
ENV MOCHI_SYNC_DATA=/data \
    MOCHI_SYNC_LISTEN=:8080
VOLUME ["/data"]
EXPOSE 8080
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/inkcove-sync-server"]
CMD ["serve"]
