%global debug_package %{nil}

Name:           crafty-launcher
Version:        @VERSION@
Release:        1
Summary:        Fast, self-contained Minecraft launcher
License:        MIT
URL:            https://github.com/whyfle/Crafty-Launcher
BuildArch:      @ARCH@
Requires:       glibc >= 2.17
Requires:       mesa-libGL
Requires:       mesa-libEGL
Requires:       libX11
Requires:       libXrandr
Requires:       libXi
Requires:       libXcursor
Requires:       libXinerama
Requires:       libxkbcommon
Requires:       wayland-libs-client
Recommends:     alsa-lib
Recommends:     freetype
Recommends:     fontconfig
Recommends:     xdg-utils

%description
Crafty Launcher is a lightweight Minecraft launcher written in Rust with Java Edition instances,
standalone game clients, Modrinth integration, Microsoft and offline accounts,
automatic Java installation, Minecraft news, and customizable themes.

%prep

%build

%install
rm -rf %{buildroot}
mkdir -p %{buildroot}
cp -a %{_sourcedir}/stage/. %{buildroot}/

%files
%{_bindir}/crafty-launcher
%{_datadir}/applications/crafty-launcher.desktop
%{_datadir}/icons/hicolor/*/apps/crafty-launcher.png
%{_datadir}/pixmaps/crafty-launcher.png
%{_datadir}/doc/crafty-launcher/copyright

%changelog
* Fri Dec 11 2026 whyfle <whyfle@users.noreply.github.com> - @VERSION@-1
- Crafty Launcher 3 Linux RPM package.
