#!/usr/bin/env bash
# Package checks for the macOS app bundle (ADR-0010), used by .github/workflows/release.yml on the
# Cutframe.app it ships and by the `macos-bundle` job of .github/workflows/ci.yml (input `package`).
#
#   scripts/check-macos-bundle.sh target/release/bundle/macos/Cutframe.app
#
# Checks, in order:
#   1. the bundle and its executable (CFBundleExecutable) exist
#   2. FFmpeg is linked via @rpath from Contents/Frameworks, LC_RPATH is only
#      @executable_path/../Frameworks-style, nothing outside the bundle or the system is linked
#   3. macOS 13.0 everywhere: LSMinimumSystemVersion, the executable's minos, no dylib above 13.0;
#      Info.plist carries NSMicrophoneUsageDescription (merged from src-tauri/Info.plist)
#   4. the ad-hoc code signature verifies (codesign --verify --deep --strict)
#   5. the bundled FFmpeg dylibs are the pinned LGPL build (scripts/check-ffmpeg-license.mjs)
#   6. FFmpeg licence + notice (the LGPL text), fonts and effect packages are in Contents/Resources
#   7. `--smoke-test` (src-tauri/src/smoke_test.rs): exit code 0 with the reason of any other code,
#      and a "smoke test passed" line with mode=Native, backend=Metal, presented>=30
#
# Every check runs even if an earlier one failed (only a missing bundle stops the script): each
# failure is reported as a `::error title=...::` annotation and the script exits 1 if any failed.
# The app's own watchdog ends the smoke test after 90 s; the calling step has a timeout backstop.
set -uo pipefail

