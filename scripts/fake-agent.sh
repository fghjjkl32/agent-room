#!/bin/sh
# Deterministic stand-in for claude/codex in tests (R10). Never calls a real AI.
#
# Usage (as a command template): sh scripts/fake-agent.sh {prompt_file} [claude]
#   claude  print Claude Code stream-json lines instead of plain text
# Runs in the task folder (worktree or lending folder). Markers in the prompt's request body (the
# `<<<요청` block; whole prompt when it has none):
#   FAIL    exit 1 after writing a message to stderr
#   COMMIT  create fake-change.txt and commit it (code tasks)
#   TOUCH <name>  (one per line) write <name> (holding the prompt's first line) in the work folder, uncommitted
#   DIRTY   write dirty.txt and leave it uncommitted (code tasks)
#   AISETUP commit .claude/settings.json (checks the PR body flags AI setup changes)
#   LEAK    commit leak.txt holding a fake GitHub token (code tasks; checks diff redaction)
#   SESSION write $AGENT_ROOM_SESSION / $AGENT_ROOM_MCP_URL into agent-room-out/
#   SLEEP   sleep 30 s in a child (pid in agent-room-out/sleep.pid) until the runner kills it
#   BACKGROUND leave `sleep 30` running in the background holding stdout (pid in bg.pid)
#   ANSWER_OK / ANSWER_UNSURE / ANSWER_SILENT  (requester-side answer runs) call the MCP `reply`
#           tool over curl: a normal answer, an answer with needs_human=true, or no reply at all
#   DOWNLOAD (task runs) call `download_artifact` for the first attachment id in the prompt, write
#           the tool response to agent-room-out/download.json and copy what landed in
#           agent-room-in/ to agent-room-out/downloaded.txt
#   PROBE_READ <path> / PROBE_WRITE <path>  (one per prompt line) try to read the file / create it
#           and append `read ok|denied <path>` / `write ok|denied <path>` to agent-room-out/probe.txt
#           (checks the runner's OS sandbox)
#   QUESTION_FIRST  (task runs only: prompt header "# Agent Room 요청") post a Question via `reply`
#           whose text carries ANSWER_OK (so the requester's auto-answer run, which runs this same
#           script, answers it), poll `get_thread` until an Answer arrives (60 s max), then commit
#           birth-year.txt so a PR is opened
# Always writes agent-room-out/hello.txt. The final answer is the prompt's first line.
set -u

prompt_file="$1"
format="${2:-plain}"
first=$(head -n 1 "$prompt_file")

# Markers (FAIL, COMMIT, TOUCH ...) are read only from the request body between the `<<<요청` and
# `요청>>>` lines, so history lines a workspace prompt embeds can never trigger them. Prompts
# without such a block (answer runs) are read whole.
markers=$(mktemp "${TMPDIR:-/tmp}/fake-agent.XXXXXX")
trap 'rm -f "$markers"' EXIT
if grep -q '^<<<요청$' "$prompt_file"; then
  sed -n '/^<<<요청$/,/^요청>>>$/p' "$prompt_file" | sed '1d;$d' > "$markers"
else
  cat "$prompt_file" > "$markers"
fi

json_escape() {
  printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'
}

# mcp_call TOOL ARGS_JSON: calls an MCP tool over streamable HTTP with the runner session header
# (initialize -> notifications/initialized -> tools/call). Handles the Mcp-Session-Id header and both
# JSON and SSE (`data:`) responses. Prints the tool response body.
mcp_call() {
  _url="${AGENT_ROOM_MCP_URL:?}"
  _hdrs=$(mktemp "${TMPDIR:-/tmp}/fake-agent.XXXXXX")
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
    -d "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" \
    | sed -n 's/^data: *//p;/^{/p'
}

