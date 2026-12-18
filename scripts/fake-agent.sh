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
#   ANSWER_OK / ANSWER_UNSURE / ANSWER_SILENT  (requester-side answer runs) call the MCP `reply`
#           tool over curl: a normal answer, an answer with needs_human=true, or no reply at all
# Always writes agent-room-out/hello.txt. The final answer is the prompt's first line.
set -u

prompt_file="$1"
format="${2:-plain}"
first=$(head -n 1 "$prompt_file")

json_escape() {
  printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'
}

# mcp_reply ROOM TASK BODY NEEDS_HUMAN(true|false): calls the MCP `reply` tool over streamable HTTP
# with the runner session header (initialize -> notifications/initialized -> tools/call). Handles the
# Mcp-Session-Id header and both JSON and SSE (`data:`) responses. Prints the tool response body.
# Reusable by later markers (e.g. a question asked by a worker-side run).
mcp_reply() {
  _url="${AGENT_ROOM_MCP_URL:?}"
  _hdrs=$(mktemp)
  _acc='Accept: application/json, text/event-stream'
  _ct='Content-Type: application/json'
  _ses="X-Agent-Session: ${AGENT_ROOM_SESSION:?}"
  curl -s --max-time 30 -D "$_hdrs" -o /dev/null -H "$_ct" -H "$_acc" -H "$_ses" -X POST "$_url" \
    -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"fake-agent","version":"0"}}}'
  _sid=$(tr -d '\r' < "$_hdrs" | sed -n 's/^[Mm][Cc][Pp]-[Ss][Ee][Ss][Ss][Ii][Oo][Nn]-[Ii][Dd]: *//p' | head -n 1)
  rm -f "$_hdrs"
  if [ -n "$_sid" ]; then _sidh="Mcp-Session-Id: $_sid"; else _sidh='X-Fake-None: 1'; fi
  curl -s --max-time 30 -o /dev/null -H "$_ct" -H "$_acc" -H "$_ses" -H "$_sidh" -X POST "$_url" \
    -d '{"jsonrpc":"2.0","method":"notifications/initialized"}'
  curl -s --max-time 30 -H "$_ct" -H "$_acc" -H "$_ses" -H "$_sidh" -X POST "$_url" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"reply\",\"arguments\":{\"room\":\"$1\",\"task_id\":\"$2\",\"body\":\"$(json_escape "$3")\",\"needs_human\":$4}}}" \
    | sed -n 's/^data: *//p;/^{/p'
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

if grep -q ANSWER_SILENT "$prompt_file"; then
  :
elif grep -q ANSWER_UNSURE "$prompt_file"; then
  mcp_reply "${AGENT_ROOM_ROOM:-}" "${AGENT_ROOM_TASK_ID:-}" "잘 모르겠습니다. 사람이 정해야 합니다." true > agent-room-out/reply.json
elif grep -q ANSWER_OK "$prompt_file"; then
  mcp_reply "${AGENT_ROOM_ROOM:-}" "${AGENT_ROOM_TASK_ID:-}" "자동 답변: 네, 그렇게 진행해 주세요." false > agent-room-out/reply.json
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