if [ $# -ne 1 ]; then
  echo "usage: $0 <path to Cutframe.app>" >&2
  exit 2
fi

failures=()
# err <title> <message>: record one failure and annotate it.
err() {
  failures+=("$1: $2")
  echo "::error title=$1::$2"
}
section() { printf '\n===== %s =====\n' "$1"; }

# ---- 1. Bundle and executable ------------------------------------------------------------------
section 'App bundle'
app=$1
if [ ! -d "$app" ]; then
  err 'App bundle missing' "$app not found"
  ls -la "$(dirname "$app")" || true
  exit 1
fi
app=$(cd "$app" && pwd)
exe=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist" 2>/dev/null || true)
bin="$app/Contents/MacOS/$exe"
if [ -z "$exe" ] || [ ! -f "$bin" ]; then
  err 'App bundle missing' "no executable in $app (CFBundleExecutable '$exe')"
  find "$app" -maxdepth 3 | sort
  exit 1
fi
echo "App: $app"
echo "Executable: $bin"
find "$app" -maxdepth 3 | sort
fw="$app/Contents/Frameworks"
res="$app/Contents/Resources"

# ---- 2. FFmpeg via @rpath from Contents/Frameworks ---------------------------------------------
# The app loads FFmpeg only through @rpath from Contents/Frameworks: no absolute path into the build
# machine (.ffmpeg/lib, Homebrew), no rpath other than the bundle's own.
section 'Bundle linkage'
t='Bundle linkage'
echo "----- otool -L $bin -----"
otool -L "$bin"
libs=$(otool -L "$bin" | tail -n +2 | awk '{print $1}')
ff=$(echo "$libs" | grep -E '/lib(av|sw|postproc)[a-z]*\.' || true)
[ -n "$ff" ] || err "$t" "the executable links no FFmpeg library"
for l in $ff; do
  case "$l" in
    @rpath/*) [ -f "$fw/${l#@rpath/}" ] || err "$t" "$l is linked but $fw/${l#@rpath/} is missing" ;;
    *) err "$t" "FFmpeg linked by absolute path, not @rpath: $l" ;;
  esac
done
for l in $libs; do
  case "$l" in
    @rpath/*|/usr/lib/*|/System/Library/*) ;;
    *) err "$t" "non-system library outside the bundle: $l" ;;
  esac
done

echo "----- LC_RPATH -----"
rpaths=$(otool -l "$bin" | awk '/cmd LC_RPATH/{f=1} f&&/ path /{print $2; f=0}')
echo "$rpaths"
echo "$rpaths" | grep -qx '@executable_path/../Frameworks' || err "$t" "no LC_RPATH @executable_path/../Frameworks"
for r in $rpaths; do
  case "$r" in
    @executable_path/*|@loader_path/*) ;;
    *) err "$t" "absolute LC_RPATH in the shipped binary: $r" ;;
  esac
done

echo "----- Contents/Frameworks -----"
ls -la "$fw" || true
for d in "$fw"/*.dylib; do
  [ -e "$d" ] || { err "$t" "no dylibs in $fw"; break; }
  for l in $(otool -L "$d" | tail -n +2 | awk '{print $1}'); do
    case "$l" in
      @rpath/*) [ -f "$fw/${l#@rpath/}" ] || err "$t" "$(basename "$d") needs $l, missing from Frameworks" ;;
      /usr/lib/*|/System/Library/*) ;;
      *) err "$t" "$(basename "$d") links a library outside the bundle: $l" ;;
    esac
  done
done

# ---- 3. macOS 13.0 everywhere (ADR-0010 decision 2) --------------------------------------------
section 'Minimum OS'
t='Minimum OS'
plist=$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$app/Contents/Info.plist" 2>/dev/null || true)
echo "LSMinimumSystemVersion: $plist"
[ "$plist" = "13.0" ] || err "$t" "LSMinimumSystemVersion is '$plist', expected 13.0"
# Without it macOS ends the app on the first microphone access (voiceover recording).
mic=$(/usr/libexec/PlistBuddy -c 'Print :NSMicrophoneUsageDescription' "$app/Contents/Info.plist" 2>/dev/null || true)
echo "NSMicrophoneUsageDescription: $mic"
[ -n "$mic" ] || err 'Info.plist' 'NSMicrophoneUsageDescription is missing (src-tauri/Info.plist not merged)'
# awk reads to the end (no `exit`): an early exit would SIGPIPE otool and fail under pipefail.
minos() { otool -l "$1" | awk '/cmd LC_BUILD_VERSION/{f=1} f && !done && / minos /{print $2; done=1}'; }
m=$(minos "$bin")
echo "$(basename "$bin"): minos $m"
[ "$m" = "13.0" ] || err "$t" "executable minos is '$m', expected 13.0"
for d in "$fw"/*.dylib; do
  [ -e "$d" ] || continue
  m=$(minos "$d")
  echo "$(basename "$d"): minos $m"
  # Newer than 13.0 would stop the app from loading on macOS 13.
  if [ -z "$m" ] || [ "$(printf '%s\n13.0\n' "$m" | sort -t. -k1,1n -k2,2n | tail -n 1)" != "13.0" ]; then
    err "$t" "$(basename "$d") minos is '$m', above 13.0"
  fi
done

# ---- 4. Ad-hoc signature (ADR-0010 decision 8) -------------------------------------------------
# arm64 code must be signed to run, and a dylib changed after signing makes macOS call the app
# "damaged".
section 'Code signature'
codesign -dv --verbose=2 "$app" 2>&1 || true
codesign --verify --deep --strict --verbose=2 "$app" ||
  err 'Code signature' "codesign --verify --deep --strict failed for $app"

# ---- 5. FFmpeg dylib licence -------------------------------------------------------------------
# Licence gate on what users get: the dylibs inside the bundle (same rules as .ffmpeg/lib; it also
# fails if a library listed in scripts/ffmpeg.json is missing from Frameworks).
section 'Bundled FFmpeg licence'
node "$(dirname "$0")/check-ffmpeg-license.mjs" "$fw" --platform macos-arm64 ||
  err 'Bundled FFmpeg licence' "the dylibs in $fw are not the pinned LGPL build (see the errors above)"

# ---- 6. Licences, fonts and effect packages ----------------------------------------------------
section 'Bundle resources'
for f in licenses/ffmpeg/LICENSE.txt licenses/ffmpeg/NOTICE.txt \
    fonts/NotoSans/NotoSans-Regular.ttf fonts/NotoSans/OFL.txt \
    effects/warm-film/effect.json effects/warm-film/shader.wgsl \
    effects/gaussian-blur/effect.json effects/gaussian-blur/shader.wgsl; do
  if [ -f "$res/$f" ]; then echo "present: Contents/Resources/$f"; else err 'Bundle resources' "missing Contents/Resources/$f"; fi
done
if [ -f "$res/licenses/ffmpeg/LICENSE.txt" ] && ! grep -q 'GNU LESSER GENERAL PUBLIC LICENSE' "$res/licenses/ffmpeg/LICENSE.txt"; then
  err 'Bundle resources' "licenses/ffmpeg/LICENSE.txt is not the LGPL text"
fi

# ---- 7. Smoke test -----------------------------------------------------------------------------
# The LGPL check of the loaded FFmpeg, one offscreen frame, then 30 frames presented into the native
# preview's CAMetalLayer view on the runner's paravirtual Metal device (ADR-0005 amendment
# 2026-11-30, task 0440). A fallback to the `frames` mode (exit code 3) or a missing Metal adapter
# (exit code 2) fails it.
section 'Smoke test'
smoke_test() {
  local t='Smoke test failed' log code reason line presented
  log=$(NO_COLOR=1 "$bin" --smoke-test 2>&1)
  code=$?
  echo "----- smoke test log ($bin) -----"
  printf '%s\n' "$log"
  echo "----- exit code $code -----"
  # Exit codes of src-tauri/src/smoke_test.rs (keep in sync with `Outcome`).
  case $code in
    0) ;;
    1) reason='no offscreen frame rendered' ;;
    2) reason='no GPU adapter (no Metal device), the preview is unavailable' ;;
    3) reason='the native preview view has no surface (fell back to the frames mode)' ;;
    4) reason='fewer than 30 frames presented to the preview view within 20 s' ;;
    5) reason='watchdog: the smoke test did not finish within 90 s (hang)' ;;
    6) reason='linked FFmpeg failed the LGPL licence check' ;;
    *) reason='unexpected exit code (crash, panic or dyld error?)' ;;
  esac
  if [ "$code" -ne 0 ]; then
    err "$t" "exit code $code: $reason"
    return
  fi
  line=$(printf '%s\n' "$log" | grep 'smoke test passed' | tail -n 1 || true)
  if [ -z "$line" ]; then
    err "$t" 'exit code 0 but no "smoke test passed" line in the log'
    return
  fi
  # Exit 0 alone is not enough: a silent fallback to the `frames` mode must not pass.
  printf '%s\n' "$line" | grep -Eq '(^|[^[:alnum:]_])mode=Native([^[:alnum:]_]|$)' ||
    { err "$t" "preview is not in Native mode: $line"; return; }
  printf '%s\n' "$line" | grep -Eq '(^|[^[:alnum:]_])backend=Metal([^[:alnum:]_]|$)' ||
    { err "$t" "preview is not on Metal (ADR-0010): $line"; return; }
  presented=$(printf '%s\n' "$line" | sed -nE 's/.*[^[:alnum:]_]presented=([0-9]+).*/\1/p')
  if [ -z "$presented" ] || [ "$presented" -lt 30 ]; then
    err "$t" "fewer than 30 frames presented: $line"
    return
  fi
  echo "Smoke test passed: $line"
}
smoke_test

echo
if [ ${#failures[@]} -gt 0 ]; then
  echo "macOS bundle checks FAILED (${#failures[@]}):"
  printf '  - %s\n' "${failures[@]}"
  exit 1
fi
echo "macOS bundle checks passed: linkage, minimum OS, signature, FFmpeg licence, resources, smoke test."
