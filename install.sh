#!/bin/sh
# Agent Room installer for macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh -s -- --version v0.1.0
#   curl -fsSL https://raw.githubusercontent.com/fghjjkl32/agent-room/main/install.sh | sh -s -- --uninstall
#
# Installs "Agent Room.app" into ~/Applications (replacing an older copy after quitting it),
# links the agent-room command into ~/.local/bin, clears the download quarantine and opens the
# app. Running it again updates to the latest release.
#
# For testing without a release:
#   AGENT_ROOM_ZIP_URL       zip to install instead of the GitHub release (https:// or file://)
#   AGENT_ROOM_APP_DIR       where the app goes (default ~/Applications)
#   AGENT_ROOM_BIN_DIR       where the command link goes (default ~/.local/bin)
#   AGENT_ROOM_NO_OPEN=1     do not open the app at the end
set -eu

REPO="fghjjkl32/agent-room"
APP_NAME="Agent Room.app"
APP_ID="dev.agentroom.app"
APP_DIR="${AGENT_ROOM_APP_DIR:-$HOME/Applications}"
BIN_DIR="${AGENT_ROOM_BIN_DIR:-$HOME/.local/bin}"
APP="$APP_DIR/$APP_NAME"

say() { printf '%s\n' "$*"; }
fail() {
  printf '오류: %s\n' "$*" >&2
  exit 1
}

usage() {
  say "사용법: install.sh [--version vX.Y.Z] [--uninstall]"
  say "  --version   설치할 버전 (기본: 최신 릴리스)"
  say "  --uninstall 앱과 agent-room 명령을 지웁니다 (저장 폴더 ~/.agent-room 은 남깁니다)"
}

VERSION=""
UNINSTALL=""
while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      [ $# -ge 2 ] || fail "--version 뒤에 버전을 적어 주세요 (예: --version v0.1.0)."
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#--version=}"
      shift
      ;;
    --uninstall)
      UNINSTALL=1
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      fail "알 수 없는 옵션입니다: $1"
      ;;
  esac
done

[ "$(uname -s)" = "Darwin" ] || fail "Agent Room 은 macOS 전용입니다."

# Quits the installed app if it is running from $APP (never another copy), and waits for it.
APP_EXE="$APP/Contents/MacOS/agent-room-app"
quit_running_app() {
  # Only the app itself: an `agent-room serve` started from the bundled command line is the
  # user's own process and keeps running from the old file until they restart it.
  if ! pgrep -f "$APP_EXE" >/dev/null 2>&1; then
    return 0
  fi
  say "실행 중인 Agent Room 을 종료합니다. (방장인 방이 있으면 앱이 종료를 확인합니다.)"
  osascript -e "tell application id \"$APP_ID\" to quit" >/dev/null 2>&1 || true
  i=0
  while pgrep -f "$APP_EXE" >/dev/null 2>&1; do
    i=$((i + 1))
    if [ "$i" -ge 30 ]; then
      fail "Agent Room 이 종료되지 않았습니다. 메뉴 막대의 Agent Room 아이콘에서 '완전히 종료' 를 누른 뒤 다시 실행해 주세요."
    fi
    sleep 1
  done
}

if [ -n "$UNINSTALL" ]; then
  quit_running_app
  rm -rf "$APP"
  link="$BIN_DIR/agent-room"
  # Only the link this installer made (another agent-room there is someone's own build).
  if [ -L "$link" ] && [ "$(readlink "$link")" = "$APP/Contents/MacOS/agent-room" ]; then
    rm -f "$link"
  fi
  say "Agent Room 을 지웠습니다."
  say "남아 있는 것:"
  say "  - 저장 폴더 ~/.agent-room (방, 설정, 토큰). 지우려면: rm -rf ~/.agent-room"
  say "  - AI 도구의 MCP 등록. 지우려면: claude mcp remove agent-room -s user / gemini mcp remove -s user agent-room"
  say "    Codex 는 ~/.codex/config.toml 의 [mcp_servers.agent-room] 부분을 지웁니다."
  exit 0
fi

case "$(uname -m)" in
  arm64 | aarch64) ARCH=arm64 ;;
  x86_64)
    # An Intel shell on Apple silicon (Rosetta) still gets the native build.
    if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then ARCH=arm64; else ARCH=x86_64; fi
    ;;
  *) fail "지원하지 않는 CPU 입니다: $(uname -m)" ;;
