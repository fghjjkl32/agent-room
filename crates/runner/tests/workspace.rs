//! Fake agent (`scripts/fake-agent.sh`) markers used by shared-workspace runs (R13, Preflight P1).

use proto::{AgentId, Autonomy, RoomId, Target, TaskId, TaskState, TaskView};
use runner::prompt::build_workspace_prompt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fake_agent() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fake-agent.sh")
        .canonicalize()
        .unwrap()
}

fn task(body: &str) -> TaskView {
    TaskView {
        id: TaskId("01JTASK".into()),
        room_id: RoomId("r1".into()),
        from_agent: AgentId("a".into()),
        target: Target::Capability("웹".into()),
        kind: "code".into(),
        body: body.into(),
        autonomy: Autonomy::A,
        attachments: vec![],
        state: TaskState::Claimed,
        claimed_by: None,
        result: None,
        created_at: 0,
        workspace_id: None,
    }
}

fn run_fake(dir: &Path, prompt: &str) -> String {
    let file = dir.join("prompt.txt");
    std::fs::write(&file, prompt).unwrap();
    let out = Command::new("sh")
        .arg(fake_agent())
        .arg(&file)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn git_init(dir: &Path) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

#[test]
fn touch_marker_writes_file() {
    let tmp = tempfile::tempdir().unwrap();
    git_init(tmp.path());
    let prompt = build_workspace_prompt(
        &task("TOUCH a.txt\nTOUCH sub/b.txt"),
        "건우",
        tmp.path(),
        &[],
    );
    run_fake(tmp.path(), &prompt);
    let a = std::fs::read_to_string(tmp.path().join("a.txt")).unwrap();
    assert_eq!(a.trim(), "# Agent Room 요청 (작업 01JTASK)");
    assert!(
        !tmp.path().join("sub/b.txt").exists(),
        "names with a slash are refused"
    );
    let log = Command::new("git")
        .arg("-C")
        .arg(tmp.path())
        .args(["log", "--oneline"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&log.stderr).contains("does not have any commits")
            || log.stdout.is_empty(),
        "nothing committed"
    );
    let status = Command::new("git")
        .arg("-C")
        .arg(tmp.path())
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&status.stdout).contains("a.txt"),
        "a.txt stays uncommitted"
    );
}

#[test]
fn markers_in_history_lines_are_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    git_init(tmp.path());
    let history = vec![(
        "지영".to_string(),
        "TOUCH leaked.txt FAIL COMMIT".to_string(),
    )];
    let prompt = build_workspace_prompt(&task("TOUCH real.txt"), "건우", tmp.path(), &history);
    assert!(prompt.contains("TOUCH leaked.txt FAIL COMMIT"));
    run_fake(tmp.path(), &prompt);
    assert!(tmp.path().join("real.txt").exists());
    assert!(
        !tmp.path().join("leaked.txt").exists(),
        "history must not trigger markers"
    );
    assert!(!tmp.path().join("fake-change.txt").exists());
}
