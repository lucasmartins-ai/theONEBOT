#!/usr/bin/env bash
# Builds theONEBOT for one target and packages it into apps/desktop/dist/:
#   macOS   theONEBOT-<ver>-macos-<apple-silicon|intel>.dmg   (ad-hoc signed, not notarized)
#   Windows theONEBOT-<ver>-windows-x64-setup.exe             (per-user installer, needs NSIS)
#           theONEBOT-<ver>-windows-x64-portable.zip
#   Linux   theonebot_<ver>_<amd64|arm64>.deb                 (Debian, Ubuntu; needs dpkg-dev)
#           theONEBOT-<ver>-linux-<arch>.tar.gz               (any distro, user install)
#
# Usage: package.sh [target-triple]       default: host triple
# Env:   SKIP_UI=1   reuse dashboard/dist instead of rebuilding it
#        CARGO_TARGET_DIR is honoured for both builds.
# Builds and packages only; it never uploads or publishes anything.
set -euo pipefail

desktop="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
root="$(cd "$desktop/../.." && pwd)"
triple="${1:-$(rustc --print host-tuple)}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$desktop/Cargo.toml" | head -1)"
arch="${triple%%-*}"
dist="$desktop/dist"
ext=""
[[ "$triple" == *windows* ]] && ext=".exe"

if [[ "${SKIP_UI:-0}" != "1" ]]; then
  bun install --cwd "$root/dashboard" --frozen-lockfile
  bun run --cwd "$root/dashboard" build
fi

# Keep the builder's home and checkout paths out of the shipped binaries.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~ --remap-path-prefix=$root=."

# Release only: rust-embed bakes dashboard/dist into release builds; a debug
# daemon would read it from this checkout at run time.
cargo build --release --locked -p nexus-daemon --target "$triple" \
  --manifest-path "$root/Cargo.toml"
cargo build --release --locked --target "$triple" \
  --manifest-path "$desktop/Cargo.toml"

daemon_bin="${CARGO_TARGET_DIR:-$root/target}/$triple/release/nexus-daemon$ext"
shell_bin="${CARGO_TARGET_DIR:-$desktop/target}/$triple/release/theonebot$ext"
rm -rf "$dist"
mkdir -p "$dist"

python="$(command -v python3 || command -v python)"
[[ -d "$root/dashboard/node_modules" ]] || bun install --cwd "$root/dashboard" --frozen-lockfile
"$python" "$desktop/scripts/third_party_licenses.py" "$dist/THIRD-PARTY-LICENSES.txt" "$triple"
notices=("$root/LICENSE" "$root/NOTICE" "$dist/THIRD-PARTY-LICENSES.txt")

