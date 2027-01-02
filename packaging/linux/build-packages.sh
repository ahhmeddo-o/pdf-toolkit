#!/usr/bin/env bash
set -euo pipefail

VERSION="${VERSION:-1.0.0}"
APP_BIN="${APP_BIN:-target/release/pdf-toolkit}"
PDFIUM_SO="${PDFIUM_SO:-resources/pdfium-linux-x64/libpdfium.so}"
APPIMAGETOOL="${APPIMAGETOOL:-appimagetool-x86_64.AppImage}"
DIST="${DIST:-dist}"
PKG_BASE="PDF-Toolkit-${VERSION}-linux-x64"

for required in "$APP_BIN" "$PDFIUM_SO" "$APPIMAGETOOL" \
    packaging/linux/pdf-toolkit packaging/linux/pdf-toolkit.desktop \
    packaging/README-linux.txt LICENSE THIRD_PARTY_LICENSES \
    icons/32x32.png icons/128x128.png icons/128x128@2x.png icons/icon.png; do
    if [[ ! -e "$required" ]]; then
        echo "missing required input: $required" >&2
        exit 1
    fi
done

mkdir -p "$DIST"

stage_root() {
    local root="$1"
    install -Dm0755 "$APP_BIN" "$root/usr/lib/pdf-toolkit/pdf-toolkit"
    install -Dm0644 "$PDFIUM_SO" "$root/usr/lib/pdf-toolkit/pdfium/libpdfium.so"
    install -Dm0755 packaging/linux/pdf-toolkit "$root/usr/bin/pdf-toolkit"
    install -Dm0644 packaging/linux/pdf-toolkit.desktop \
        "$root/usr/share/applications/pdf-toolkit.desktop"
    install -Dm0644 icons/32x32.png \
        "$root/usr/share/icons/hicolor/32x32/apps/pdf-toolkit.png"
    install -Dm0644 icons/128x128.png \
        "$root/usr/share/icons/hicolor/128x128/apps/pdf-toolkit.png"
    install -Dm0644 icons/128x128@2x.png \
        "$root/usr/share/icons/hicolor/256x256/apps/pdf-toolkit.png"
    install -Dm0644 icons/icon.png \
        "$root/usr/share/icons/hicolor/512x512/apps/pdf-toolkit.png"
    install -Dm0644 packaging/README-linux.txt \
        "$root/usr/share/doc/pdf-toolkit/README.txt"
    install -Dm0644 LICENSE "$root/usr/share/doc/pdf-toolkit/LICENSE"
    install -Dm0644 THIRD_PARTY_LICENSES \
        "$root/usr/share/doc/pdf-toolkit/THIRD_PARTY_LICENSES.txt"
}

# Portable tarball (kept alongside the installers).
tar_stage="$DIST/.tar-stage/$PKG_BASE"
rm -rf "$DIST/.tar-stage"
mkdir -p "$tar_stage/pdfium"
install -m0755 "$APP_BIN" "$tar_stage/pdf-toolkit"
install -m0644 "$PDFIUM_SO" "$tar_stage/pdfium/libpdfium.so"
install -m0644 packaging/README-linux.txt "$tar_stage/README.txt"
install -m0644 LICENSE "$tar_stage/LICENSE"
install -m0644 THIRD_PARTY_LICENSES "$tar_stage/THIRD_PARTY_LICENSES.txt"
tar -C "$DIST/.tar-stage" -czf "$DIST/$PKG_BASE.tar.gz" "$PKG_BASE"
rm -rf "$DIST/.tar-stage"

# Debian package.
deb_root="$DIST/.deb-root"
rm -rf "$deb_root"
stage_root "$deb_root"
installed_size="$(du -sk "$deb_root/usr" | awk '{print $1}')"
mkdir -p "$deb_root/DEBIAN"
cat > "$deb_root/DEBIAN/control" <<EOF
Package: pdf-toolkit
Version: $VERSION
Section: office
Priority: optional
Architecture: amd64
Maintainer: Ahmed Dourari <ahhmeddo-o@users.noreply.github.com>
Installed-Size: $installed_size
Depends: libc6 (>= 2.35), libgcc-s1, libstdc++6, libegl1, libgl1, libfontconfig1, libfreetype6, libdbus-1-3, libwayland-client0, libwayland-cursor0, libwayland-egl1, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxrandr2, libxi6, libxcb1, libxcb-render0, libxcb-shape0, libxcb-xfixes0
Recommends: xdg-desktop-portal, zenity
Description: Offline PDF toolkit with Arabic RTL interface
 PDF Toolkit is a native desktop application for merging, splitting,
 compressing, converting, and enhancing PDF files entirely offline.
 It includes an Arabic RTL interface with English one click away,
 PDFium page previews, and image-to-PDF and LaTeX-to-PDF tools.
EOF
chmod 0644 "$deb_root/DEBIAN/control"
dpkg-deb --build --root-owner-group "$deb_root" "$DIST/$PKG_BASE.deb"
rm -rf "$deb_root"

# RPM package. Dependency names follow RPM's soname provides so the package
# works on Fedora, RHEL-compatible, and openSUSE desktops.
rpm_top="$(pwd)/$DIST/.rpmbuild"
rm -rf "$rpm_top"
mkdir -p "$rpm_top/BUILD" "$rpm_top/RPMS" "$rpm_top/SOURCES" \
    "$rpm_top/SPECS" "$rpm_top/SRPMS"
