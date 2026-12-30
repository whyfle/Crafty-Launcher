#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION="${VERSION:-$(grep -m1 '^version[[:space:]]*=' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')}"
if [[ -z "${VERSION}" ]]; then
    echo "error: could not read the version from Cargo.toml" >&2
    exit 1
fi

ARCH="${ARCH:-$(uname -m)}"
case "$ARCH" in
    x86_64 | amd64)
        DEB_ARCH="amd64"
        RPM_ARCH="x86_64"
        APPIMAGE_ARCH="x86_64"
        ;;
    aarch64 | arm64)
        DEB_ARCH="arm64"
        RPM_ARCH="aarch64"
        APPIMAGE_ARCH="aarch64"
        ;;
    *)
        echo "error: unsupported architecture: $ARCH" >&2
        exit 1
        ;;
esac

APP="crafty-launcher"
DIST="$ROOT/dist"
OUT="$DIST/linux"
STAGE="$DIST/linux-stage"

echo "==> Building Crafty Launcher $VERSION for Linux ($ARCH)"
# Refresh the lockfile dependency graph after manifest feature changes.
# Existing locked package versions are retained; only no-longer-needed optional
# dependencies (such as the host-linked XZ backend) are pruned.
cargo metadata --format-version 1 >/dev/null
if [[ "${USE_ZIGBUILD:-0}" == "1" ]]; then
    case "$ARCH" in
        x86_64 | amd64) RUST_TRIPLE="x86_64-unknown-linux-gnu" ;;
        aarch64 | arm64) RUST_TRIPLE="aarch64-unknown-linux-gnu" ;;
    esac
    # zig appends the glibc version to the target, but cargo's output folder
    # only uses the plain triple.
    cargo zigbuild --release --locked --target "$RUST_TRIPLE.${GLIBC_VERSION:-2.17}"
    BIN="target/$RUST_TRIPLE/release/crafty"
else
    cargo build --release --locked
    BIN="target/release/crafty"
fi

rm -rf "$OUT" "$STAGE"
mkdir -p "$OUT" \
    "$STAGE/usr/bin" \
    "$STAGE/usr/share/applications" \
    "$STAGE/usr/share/icons" \
    "$STAGE/usr/share/pixmaps" \
    "$STAGE/usr/share/doc/$APP"

install -Dm755 "$BIN" "$STAGE/usr/bin/$APP"
install -Dm644 "packaging/crafty-launcher.desktop" "$STAGE/usr/share/applications/$APP.desktop"
install -Dm644 "assets/icons/256x256/$APP.png" "$STAGE/usr/share/pixmaps/$APP.png"
install -Dm644 "LICENSE" "$STAGE/usr/share/doc/$APP/copyright"
for icon in assets/icons/*x*/"$APP.png"; do
    size="$(basename "$(dirname "$icon")")"
    install -Dm644 "$icon" "$STAGE/usr/share/icons/hicolor/$size/apps/$APP.png"
done

# ---------------------------------------------------------------- Debian (.deb)
if [[ "${SKIP_DEB:-0}" == "1" ]]; then
    echo "==> Skipping .deb (SKIP_DEB=1)"
elif command -v dpkg-deb >/dev/null 2>&1; then
    echo "==> Building .deb"
    DEB_ROOT="$DIST/deb-root"
    rm -rf "$DEB_ROOT"
    mkdir -p "$DEB_ROOT/DEBIAN"
    cp -a "$STAGE/." "$DEB_ROOT/"

    INSTALLED_KB="$(du -sk "$DEB_ROOT/usr" | cut -f1)"
    cat >"$DEB_ROOT/DEBIAN/control" <<EOF
Package: $APP
Version: $VERSION
Section: games
Priority: optional
Architecture: $DEB_ARCH
Maintainer: whyfle <whyfle@users.noreply.github.com>
Installed-Size: $INSTALLED_KB
Depends: libc6 (>= 2.17), libgcc-s1, libx11-6, libxrandr2, libxi6, libxcursor1, libxinerama1, libxkbcommon0, libgl1, libegl1, libwayland-client0
Recommends: libasound2, libfreetype6, libfontconfig1, libopenal1, xdg-utils
Description: Fast, self-contained Minecraft launcher
 Crafty Launcher is a lightweight Minecraft launcher written in Rust with
 Modrinth integration, multi-instance support, Microsoft and offline accounts,
 automatic Java installation, and CSS theming.
