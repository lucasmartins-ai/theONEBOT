#!/usr/bin/env sh
# Installs theONEBOT for the current user (no root): ~/.local/{lib,bin,share}.
# Uninstall: rm -r ~/.local/lib/theonebot ~/.local/bin/theonebot \
#   ~/.local/share/applications/theonebot.desktop \
#   ~/.local/share/icons/hicolor/256x256/apps/theonebot.png
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"
lib="$prefix/lib/theonebot"
mkdir -p "$lib" "$prefix/bin" "$prefix/share/applications" "$prefix/share/icons/hicolor/256x256/apps"
install -m 755 "$here/theonebot" "$here/nexus-daemon" "$lib/"
ln -sf "$lib/theonebot" "$prefix/bin/theonebot"
install -m 644 "$here/theonebot.png" "$prefix/share/icons/hicolor/256x256/apps/theonebot.png"
# Escape sed replacement metacharacters (\, &, |) in the install path.
lib_sed=$(printf '%s' "$lib" | sed 's/[\\&|]/\\&/g')
sed "s|@BINDIR@|$lib_sed|" "$here/theonebot.desktop" > "$prefix/share/applications/theonebot.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$prefix/share/applications" || true
command -v xdg-mime >/dev/null 2>&1 && xdg-mime default theonebot.desktop x-scheme-handler/theonebot || true
echo "theONEBOT installed in $lib. Open it from your app menu, or run: theonebot"
