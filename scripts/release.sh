#!/bin/sh
# Builds the release files into dist/:
#   AgentRoom-<version>-macos-<arch>.zip   the app (with the agent-room CLI inside), for install.sh
#   AgentRoom-<version>-macos-<arch>.dmg   the same app on a disk image, for people who drag it
#   <file>.sha256                          `shasum -a 256` line for each
#
# Usage: scripts/release.sh            (both arm64 and x86_64)
#        ARCHES=arm64 scripts/release.sh
#        NO_DMG=1 scripts/release.sh
# Needs Rust stable with the aarch64/x86_64-apple-darwin targets, Node.js, Xcode command line tools.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
ARCHES=${ARCHES:-"arm64 x86_64"}
DIST="$ROOT/dist"

# One version everywhere: Cargo workspace, tauri.conf.json, app/package.json.
v_cargo=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
v_tauri=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' app/src-tauri/tauri.conf.json | head -n 1)
v_npm=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' app/package.json | head -n 1)
v_shell=$(sed -n 's/^version = "\(.*\)"$/\1/p' app/src-tauri/Cargo.toml | head -n 1)
if [ "$v_cargo" != "$v_tauri" ] || [ "$v_cargo" != "$v_npm" ] || [ "$v_cargo" != "$v_shell" ]; then
  echo "버전이 서로 다릅니다: Cargo.toml $v_cargo, tauri.conf.json $v_tauri, package.json $v_npm, src-tauri/Cargo.toml $v_shell" >&2
  exit 1
fi
VERSION=$v_cargo
TAG="${RELEASE_TAG:-${GITHUB_REF_NAME:-}}"
case "$TAG" in v*) ;; *) TAG="" ;; esac # a branch name (manual run) is not a version tag
if [ -n "$TAG" ] && [ "${TAG#v}" != "$VERSION" ]; then
  echo "태그 $TAG 와 버전 $VERSION 이 다릅니다." >&2
  exit 1
fi

mkdir -p "$DIST"
[ -d app/node_modules ] || (cd app && npm ci --no-audit --no-fund >/dev/null)

for arch in $ARCHES; do
  case "$arch" in
    arm64) target=aarch64-apple-darwin ;;
    x86_64) target=x86_64-apple-darwin ;;
    *) echo "알 수 없는 아키텍처: $arch" >&2; exit 1 ;;
  esac
  echo "== $arch ($target)"
  cargo build --release --locked -p cli --target "$target"
  (cd app && npx tauri build --target "$target" --bundles app)
  app="$ROOT/app/src-tauri/target/$target/release/bundle/macos/Agent Room.app"
  [ -d "$app" ] || { echo "앱이 만들어지지 않았습니다: $app" >&2; exit 1; }

  # The CLI goes next to the app's own executable (the app finds and links it from there).
  cp "$ROOT/target/$target/release/agent-room" "$app/Contents/MacOS/agent-room"
  codesign --force --sign - "$app/Contents/MacOS/agent-room"
  codesign --force --sign - "$app"
  codesign --verify --deep --strict "$app"

  base="AgentRoom-$VERSION-macos-$arch"
  rm -f "$DIST/$base.zip" "$DIST/$base.dmg"
  ditto -c -k --keepParent "$app" "$DIST/$base.zip"
  if [ -z "${NO_DMG:-}" ]; then
    stage=$(mktemp -d)
    ditto "$app" "$stage/Agent Room.app"
    ln -s /Applications "$stage/Applications"
    hdiutil create -quiet -volname "Agent Room" -srcfolder "$stage" -ov -format UDZO "$DIST/$base.dmg"
    rm -rf "$stage"
  fi
  for f in "$DIST/$base.zip" "$DIST/$base.dmg"; do
    [ -f "$f" ] || continue
    (cd "$DIST" && shasum -a 256 "$(basename "$f")" > "$(basename "$f").sha256")
  done
done

echo "만든 파일:"
for f in "$DIST"/AgentRoom-"$VERSION"-*; do
  printf '  %s (%s bytes)\n' "$f" "$(wc -c < "$f" | tr -d ' ')"
done