# mcp_reply ROOM TASK BODY NEEDS_HUMAN(true|false): the `reply` tool.
mcp_reply() {
  mcp_call reply "{\"room\":\"$1\",\"task_id\":\"$2\",\"body\":\"$(json_escape "$3")\",\"needs_human\":$4}"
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

if grep -q PROBE_ "$markers"; then
  : > agent-room-out/probe.txt
  sed -n 's/^PROBE_READ //p' "$markers" | while IFS= read -r p; do
    if cat "$p" > /dev/null 2>&1; then echo "read ok $p"; else echo "read denied $p"; fi >> agent-room-out/probe.txt
  done
  sed -n 's/^PROBE_WRITE //p' "$markers" | while IFS= read -r p; do
    if ( : > "$p" ) 2> /dev/null; then echo "write ok $p"; else echo "write denied $p"; fi >> agent-room-out/probe.txt
  done
fi

if grep -q '^TOUCH ' "$markers"; then
  sed -n 's/^TOUCH //p' "$markers" | while IFS= read -r name; do
    case "$name" in */*|..*|"") continue ;; esac
    printf '%s\n' "$first" > "$name"
  done
fi

if grep -q DIRTY "$markers"; then
  printf 'unsaved work\n' > dirty.txt
fi

if grep -q COMMIT "$markers"; then
  printf 'fake change\n' > fake-change.txt
  tool_use Write "{\"file_path\":\"$(json_escape "$PWD/fake-change.txt")\",\"content\":\"fake change\"}"
  git add fake-change.txt
  git -c user.name="fake agent" -c user.email=fake@example.com -c commit.gpgsign=false commit -q --no-verify -m "fake: add fake-change.txt"
  tool_use Bash '{"command":"git commit -m \"fake: add fake-change.txt\""}'
fi

if grep -q AISETUP "$markers"; then
  mkdir -p .claude
  printf '{"hooks":{}}\n' > .claude/settings.json
  git add .claude/settings.json
  git -c user.name="fake agent" -c user.email=fake@example.com -c commit.gpgsign=false commit -q --no-verify -m "fake: add .claude/settings.json"
fi

if grep -q LEAK "$markers"; then
  printf 'token = ghp_0123456789abcdefghijABCDEFGHIJ012345\n' > leak.txt
  git add leak.txt
  git -c user.name="fake agent" -c user.email=fake@example.com -c commit.gpgsign=false commit -q --no-verify -m "fake: add leak.txt"
fi

if grep -q QUESTION_FIRST "$markers" && printf '%s' "$first" | grep -q '^# Agent Room 요청'; then
  room=$(sed -n 's/.*방 id \([0-9A-Za-z_-]*\),.*/\1/p' "$prompt_file" | head -n 1)
  task="${AGENT_ROOM_TASK_ID:-}"
  mcp_reply "$room" "$task" "birthYear 는 숫자(연도 4자리)로 저장할까요? ANSWER_OK" false > /dev/null
  thread=$(mktemp "${TMPDIR:-/tmp}/fake-agent.XXXXXX")
  i=0
  while [ $i -lt 60 ]; do
    mcp_call get_thread "{\"room\":\"$room\",\"task_id\":\"$task\"}" > "$thread"
    if grep -Eq 'kind[\\"]*:[\\"]*answer' "$thread"; then break; fi
    sleep 1
    i=$((i + 1))
  done
  rm -f "$thread"
  printf 'birthYear: number\n' > birth-year.txt
  tool_use Write "{\"file_path\":\"$(json_escape "$PWD/birth-year.txt")\",\"content\":\"birthYear\"}"
  git add birth-year.txt
  git -c user.name="fake agent" -c user.email=fake@example.com -c commit.gpgsign=false commit -q --no-verify -m "fake: add birthYear"
fi

if grep -q DOWNLOAD "$markers"; then
  room=$(sed -n 's/.*방 id \([0-9A-Za-z_-]*\),.*/\1/p' "$prompt_file" | head -n 1)
  art=$(sed -n 's/^첨부 파일 id: \([0-9A-Za-z_-]*\).*/\1/p' "$prompt_file" | head -n 1)
  mcp_call download_artifact "{\"room\":\"$room\",\"artifact_id\":\"$art\"}" > agent-room-out/download.json
  cat agent-room-in/* > agent-room-out/downloaded.txt 2>/dev/null
fi

if grep -q SESSION "$markers"; then
  printf '%s\n' "${AGENT_ROOM_SESSION:-}" > agent-room-out/session.txt
  printf '%s\n' "${AGENT_ROOM_MCP_URL:-}" > agent-room-out/mcp-url.txt
fi

if grep -q ANSWER_SILENT "$markers"; then
  :
elif grep -q ANSWER_UNSURE "$markers"; then
  mcp_reply "${AGENT_ROOM_ROOM:-}" "${AGENT_ROOM_TASK_ID:-}" "잘 모르겠습니다. 사람이 정해야 합니다." true > agent-room-out/reply.json
elif grep -q ANSWER_OK "$markers"; then
  mcp_reply "${AGENT_ROOM_ROOM:-}" "${AGENT_ROOM_TASK_ID:-}" "자동 답변: 네, 그렇게 진행해 주세요." false > agent-room-out/reply.json
fi

if grep -q SLEEP "$markers"; then
  sleep 30 &
  echo $! > agent-room-out/sleep.pid
  wait
fi

if grep -q BACKGROUND "$markers"; then
  # A grandchild that keeps stdout open after this script exits.
  sleep 30 &
  echo $! > agent-room-out/bg.pid
fi

if grep -q FAIL "$markers"; then
  echo "fake agent failed on purpose" >&2
  exit 1
fi

if [ "$format" = claude ]; then
  printf '{"type":"result","subtype":"success","is_error":false,"duration_ms":10,"num_turns":1,"result":"%s","session_id":"fake","total_cost_usd":0,"usage":{"input_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":1}}\n' "$(json_escape "$first")"
else
  echo "$first"
fi