rpm_root="$rpm_top/SOURCES/root"
stage_root "$rpm_root"
cat > "$rpm_top/SPECS/pdf-toolkit.spec" <<EOF
Name: pdf-toolkit
Version: $VERSION
Release: 1
Summary: Offline PDF toolkit with Arabic RTL interface
License: MIT
ExclusiveArch: x86_64
AutoReqProv: no
Requires: glibc >= 2.35
Requires: libgcc
Requires: libstdc++
Requires: libEGL.so.1()(64bit)
Requires: libGL.so.1()(64bit)
Requires: libfontconfig.so.1()(64bit)
Requires: libfreetype.so.6()(64bit)
Requires: libdbus-1.so.3()(64bit)
Requires: libwayland-client.so.0()(64bit)
Requires: libwayland-cursor.so.0()(64bit)
Requires: libwayland-egl.so.1()(64bit)
Requires: libxkbcommon.so.0()(64bit)
Requires: libxkbcommon-x11.so.0()(64bit)
Requires: libX11.so.6()(64bit)
Requires: libX11-xcb.so.1()(64bit)
Requires: libXcursor.so.1()(64bit)
Requires: libXrandr.so.2()(64bit)
Requires: libXi.so.6()(64bit)
Requires: libxcb.so.1()(64bit)
Requires: libxcb-render.so.0()(64bit)
Requires: libxcb-shape.so.0()(64bit)
Requires: libxcb-xfixes.so.0()(64bit)
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
%description
PDF Toolkit is a native desktop application for merging, splitting,
compressing, converting, and enhancing PDF files entirely offline.
It includes an Arabic RTL interface with English one click away,
PDFium page previews, and image-to-PDF and LaTeX-to-PDF tools.
%install
mkdir -p %{buildroot}
cp -a %{_sourcedir}/root/. %{buildroot}/
%files
%defattr(-,root,root,-)
%dir /usr/lib/pdf-toolkit
%dir /usr/lib/pdf-toolkit/pdfium
/usr/bin/pdf-toolkit
/usr/lib/pdf-toolkit/pdf-toolkit
/usr/lib/pdf-toolkit/pdfium/libpdfium.so
/usr/share/applications/pdf-toolkit.desktop
/usr/share/icons/hicolor/32x32/apps/pdf-toolkit.png
/usr/share/icons/hicolor/128x128/apps/pdf-toolkit.png
/usr/share/icons/hicolor/256x256/apps/pdf-toolkit.png
/usr/share/icons/hicolor/512x512/apps/pdf-toolkit.png
/usr/share/doc/pdf-toolkit/README.txt
/usr/share/doc/pdf-toolkit/LICENSE
/usr/share/doc/pdf-toolkit/THIRD_PARTY_LICENSES.txt
EOF
rpmbuild --define "_topdir $rpm_top" --target x86_64 \
    -bb "$rpm_top/SPECS/pdf-toolkit.spec"
cp "$rpm_top/RPMS/x86_64/pdf-toolkit-$VERSION-1.x86_64.rpm" \
    "$DIST/$PKG_BASE.rpm"
rm -rf "$rpm_top"

# AppImage. Run through an extracted appimagetool when given an AppImage so
# FUSE is not needed on build machines.
appdir="$(pwd)/$DIST/.PDF-Toolkit.AppDir"
rm -rf "$appdir"
stage_root "$appdir"
install -Dm0644 packaging/linux/pdf-toolkit.desktop "$appdir/pdf-toolkit.desktop"
install -Dm0644 icons/icon.png "$appdir/pdf-toolkit.png"
cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/lib/pdf-toolkit/pdf-toolkit" "$@"
EOF
chmod 0755 "$appdir/AppRun"

appimage_out="$(pwd)/$DIST/$PKG_BASE.AppImage"
if [[ "$APPIMAGETOOL" == *.AppImage ]]; then
    chmod +x "$APPIMAGETOOL"
    appimagetool_abs="$(realpath "$APPIMAGETOOL")"
    tool_tmp="$(mktemp -d)"
    trap 'rm -rf "$tool_tmp"' EXIT
    (cd "$tool_tmp" && "$appimagetool_abs" --appimage-extract > /dev/null)
    ARCH=x86_64 "$tool_tmp/squashfs-root/AppRun" --no-appstream \
        "$appdir" "$appimage_out"
else
    ARCH=x86_64 "$APPIMAGETOOL" --no-appstream "$appdir" "$appimage_out"
fi
rm -rf "$appdir"

for package in "$DIST/$PKG_BASE.tar.gz" "$DIST/$PKG_BASE.deb" \
    "$DIST/$PKG_BASE.rpm" "$DIST/$PKG_BASE.AppImage"; do
    if [[ ! -s "$package" ]]; then
        echo "package was not created: $package" >&2
        exit 1
    fi
done

(
    cd "$DIST"
    for name in "$PKG_BASE.tar.gz" "$PKG_BASE.deb" "$PKG_BASE.rpm" \
        "$PKG_BASE.AppImage"; do
        sha256sum "$name" | tee "$name.sha256"
    done
)
ls -lh "$DIST/$PKG_BASE.tar.gz" "$DIST/$PKG_BASE.deb" \
    "$DIST/$PKG_BASE.rpm" "$DIST/$PKG_BASE.AppImage"
