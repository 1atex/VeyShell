FROM golang:1.26-alpine AS builder
WORKDIR /src
COPY go.mod *.go ./
RUN CGO_ENABLED=0 go vet ./... && \
    CGO_ENABLED=0 go test ./... && \
    CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /vault . && \
    mkdir -m 0700 /state && mkdir -m 0700 /state/vaults

FROM scratch
COPY --from=builder /vault /vault
COPY --from=builder --chown=65532:65532 /state/ /state/
WORKDIR /state
USER 65532:65532
ENV VAULT_LISTEN=0.0.0.0:18467
ENTRYPOINT ["/vault"]