case "$triple" in
  *apple-darwin)
    label="apple-silicon"
    [[ "$arch" == x86_64 ]] && label="intel"
    app="$dist/theONEBOT.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    cp "$shell_bin" "$daemon_bin" "$app/Contents/MacOS/"
    cp "$desktop/icons/icon.icns" "$app/Contents/Resources/AppIcon.icns"
    cp "${notices[@]}" "$app/Contents/Resources/"
    sed "s/@VERSION@/$version/g" "$desktop/macos/Info.plist" > "$app/Contents/Info.plist"
    plutil -lint "$app/Contents/Info.plist" >/dev/null
    # Ad-hoc signature: required on Apple silicon, not a Developer ID.
    codesign --force --sign - "$app/Contents/MacOS/nexus-daemon"
    codesign --force --sign - "$app"
    stage="$(mktemp -d)"
    cp -R "$app" "$stage/"
    ln -s /Applications "$stage/Applications"
    hdiutil create -quiet -volname theONEBOT -srcfolder "$stage" -ov -format UDZO \
      "$dist/theONEBOT-$version-macos-$label.dmg"
    rm -rf "$stage"
    ;;
  *linux*)
    name="theONEBOT-$version-linux-$arch"
    mkdir -p "$dist/$name"
    cp "$shell_bin" "$daemon_bin" "$desktop/linux/theonebot.desktop" "$desktop/linux/install.sh" \
      "${notices[@]}" "$dist/$name/"
    cp "$desktop/icons/icon.png" "$dist/$name/theonebot.png"
    tar -C "$dist" -czf "$dist/$name.tar.gz" "$name"

    debarch="$(dpkg --print-architecture)"
    stage="$(mktemp -d)"
    pkg="$stage/pkg"
    lib="$pkg/usr/lib/theonebot"
    share="$pkg/usr/share"
    mkdir -p "$pkg/usr/bin" "$pkg/DEBIAN" "$stage/debian" "$share/applications"
    install -Dm755 "$shell_bin" "$lib/theonebot"
    install -Dm755 "$daemon_bin" "$lib/nexus-daemon"
    ln -s ../lib/theonebot/theonebot "$pkg/usr/bin/theonebot"
    install -Dm644 "$desktop/icons/icon.png" "$share/icons/hicolor/256x256/apps/theonebot.png"
    install -Dm644 "$root/LICENSE" "$share/doc/theonebot/copyright"
    install -m644 "$root/NOTICE" "$dist/THIRD-PARTY-LICENSES.txt" "$share/doc/theonebot/"
    sed "s|@BINDIR@|/usr/lib/theonebot|" "$desktop/linux/theonebot.desktop" \
      > "$share/applications/theonebot.desktop"
    chmod 644 "$share/applications/theonebot.desktop"
    # dpkg-shlibdeps reads the libraries both programs link to and names their packages.
    printf 'Source: theonebot\n\nPackage: theonebot\nArchitecture: any\n' > "$stage/debian/control"
    depends="$(cd "$stage" && dpkg-shlibdeps -O "-e$lib/theonebot" "-e$lib/nexus-daemon" | sed -n 's/^shlibs:Depends=//p')"
    [[ -n "$depends" ]] || { echo "package.sh: no dependencies found for the .deb" >&2; exit 1; }
    cat > "$pkg/DEBIAN/control" <<CONTROL
Package: theonebot
Version: $version
Architecture: $debarch
Maintainer: The theONEBOT Authors <noreply@theonebot.invalid>
Installed-Size: $(du -sk "$pkg/usr" | cut -f1)
Depends: $depends
Section: devel
Priority: optional
Homepage: https://github.com/lucasmartins-ai/theONEBOT
Description: One local dashboard for Claude Code, Codex, Antigravity and Grok
 Starts the coding CLIs you installed and signed into, keeps one list of their
 sessions, and shows what each agent is doing and what waits for your approval.
CONTROL
    dpkg-deb --root-owner-group --build "$pkg" "$dist/theonebot_${version}_$debarch.deb"
    rm -rf "$stage"
    ;;
  *windows*)
    name="theONEBOT-$version-windows-x64"
    mkdir -p "$dist/$name"
    cp "$shell_bin" "$daemon_bin" "$dist/THIRD-PARTY-LICENSES.txt" "$dist/$name/"
    cp "$root/LICENSE" "$dist/$name/LICENSE.txt"
    cp "$root/NOTICE" "$dist/$name/NOTICE.txt"
    (cd "$dist" && 7z a -tzip -bso0 "$name-portable.zip" "$name")
    cp "$desktop/icons/icon.ico" "$dist/$name/theonebot.ico"
    nsis="$(command -v makensis || echo "/c/Program Files (x86)/NSIS/makensis.exe")"
    winpath() { if command -v cygpath >/dev/null; then cygpath -m "$1"; else echo "$1"; fi; }
    LC_ALL="${LC_ALL:-C.UTF-8}" "$nsis" -V2 -WX "-DVERSION=$version" "-DSTAGE=$(winpath "$dist/$name")" \
      "-DOUT=$(winpath "$dist/$name-setup.exe")" "$(winpath "$desktop/windows/installer.nsi")"
    ;;
  *)
    echo "package.sh: unsupported target $triple" >&2
    exit 2
    ;;
esac

echo "packaged $triple:"
ls -la "$dist"
