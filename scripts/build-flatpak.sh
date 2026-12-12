#!/usr/bin/env bash
# Builds a single-file .flatpak bundle into dist/linux/.
# Needs: flatpak, flatpak-builder, and the Flathub remote (added automatically).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION="${VERSION:-$(grep -m1 '^version[[:space:]]*=' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')}"
if [[ -z "${VERSION}" ]]; then
    echo "error: could not read the version from Cargo.toml" >&2
    exit 1
fi

APP_ID="io.github.whyfle.Crafty"
MANIFEST="packaging/flatpak/$APP_ID.yml"
case "${ARCH:-$(uname -m)}" in
    x86_64 | amd64) FP_ARCH="x86_64" ;;
    aarch64 | arm64) FP_ARCH="aarch64" ;;
    *) echo "error: unsupported architecture: ${ARCH:-$(uname -m)}" >&2; exit 1 ;;
esac

DIST="$ROOT/dist"
OUT="$DIST/linux"
BUILD="$DIST/flatpak-build"
REPO="$DIST/flatpak-repo"
BUNDLE="$OUT/Crafty-Launcher-$VERSION-$FP_ARCH.flatpak"

for tool in flatpak flatpak-builder; do
    command -v "$tool" >/dev/null 2>&1 || { echo "error: $tool is not installed" >&2; exit 1; }
done

echo "==> Building Flatpak $VERSION ($FP_ARCH)"
flatpak remote-add --user --if-not-exists flathub https://flathub.org/repo/flathub.flatpakrepo

mkdir -p "$OUT"
flatpak-builder --user --force-clean --arch="$FP_ARCH" \
    --install-deps-from=flathub \
    --repo="$REPO" --state-dir="$DIST/.flatpak-builder" \
    "$BUILD" "$MANIFEST"

# --runtime-repo lets `flatpak install ./file.flatpak` fetch the runtime from Flathub.
flatpak build-bundle --arch="$FP_ARCH" \
    --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo \
    "$REPO" "$BUNDLE" "$APP_ID"

echo "==> Checksums"
(
    cd "$OUT"
    touch SHA256SUMS-linux.txt
    grep -v "$(basename "$BUNDLE")" SHA256SUMS-linux.txt > SHA256SUMS-linux.tmp || true
    sha256sum "$(basename "$BUNDLE")" >> SHA256SUMS-linux.tmp
    mv SHA256SUMS-linux.tmp SHA256SUMS-linux.txt
    cat SHA256SUMS-linux.txt
)
echo "==> Flatpak written to $BUNDLE"
