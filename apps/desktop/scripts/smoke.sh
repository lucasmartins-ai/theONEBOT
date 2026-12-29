#!/usr/bin/env bash
# Installs the package in apps/desktop/dist/ the way a person would, opens the
# app, checks that the dashboard answers, closes it and uninstalls.
#
# Usage: smoke.sh [port]      default 4850, so a running theONEBOT is left alone
# Linux needs root for apt and xvfb; meant for CI there.
set -euo pipefail

desktop="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dist="$desktop/dist"
port="${1:-4850}"
work="$(mktemp -d)"
home="$work/home"
mkdir -p "$home/config"
sed "s/127\.0\.0\.1:4747/127.0.0.1:$port/" "$desktop/seed/policies.toml" > "$home/config/policies.toml"
grep -q "127.0.0.1:$port" "$home/config/policies.toml"
export THEONEBOT_HOME="$home"
os="$(uname -s)"
pid=""
display_pid=""

fail() {
  echo "smoke: $1" >&2
  tail -n 40 "$home"/runtime/logs/*.log "$work"/*.log >&2 2>/dev/null || true
  exit 1
}
answers() { curl -fsS -m 5 "http://127.0.0.1:$port$1" "${@:2}"; }
cleanup() {
  [[ -n "$pid" ]] && kill "$pid" 2>/dev/null || true
  [[ -n "$display_pid" ]] && kill "$display_pid" 2>/dev/null || true
}
trap cleanup EXIT

if answers / >/dev/null 2>&1; then fail "port $port is already taken"; fi

case "$os" in
  Darwin)
    dmg=("$dist"/*.dmg)
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/mnt" "${dmg[0]}"
    cp -R "$work/mnt/theONEBOT.app" "$work/"
    hdiutil detach -quiet "$work/mnt"
    codesign --verify --deep "$work/theONEBOT.app"
    "$work/theONEBOT.app/Contents/MacOS/theonebot" >"$work/app.log" 2>&1 &
    pid=$!
    ;;
  Linux)
    deb=("$dist"/*.deb)
    sudo apt-get install -y --no-install-recommends "${deb[0]}" xvfb >"$work/apt.log" 2>&1 ||
      fail "apt could not install ${deb[0]}"
    command -v theonebot >/dev/null || fail "theonebot is not on PATH"
    Xvfb :99 -screen 0 1280x800x24 >"$work/xvfb.log" 2>&1 &
    display_pid=$!
    for _ in $(seq 1 50); do
      [[ -S /tmp/.X11-unix/X99 ]] && break
      sleep 0.1
    done
    DISPLAY=:99 theonebot >"$work/app.log" 2>&1 &
    pid=$!
    ;;
  MINGW* | MSYS*)
    setup=("$dist"/*-setup.exe)
    THEONEBOT_HOME="$(cygpath -w "$home")"
    export THEONEBOT_HOME
    MSYS2_ARG_CONV_EXCL='*' "${setup[0]}" /S || fail "the installer failed"
    app="$(cygpath "$LOCALAPPDATA")/Programs/theONEBOT"
    [[ -f "$app/theonebot.exe" && -f "$app/uninstall.exe" ]] || fail "files are missing in $app"
    "$app/theonebot.exe" >"$work/app.log" 2>&1 &
    pid=$!
    ;;
  *) fail "unsupported system $os" ;;
esac

for _ in $(seq 1 60); do
  answers / >/dev/null 2>&1 && break
  sleep 1
done
page="$(answers /)" || fail "the dashboard did not answer"
grep -q "theONEBOT" <<<"$page" || fail "the page is not the dashboard"
script="$(grep -oE '/assets/index-[^"]+\.js' <<<"$page" | head -1)"
answers "$script" -o /dev/null || fail "the dashboard script is missing"
token="$(cat "$home/runtime/.daemon-token")"
answers /api/v1/onboarding/status -H "Authorization: Bearer $token" >"$work/onboarding.json" || fail "the API refused the token"
if answers /api/v1/onboarding/status >/dev/null 2>&1; then fail "the API answered without a token"; fi
echo "smoke: dashboard and API answer on port $port"

case "$os" in
  # Without /F this closes the window, as a person would.
  MINGW* | MSYS*) MSYS2_ARG_CONV_EXCL='*' taskkill /IM theonebot.exe >/dev/null || fail "the window did not close" ;;
  *) kill "$pid" ;;
esac
pid=""
for _ in $(seq 1 20); do
  answers / >/dev/null 2>&1 || break
  sleep 1
done
if answers / >/dev/null 2>&1; then fail "the daemon outlived the app"; fi
echo "smoke: closing the app stopped the daemon"

case "$os" in
  Linux)
    sudo apt-get remove -y theonebot >/dev/null
    if [[ -e /usr/lib/theonebot ]]; then fail "still installed after removal"; fi
    ;;
  MINGW* | MSYS*)
    sleep 2
    MSYS2_ARG_CONV_EXCL='*' "$app/uninstall.exe" /S
    for _ in $(seq 1 20); do
      [[ -e "$app" ]] || break
      sleep 1
    done
    if [[ -e "$app" ]]; then fail "files left in $app: $(ls "$app")"; fi
    ;;
esac
echo "smoke: ok"