esac

TMP=$(mktemp -d "${TMPDIR:-/tmp}/agent-room-install.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
trap 'exit 130' INT TERM

fetch() { # url dest
  case "$1" in
    file://*) cp "${1#file://}" "$2" ;;
    *) curl -fsSL --retry 3 -o "$2" "$1" ;;
  esac
}

if [ -n "${AGENT_ROOM_ZIP_URL:-}" ]; then
  URL="$AGENT_ROOM_ZIP_URL"
  TAG="(직접 지정)"
else
  if [ -z "$VERSION" ]; then
    say "최신 릴리스를 확인합니다…"
    fetch "https://api.github.com/repos/$REPO/releases/latest" "$TMP/latest.json" || fail "GitHub 에서 최신 릴리스를 찾지 못했습니다. 인터넷 연결을 확인하거나 --version 으로 버전을 적어 주세요."
    VERSION=$(sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' "$TMP/latest.json" | head -n 1)
    [ -n "$VERSION" ] || fail "최신 릴리스의 버전을 읽지 못했습니다."
  fi
  case "$VERSION" in v*) TAG="$VERSION" ;; *) TAG="v$VERSION" ;; esac
  URL="https://github.com/$REPO/releases/download/$TAG/AgentRoom-${TAG#v}-macos-$ARCH.zip"
fi

say "Agent Room $TAG ($ARCH) 을 내려받습니다…"
fetch "$URL" "$TMP/app.zip" || fail "내려받지 못했습니다: $URL"

# Check the published checksum when there is one (releases always have it).
if fetch "$URL.sha256" "$TMP/app.zip.sha256" 2>/dev/null; then
  want=$(cut -d ' ' -f 1 "$TMP/app.zip.sha256")
  got=$(shasum -a 256 "$TMP/app.zip" | cut -d ' ' -f 1)
  [ "$want" = "$got" ] || fail "내려받은 파일의 체크섬이 맞지 않습니다. 다시 시도해 주세요."
elif [ -z "${AGENT_ROOM_ZIP_URL:-}" ]; then
  fail "체크섬 파일($URL.sha256)을 내려받지 못했습니다."
fi

ditto -x -k "$TMP/app.zip" "$TMP/unpacked"
[ -d "$TMP/unpacked/$APP_NAME" ] || fail "내려받은 파일에 $APP_NAME 이 없습니다."

mkdir -p "$APP_DIR"
# Copy next to the old app first, so a failed copy never leaves the user without one.
NEW="$APP_DIR/.$APP_NAME.new"
rm -rf "$NEW"
ditto "$TMP/unpacked/$APP_NAME" "$NEW" || { rm -rf "$NEW"; fail "앱을 $APP_DIR 에 복사하지 못했습니다."; }
quit_running_app
rm -rf "$APP"
mv "$NEW" "$APP"
# Downloaded with curl there is usually no quarantine flag, but a copied zip may carry one.
xattr -dr com.apple.quarantine "$APP" 2>/dev/null || true
say "앱을 설치했습니다: $APP"

CLI="$APP/Contents/MacOS/agent-room"
if [ -x "$CLI" ]; then
  mkdir -p "$BIN_DIR"
  link="$BIN_DIR/agent-room"
  if [ -e "$link" ] && [ ! -L "$link" ]; then
    say "주의: $link 에 다른 agent-room 파일이 있어 바꾸지 않았습니다. 앱의 명령줄 도구는 $CLI 입니다."
  else
    ln -sfn "$CLI" "$link"
    say "명령줄 도구를 연결했습니다: $link"
  fi
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *)
      say ""
      say "$BIN_DIR 가 PATH 에 없습니다. 터미널에서 agent-room 을 바로 쓰려면 다음 줄을 ~/.zshrc 에 넣은 뒤 새 터미널을 열어 주세요:"
      say "  export PATH=\"$BIN_DIR:\$PATH\""
      ;;
  esac
fi

say ""
say "다 됐습니다. 앱이 열리면 소개와 'AI 연결하기' 안내를 따라 주세요."
say "지우려면: curl -fsSL https://raw.githubusercontent.com/$REPO/main/install.sh | sh -s -- --uninstall"
if [ -z "${AGENT_ROOM_NO_OPEN:-}" ]; then
  open "$APP"
fi
