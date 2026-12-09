#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
root="$PWD"

[[ "$(uname -s)" == "Darwin" ]] || { echo "macOS build requires macOS" >&2; exit 2; }
[[ "$(uname -m)" == "arm64" ]] || { echo "macOS build supports Apple Silicon (arm64) only" >&2; exit 2; }

target="aarch64-apple-darwin"
profile="release"
unsigned=false
create_dmg=false
install_app=false
skip_install=false
out_dir="$root/dist/release"
repo_slug="antigravity-hub"
release_version=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --debug) profile="debug" ;;
    --unsigned) unsigned=true ;;
    --dmg) create_dmg=true ;;
    --install) install_app=true ;;
    --skip-install) skip_install=true ;;
    --out-dir)
      shift
      [[ $# -gt 0 ]] || { echo "Missing value for --out-dir" >&2; exit 2; }
      out_dir="$1"
      ;;
    --repo)
      shift
      [[ $# -gt 0 ]] || { echo "Missing value for --repo" >&2; exit 2; }
      repo_slug="$1"
      ;;
    --version)
      shift
      [[ $# -gt 0 ]] || { echo "Missing value for --version" >&2; exit 2; }
      release_version="$1"
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
  shift
done

if ! $unsigned; then
  : "${APPLE_SIGN_ID:?Missing APPLE_SIGN_ID (or pass --unsigned for ad-hoc local signing)}"
fi

export MACOSX_DEPLOYMENT_TARGET=15.0

if ! $skip_install; then
  pnpm install --frozen-lockfile
fi

build_cmd=(pnpm exec tauri build --target "$target" --bundles app --ci)
if [[ "$profile" == "debug" ]]; then
  build_cmd+=(--debug)
fi
env -u APPLE_SIGNING_IDENTITY -u APPLE_CERTIFICATE -u APPLE_CERTIFICATE_PASSWORD \
  -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID -u APPLE_API_ISSUER -u APPLE_API_KEY -u APPLE_API_KEY_PATH \
  "${build_cmd[@]}"

app="$root/src-tauri/target/$target/$profile/bundle/macos/Antigravity Hub.app"
[[ -d "$app" ]] || { echo "Expected app bundle not found: $app" >&2; exit 1; }

min_os="$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$app/Contents/Info.plist")"
[[ "$min_os" == "15.0" ]] || { echo "Expected LSMinimumSystemVersion=15.0, got $min_os" >&2; exit 1; }

if ! $unsigned; then
  codesign --force --timestamp --options runtime --sign "$APPLE_SIGN_ID" \
    --identifier dev.antigravity.hub "$app"
  if [[ -n "${APPLE_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" && -n "${APPLE_TEAM_ID:-}" ]]; then
    notary_zip="$(mktemp -t antigravity-hub-notary).zip"
    trap 'rm -f "$notary_zip"' EXIT
    ditto -c -k --sequesterRsrc --keepParent "$app" "$notary_zip"
    xcrun notarytool submit "$notary_zip" \
      --apple-id "$APPLE_ID" \
      --password "$APPLE_APP_PASSWORD" \
      --team-id "$APPLE_TEAM_ID" \
      --wait
    xcrun stapler staple "$app"
    rm -f "$notary_zip"
    trap - EXIT
  fi
else
  codesign --force --sign - --timestamp=none --identifier dev.antigravity.hub "$app"
fi

codesign --verify --deep --strict "$app"
signature="$(codesign --display --verbose=2 "$app" 2>&1)"
[[ "$signature" == *$'\nIdentifier=dev.antigravity.hub\n'* ]] || {
  echo "Unexpected bundle identifier in code signature" >&2
  exit 1
}

if $create_dmg; then
  if [[ -z "$release_version" ]]; then
    release_version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")"
  fi
  suffix=""
  if $unsigned; then
    suffix="-unsigned"
  fi
  mkdir -p "$out_dir"
  dmg_out="$out_dir/${repo_slug}_${release_version}_macos-arm64${suffix}.dmg"
  tar_out="$out_dir/${repo_slug}_${release_version}_macos-arm64${suffix}.app.tar.gz"
  dmg_stage="$(mktemp -d)"
  trap 'rm -rf "$dmg_stage"' EXIT
  rm -f "$dmg_out" "$tar_out"
  ditto "$app" "$dmg_stage/Antigravity Hub.app"
  COPYFILE_DISABLE=1 tar -C "$dmg_stage" -czf "$tar_out" "Antigravity Hub.app"
  ln -s /Applications "$dmg_stage/Applications"
  hdiutil create -volname "Antigravity Hub" -srcfolder "$dmg_stage" -ov -format UDZO "$dmg_out"
  rm -rf "$dmg_stage"
  trap - EXIT
  printf '%s\n' "$dmg_out" "$tar_out"
fi

if $install_app; then
  rm -rf "/Applications/Antigravity Hub.app"
  ditto "$app" "/Applications/Antigravity Hub.app"
  codesign --verify --deep --strict "/Applications/Antigravity Hub.app"
fi

printf '%s\n' "$app"
