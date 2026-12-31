#!/usr/bin/env bash
# Puts Binaryen's `wasm-opt`, which the web page's build uses, on the PATH of the steps that follow
# in a GitHub Actions job. Ubuntu's own package is years older than the Rust toolchain's output, so
# this is a release, checked against the digest GitHub gives for it.
set -euo pipefail

VERSION=version_134.a
SHA256=1d36402f83ccef82f7d53ed5cc4a1f55b73b4e9e141e469397cdcdc33d46f6dd
ARCHIVE="binaryen-${VERSION}-x86_64-linux.tar.gz"

cd "$RUNNER_TEMP"
curl --fail --silent --show-error --location --retry 3 --output "$ARCHIVE" \
    "https://github.com/WebAssembly/binaryen/releases/download/${VERSION}/${ARCHIVE}"
echo "${SHA256}  ${ARCHIVE}" | sha256sum --check
mkdir binaryen
tar --extract --gzip --file "$ARCHIVE" --directory binaryen --strip-components 1
echo "$PWD/binaryen/bin" >> "$GITHUB_PATH"
