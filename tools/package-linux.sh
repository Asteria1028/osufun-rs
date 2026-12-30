#!/usr/bin/env bash
# Native x86-64 builds. No game assemblies or user data go in the payload.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == "Linux x86_64" ]]
cargo build --release --locked
readarray -t meta < <(cargo metadata --locked --no-deps --format-version 1 |
  python3 -c 'import json,sys; d=json.load(sys.stdin); print(d["packages"][0]["version"]); print(d["target_directory"])')
version="${meta[0]}"
out="${meta[1]}/release"
name="osufun-$version-linux-x86_64"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
app="$work/$name"
install -Dm755 "$out/osufun" "$app/usr/bin/osufun"
install -Dm644 tools/linux/osufun.desktop "$app/usr/share/applications/osufun.desktop"
install -Dm644 assets/osufun.png "$app/usr/share/icons/hicolor/256x256/apps/osufun.png"
docs="$app/usr/share/doc/osufun"
install -d "$docs"
install -m644 README.md LICENSE NOTICE.md LICENSE-LUCIDE docs/guide.md "$docs"
python3 tools/linux/notices.py > "$docs/THIRD-PARTY-NOTICES.txt"
ln -s usr/bin/osufun "$app/AppRun"
ln -s usr/share/applications/osufun.desktop "$app/osufun.desktop"
ln -s usr/share/icons/hicolor/256x256/apps/osufun.png "$app/osufun.png"
tar -C "$work" -czf "$out/$name.tar.gz" "$name"

if command -v dpkg-deb >/dev/null && command -v dpkg-shlibdeps >/dev/null; then
    mkdir -p "$work/deb/DEBIAN" "$work/debian"
    cp -a "$app/usr" "$work/deb/"
    # Debian readers expect a copyright file in the package documentation directory.
    cat LICENSE NOTICE.md > "$work/deb/usr/share/doc/osufun/copyright"
    printf 'Source: osufun\n' > "$work/debian/control"
    deps=$(cd "$work" && dpkg-shlibdeps -O -e"$work/deb/usr/bin/osufun")
    cat > "$work/deb/DEBIAN/control" <<EOF
Package: osufun
Version: $version
Architecture: amd64
Section: games
Priority: optional
Maintainer: osu!fun contributors <noreply@users.noreply.github.com>
Depends: ${deps#shlibs:Depends=}, libvulkan1, libwayland-client0
Recommends: fonts-noto-cjk, xdg-desktop-portal, squashfs-tools, libasound2-plugins
Homepage: https://github.com/Asteria1028/osufun-rs
Description: Beatmap browser and companion tools for osu!lazer
EOF
    dpkg-deb --root-owner-group --build "$work/deb" "$out/osufun_${version}_amd64.deb"
    dpkg-deb -x "$out/osufun_${version}_amd64.deb" "$work/check-deb"
    for file in LICENSE NOTICE.md LICENSE-LUCIDE THIRD-PARTY-NOTICES.txt; do
        cmp "$docs/$file" "$work/check-deb/usr/share/doc/osufun/$file"
    done
fi
if command -v appimagetool >/dev/null; then
    options=()
    if [[ -n "${APPIMAGE_RUNTIME_FILE:-}" ]]; then
        options+=(--runtime-file "$APPIMAGE_RUNTIME_FILE")
    fi
    ARCH=x86_64 VERSION="$version" appimagetool "${options[@]}" "$app" "$out/$name.AppImage"
    (
        cd "$work"
        env -u APPIMAGE_EXTRACT_AND_RUN "$out/$name.AppImage" --appimage-extract 'usr/share/doc/osufun/*' >/dev/null
        for file in LICENSE NOTICE.md LICENSE-LUCIDE THIRD-PARTY-NOTICES.txt; do
            cmp "$docs/$file" "squashfs-root/usr/share/doc/osufun/$file"
        done
    )
fi
echo "Packages written to $out"
