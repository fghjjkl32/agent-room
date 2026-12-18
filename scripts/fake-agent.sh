#!/bin/sh
# Deterministic stand-in for claude/codex in tests (R10). Never calls a real AI.
#
# Usage (as a command template): sh scripts/fake-agent.sh {prompt_file} [claude]
#   claude  print Claude Code stream-json lines instead of plain text
# Runs in the task folder (worktree or lending folder). Markers in the prompt (request body):
#   FAIL    exit 1 after writing a message to stderr
#   COMMIT  create fake-change.txt and commit it (code tasks)
#   DIRTY   write dirty.txt and leave it uncommitted (code tasks)
#   SESSION write $AGENT_ROOM_SESSION / $AGENT_ROOM_MCP_URL into agent-room-out/
#   SLEEP   sleep 30 s in a child (pid in agent-room-out/sleep.pid) until the runner kills it
#   BACKGROUND leave `sleep 30` running in the background holding stdout (pid in bg.pid)
# Always writes agent-room-out/hello.txt. The final answer is the prompt's first line.
set -u

prompt_file="$1"
format="${2:-plain}"
first=$(head -n 1 "$prompt_file")

json_escape() {
  printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'
}

tool_use() { # name, input-json
  [ "$format" = claude ] || return 0
  printf '{"type":"assistant","message":{"id":"msg_fake","type":"message","role":"assistant","model":"fake","content":[{"type":"tool_use","id":"toolu_fake","name":"%s","input":%s}],"stop_reason":null,"usage":{"input_tokens":1,"output_tokens":1}},"parent_tool_use_id":null,"session_id":"fake"}\n' "$1" "$2"
}

if [ "$format" = claude ]; then
  printf '{"type":"system","subtype":"init","cwd":"%s","session_id":"fake","tools":["Read","Edit","Write","Bash"],"model":"fake"}\n' "$(json_escape "$PWD")"
fi
tool_use Read "{\"file_path\":\"$(json_escape "$prompt_file")\"}"

mkdir -p agent-room-out
printf 'hello from fake agent\n' > agent-room-out/hello.txt
tool_use Write "{\"file_path\":\"$(json_escape "$PWD/agent-room-out/hello.txt")\",\"content\":\"hello\"}"

if grep -q DIRTY "$prompt_file"; then
  printf 'unsaved work\n' > dirty.txt
fi

if grep -q COMMIT "$prompt_file"; then
  printf 'fake change\n' > fake-change.txt
  tool_use Write "{\"file_path\":\"$(json_escape "$PWD/fake-change.txt")\",\"content\":\"fake change\"}"
  git add fake-change.txt
  git -c user.name="fake agent" -c user.email=fake@example.com -c commit.gpgsign=false commit -q --no-verify -m "fake: add fake-change.txt"
  tool_use Bash '{"command":"git commit -m \"fake: add fake-change.txt\""}'
fi

if grep -q SESSION "$prompt_file"; then
  printf '%s\n' "${AGENT_ROOM_SESSION:-}" > agent-room-out/session.txt
  printf '%s\n' "${AGENT_ROOM_MCP_URL:-}" > agent-room-out/mcp-url.txt
fi

if grep -q SLEEP "$prompt_file"; then
  sleep 30 &
  echo $! > agent-room-out/sleep.pid
  wait
fi

if grep -q BACKGROUND "$prompt_file"; then
  # A grandchild that keeps stdout open after this script exits.
  sleep 30 &
  echo $! > agent-room-out/bg.pid
fi

if grep -q FAIL "$prompt_file"; then
  echo "fake agent failed on purpose" >&2
  exit 1
fi

if [ "$format" = claude ]; then
  printf '{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"num_turns":1,"result":"%s","session_id":"fake","total_cost_usd":0,"usage":{"input_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":1}}\n' "$(json_escape "$first")"
else
  echo "$first"
fi