Homepage: https://github.com/whyfle/Crafty-Launcher
EOF

    dpkg-deb --build --root-owner-group "$DEB_ROOT" \
        "$OUT/${APP}_${VERSION}_${DEB_ARCH}.deb" >/dev/null
else
    echo "warning: dpkg-deb not found, skipping .deb" >&2
fi

# ------------------------------------------------------------------- RPM (.rpm)
if [[ "${SKIP_RPM:-0}" != "1" ]]; then
    command -v rpmbuild >/dev/null 2>&1 || { echo "error: rpmbuild is required (Fedora: sudo dnf install rpm-build)" >&2; exit 1; }
    echo "==> Building .rpm"
    RPMBUILD="$DIST/rpmbuild"
    rm -rf "$RPMBUILD"
    mkdir -p "$RPMBUILD/SPECS" "$RPMBUILD/SOURCES"
    cp -a "$STAGE" "$RPMBUILD/SOURCES/stage"

    sed -e "s|@VERSION@|$VERSION|g" -e "s|@ARCH@|$RPM_ARCH|g" \
        "packaging/rpm/crafty-launcher.spec" >"$RPMBUILD/SPECS/crafty-launcher.spec"

    rpmbuild -bb --quiet \
        --define "_topdir $RPMBUILD" \
        "$RPMBUILD/SPECS/crafty-launcher.spec"
    find "$RPMBUILD/RPMS" -name '*.rpm' -exec cp -f {} "$OUT/" \;
fi

# -------------------------------------------------------------- AppImage (.AppImage)
if [[ "${SKIP_APPIMAGE:-0}" != "1" ]]; then
    echo "==> Building AppImage"
    APPDIR="$DIST/CraftyLauncher.AppDir"
    rm -rf "$APPDIR"
    mkdir -p "$APPDIR"
    cp -a "$STAGE/." "$APPDIR/"

    ln -sf "usr/bin/$APP" "$APPDIR/AppRun"
    cp "packaging/crafty-launcher.desktop" "$APPDIR/$APP.desktop"
    cp "assets/icons/256x256/$APP.png" "$APPDIR/$APP.png"
    ln -sf "$APP.png" "$APPDIR/.DirIcon"

    TOOL="${APPIMAGETOOL:-$DIST/tools/appimagetool-$APPIMAGE_ARCH.AppImage}"
    if [[ ! -x "$TOOL" ]]; then
        mkdir -p "$(dirname "$TOOL")"
        URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$APPIMAGE_ARCH.AppImage"
        echo "    downloading $URL"
        curl -fsSL --retry 3 -o "$TOOL" "$URL"
        chmod +x "$TOOL"
    fi

    APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$APPIMAGE_ARCH" "$TOOL" --no-appstream \
        "$APPDIR" "$OUT/Crafty-Launcher-$VERSION-$APPIMAGE_ARCH.AppImage"
    [[ -s "$OUT/Crafty-Launcher-$VERSION-$APPIMAGE_ARCH.AppImage" ]] || { echo "error: AppImage was not created" >&2; exit 1; }
fi

if [[ "${SKIP_RPM:-0}" != "1" ]] && ! compgen -G "$OUT/*.rpm" >/dev/null; then
    echo "error: RPM package was not created" >&2
    exit 1
fi

echo "==> Checksums"
(
    cd "$OUT"
    rm -f SHA256SUMS-linux.txt
    for f in *; do
        [[ "$f" == "SHA256SUMS-linux.txt" ]] && continue
        sha256sum "$f" >>SHA256SUMS-linux.txt
    done
    cat SHA256SUMS-linux.txt
)

echo "==> Packages written to $OUT"
