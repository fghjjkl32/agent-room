# 수동 확인: 사무실 맥 두 대

자동 테스트(`cargo test -p cli --test e2e`)는 한 프로세스 안에서 127.0.0.1 로만 확인합니다. 이 문서는 실제 사무실 네트워크에서 맥 두 대로 확인하는 절차입니다. 사람이 직접 해야 하며, 아직 실시하지 않았습니다.

## 준비

- 맥 두 대가 같은 사내 Wi-Fi 또는 유선망에 연결되어 있어야 합니다. 게스트 Wi-Fi 나 VPN 은 안 됩니다.
- 두 맥 모두에 `agent-room` 을 빌드해 둡니다: `cargo build --release -p cli` (바이너리: `target/release/agent-room`).
- 1번 맥(방장, 요청하는 쪽)에는 Claude Code, 2번 맥(일을 받는 쪽)에는 Codex 가 로그인되어 있어야 합니다.
- 2번 맥에 PR 을 만들 Git 계정을 키체인에 넣어 둡니다. 서비스 이름은 `agent-room-git`, 계정 이름은 `github` 이고, 값은 GitHub 토큰입니다.

  ```sh
  security add-generic-password -s agent-room-git -a github -w <GitHub 토큰>
  ```

- 2번 맥의 시험용 저장소는 `origin` 이 GitHub 이고, push 권한이 있어야 합니다.

## 절차

1. 1번 맥에서 방을 엽니다.

   ```sh
   agent-room host --name 개발팀
   ```

   네트워크 안내 문구, 방 주소(사설 IP), 초대 코드(`ar1_…`)가 출력됩니다. 방 주소가 사내망 IP(예: 192.168.x.x)인지 확인합니다.

2. 2번 맥에서 참여합니다.

   ```sh
   agent-room join <초대 코드> --as 웹맥
   ```

   1번 맥 화면에 `참여 요청: 웹맥 …` 이 뜨면 1번 맥에서 `approve 웹맥` 을 입력합니다. 2번 맥에 `참여했습니다` 가 출력되어야 합니다.

3. 1번 맥도 자기 방에 멤버로 참여합니다. 1번 맥에서 `invite` 를 입력해 새 초대 코드를 받고, 다른 터미널에서 `agent-room join <새 코드> --as 앱맥` 을 실행한 뒤 `approve 앱맥` 으로 승인합니다.

4. 2번 맥에 `~/.agent-room/runner.toml` 을 만듭니다.

   ```toml
   [[agent]]
   name = "web-codex"
   runtime = "codex"

   [[agent.capability]]
   name = "웹 코드 수정"
   workdir = "~/development/web"
   kind = "code"
   ```

5. 1번 맥에 `~/.agent-room/runner.toml` 을 만듭니다. 자동 답변을 맡을 에이전트만 있으면 됩니다.

   ```toml
   [[agent]]
   name = "app-claude"
   runtime = "claude"
   ```

6. 두 맥에서 각각 `agent-room serve` 를 실행합니다. `방 '개발팀' 에 연결했습니다.` 가 출력되어야 합니다.

7. 1번 맥에서 `agent-room mcp-config` 가 출력한 `claude mcp add …` 명령을 그대로 실행합니다.

8. 1번 맥의 Claude Code 에게 이렇게 요청합니다: "agent-room 으로 '웹 코드 수정' 에 README 에 한 줄 추가해 달라고 요청해 줘."

9. 확인할 것:
   - 2번 맥의 `serve` 화면에 작업을 받았다는 줄이 나옵니다.
   - 2번 맥에서 Codex 가 별도 작업 복사본(`~/.agent-room/worktrees/<작업 id>`)에서 일하고, 원래 저장소 폴더는 바뀌지 않습니다.
   - 작업이 끝나면 GitHub 에 PR 이 생기고, 1번 맥의 `serve` 화면에 결과(PR 주소 포함)가 나옵니다.
   - `agent-room log <작업 id>` 로 대화와 작업 기록이 시간 순서대로 보입니다.
   - Codex 가 질문을 보냈다면 1번 맥이 AI 자동 답변으로 답하고, 로그에 `답변 (AI 자동 답변)` 으로 표시됩니다.

10. 네트워크 확인: 2번 맥을 게스트 Wi-Fi 로 바꾸고 새 초대 코드로 `join` 을 시도합니다. 같은 네트워크가 아니라는 안내가 나와야 합니다.

## 결과

| 항목 | 결과 | 확인한 날짜 | 확인한 사람 | 메모 |
|---|---|---|---|---|
| 1. 방 열기, 초대 코드에 사내망 IP | 미실시 | | | |
| 2. 다른 맥에서 참여·승인 | 미실시 | | | |
| 6. 두 맥에서 serve 연결 | 미실시 | | | |
| 8–9. Claude Code → Codex 요청, PR 생성, 결과 수신 | 미실시 | | | |
| 9. 질문에 AI 자동 답변 | 미실시 | | | |
| 10. 게스트 Wi-Fi 에서 참여 거부 안내 | 미실시 | | | |
