# datapuzz for pipelines: the program, git and a shell. It needs no root, and runs under any user, as OpenShift wants.
# The image for agents is another one, in container/.
ARG BASE=alpine:3
FROM --platform=$BUILDPLATFORM rust:1 AS build
ARG TARGETARCH
WORKDIR /src
COPY Cargo.toml Cargo.lock GUIDE.md ./
COPY src src
# A static program, so that other images can copy it. rust-lld also links for the other processor.
RUN set -eu; \
    case "$TARGETARCH" in amd64) cpu=x86_64 ;; arm64) cpu=aarch64 ;; *) echo "no build for $TARGETARCH"; exit 1 ;; esac; \
    target=$cpu-unknown-linux-musl; rustup target add "$target"; \
    RUSTFLAGS="-C linker=rust-lld" cargo build --locked --release --target "$target"; \
    cp "target/$target/release/datapuzz" /datapuzz

FROM $BASE
# The project belongs to the user of the pipeline, and git would refuse to read it.
RUN apk upgrade --no-cache && apk add --no-cache git && git config --system --add safe.directory '*'
COPY --from=build /datapuzz /usr/local/bin/datapuzz
COPY --chmod=755 examples/ci/datapuzz-ci.sh /usr/local/bin/datapuzz-ci
ENV HOME=/tmp GIT_OPTIONAL_LOCKS=0
WORKDIR /work
USER 65532:0
CMD ["datapuzz", "--help"]
