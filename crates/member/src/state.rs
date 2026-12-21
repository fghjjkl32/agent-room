//! What a member keeps on disk: `rooms.json` (no secrets) and tokens behind [`TokenStore`].

use crate::error::MemberError;
use proto::{MemberId, RoomId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Service name used for every keychain entry.
pub const KEYCHAIN_SERVICE: &str = "agent-room";

/// A room this member has joined. Contains no secret: the token lives in a [`TokenStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRoom {
    pub room_id: RoomId,
    pub room_name: String,
    pub addr: IpAddr,
    pub port: u16,
    #[serde(with = "hex32")]
    pub fingerprint: [u8; 32],
    pub member_id: MemberId,
}

pub(crate) mod hex32 {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let s = String::deserialize(d)?;
        if s.len() != 64 || !s.is_ascii() {
            return Err(D::Error::custom("fingerprint must be 64 hex chars"));
        }
        let mut out = [0u8; 32];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(D::Error::custom)?;
        }
        Ok(out)
    }
}

/// Storage root: explicit path, else `AGENT_ROOM_HOME`, else `~/.agent-room`.
pub fn agent_room_home(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    if let Some(p) = std::env::var_os("AGENT_ROOM_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    proto::user_home().join(".agent-room")
}

/// Makes a missing Agent Room home. On Windows it is then limited to its owner and SYSTEM
/// (`icacls`: inheritance off), since it holds the room tokens' file fallback, the MCP token and the
/// host's TLS key. Best effort: returns a Korean warning when that failed, and never blocks
/// startup. An existing home is left as it is; elsewhere nothing is done (files are 0600).
pub fn secure_new_home(home: &Path) -> Option<String> {
    if !cfg!(windows) || home.exists() {
        return None;
    }
    if let Err(e) = std::fs::create_dir_all(home) {
        return Some(format!("[주의] 저장 폴더 {} 를 만들지 못했습니다: {e}", home.display()));
    }
    let user = windows_user_sid().map(|sid| format!("*{sid}")).or_else(|| {
        let name = std::env::var("USERNAME").ok().filter(|v| !v.is_empty())?;
        Some(match std::env::var("USERDOMAIN") {
            Ok(d) if !d.is_empty() => format!("{d}\\{name}"),
            _ => name,
        })
    });
    let ok = user.is_some_and(|u| {
        let mut c = hidden(windows_system_tool("icacls.exe"));
        c.args(icacls_args(home, &u)).stdout(std::process::Stdio::null());
        c.status().is_ok_and(|s| s.success())
    });
    (!ok).then(|| format!("[주의] 저장 폴더 {} 의 접근 권한을 나만 쓰도록 바꾸지 못했습니다. 이 PC 의 다른 사용자가 이 폴더를 읽을 수 있는지 확인해 주세요.", home.display()))
}

/// `icacls <home> /inheritance:r /grant:r <user>:(OI)(CI)F *S-1-5-18:(OI)(CI)F`: only `user`
/// (a `*S-…` SID or `DOMAIN\\name`) and SYSTEM keep access, to the folder and everything in it.
pub fn icacls_args(home: &Path, user: &str) -> Vec<std::ffi::OsString> {
    vec![home.as_os_str().to_owned(), "/inheritance:r".into(), "/grant:r".into(), format!("{user}:(OI)(CI)F").into(), "*S-1-5-18:(OI)(CI)F".into()]
}

/// The current user's SID from `whoami /user /fo csv /nh` (`"pc\\kim","S-1-5-21-…"`).
fn windows_user_sid() -> Option<String> {
    let out = hidden(windows_system_tool("whoami.exe")).args(["/user", "/fo", "csv", "/nh"]).output().ok()?;
    out.status.success().then(|| parse_whoami_sid(&String::from_utf8_lossy(&out.stdout))).flatten()
}

/// A command with no stdin or stderr and, on Windows, no console window (the desktop app has none).
fn hidden(program: PathBuf) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
    c
}

/// `%SystemRoot%\System32\<rel>` (`C:\Windows` when `SystemRoot` is unset or not absolute).
/// Windows tools are run by full path because a bare name is looked up in the app's own folder
/// (and the current folder) before `PATH`.
pub fn windows_system_tool(rel: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(rel)
}

/// The SID in one line of `whoami /user /fo csv /nh` output.
pub fn parse_whoami_sid(csv: &str) -> Option<String> {
    let sid = csv.trim().rsplit(',').next()?.trim().trim_matches('"');
    (sid.starts_with("S-1-") && sid.chars().all(|c| c.is_ascii_digit() || c == '-' || c == 'S')).then(|| sid.to_string())
}

fn rooms_path(home: &Path) -> PathBuf {
    home.join("rooms.json")
}

fn io(e: std::io::Error) -> MemberError {
    MemberError::Store(e.to_string())
}

/// Saved rooms under `home`; a missing file is an empty list.
pub fn load_saved_rooms(home: &Path) -> Result<Vec<SavedRoom>, MemberError> {
    match std::fs::read(rooms_path(home)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| MemberError::Store(format!("rooms.json: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(io(e)),
    }
}

fn write_rooms(home: &Path, rooms: &[SavedRoom]) -> Result<(), MemberError> {
    std::fs::create_dir_all(home).map_err(io)?;
    let tmp = home.join("rooms.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(rooms).map_err(|e| MemberError::Store(e.to_string()))?).map_err(io)?;
    std::fs::rename(&tmp, rooms_path(home)).map_err(io)
}

/// Adds or replaces the record for the same room and member.
pub fn save_room(home: &Path, room: &SavedRoom) -> Result<(), MemberError> {
    let mut rooms = load_saved_rooms(home)?;
    rooms.retain(|r| !(r.room_id == room.room_id && r.member_id == room.member_id));
    rooms.push(room.clone());
    write_rooms(home, &rooms)
}

pub fn forget_room(home: &Path, room_id: &RoomId, member_id: &MemberId) -> Result<(), MemberError> {
    let mut rooms = load_saved_rooms(home)?;
    rooms.retain(|r| !(&r.room_id == room_id && &r.member_id == member_id));
    write_rooms(home, &rooms)
}

/// Where bearer tokens live. Keyed by room and member.
pub trait TokenStore: Send + Sync {
    fn get(&self, room: &RoomId, member: &MemberId) -> Result<Option<String>, MemberError>;
    fn set(&self, room: &RoomId, member: &MemberId, token: &str) -> Result<(), MemberError>;
    fn delete(&self, room: &RoomId, member: &MemberId) -> Result<(), MemberError>;
}

/// OS keychain: service `agent-room`, account `<room_id>:<member_id>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeychainTokenStore;

impl KeychainTokenStore {
    fn entry(room: &RoomId, member: &MemberId) -> Result<keyring::Entry, MemberError> {
        keyring::Entry::new(KEYCHAIN_SERVICE, &format!("{room}:{member}")).map_err(|e| MemberError::Store(e.to_string()))
    }
}

impl TokenStore for KeychainTokenStore {
    fn get(&self, room: &RoomId, member: &MemberId) -> Result<Option<String>, MemberError> {
        match Self::entry(room, member)?.get_password() {
            Ok(t) => Ok(Some(t)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(MemberError::Store(e.to_string())),
        }
    }

    fn set(&self, room: &RoomId, member: &MemberId, token: &str) -> Result<(), MemberError> {
        Self::entry(room, member)?.set_password(token).map_err(|e| MemberError::Store(e.to_string()))
    }

    fn delete(&self, room: &RoomId, member: &MemberId) -> Result<(), MemberError> {
        match Self::entry(room, member)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(MemberError::Store(e.to_string())),
        }
    }
}

/// Tokens in memory only; for tests and short-lived tools.
#[derive(Debug, Default)]
pub struct MemoryTokenStore(Mutex<HashMap<(RoomId, MemberId), String>>);

impl TokenStore for MemoryTokenStore {
    fn get(&self, room: &RoomId, member: &MemberId) -> Result<Option<String>, MemberError> {
        Ok(self.0.lock().unwrap().get(&(room.clone(), member.clone())).cloned())
    }

    fn set(&self, room: &RoomId, member: &MemberId, token: &str) -> Result<(), MemberError> {
        self.0.lock().unwrap().insert((room.clone(), member.clone()), token.to_string());
        Ok(())
    }

    fn delete(&self, room: &RoomId, member: &MemberId) -> Result<(), MemberError> {
        self.0.lock().unwrap().remove(&(room.clone(), member.clone()));
        Ok(())
    }
}

/// One owner-only file per token under `dir`; for machines without a usable keychain.
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    dir: PathBuf,
}

impl FileTokenStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, room: &RoomId, member: &MemberId) -> PathBuf {
        let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect::<String>();
        self.dir.join(format!("{}_{}.token", clean(room.as_str()), clean(member.as_str())))
    }
}

impl TokenStore for FileTokenStore {
    fn get(&self, room: &RoomId, member: &MemberId) -> Result<Option<String>, MemberError> {
        match std::fs::read_to_string(self.path(room, member)) {
            Ok(t) => Ok(Some(t.trim().to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(e)),
        }
    }

    fn set(&self, room: &RoomId, member: &MemberId, token: &str) -> Result<(), MemberError> {
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        let path = self.path(room, member);
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path).map_err(io)?;
            f.write_all(token.as_bytes()).map_err(io)
        }
        #[cfg(not(unix))]
        std::fs::write(path, token).map_err(io)
    }

    fn delete(&self, room: &RoomId, member: &MemberId) -> Result<(), MemberError> {
        match std::fs::remove_file(self.path(room, member)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icacls_keeps_only_the_owner_and_system() {
        let args: Vec<String> = icacls_args(Path::new("home dir"), "*S-1-5-21-1-2-3-1001").iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["home dir", "/inheritance:r", "/grant:r", "*S-1-5-21-1-2-3-1001:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F"]);
    }

    #[test]
    fn whoami_sid_is_parsed() {
        assert_eq!(parse_whoami_sid("\"desktop-1\\kim\",\"S-1-5-21-111-222-333-1001\"\r\n").as_deref(), Some("S-1-5-21-111-222-333-1001"));
        assert_eq!(parse_whoami_sid("ERROR: x"), None);
        assert_eq!(parse_whoami_sid(""), None);
    }

    #[test]
    fn an_existing_home_is_left_alone() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(secure_new_home(d.path()), None);
    }

    fn room() -> SavedRoom {
        SavedRoom {
            room_id: RoomId("r1".into()),
            room_name: "개발팀".into(),
            addr: "192.168.0.7".parse().unwrap(),
            port: 7878,
            fingerprint: [0xab; 32],
            member_id: MemberId("m1".into()),
        }
    }

    #[test]
    fn rooms_file_roundtrips_and_upserts() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_saved_rooms(dir.path()).unwrap().is_empty());
        save_room(dir.path(), &room()).unwrap();
        let mut moved = room();
        moved.port = 9999;
        save_room(dir.path(), &moved).unwrap();
        assert_eq!(load_saved_rooms(dir.path()).unwrap(), vec![moved.clone()]);
        forget_room(dir.path(), &moved.room_id, &moved.member_id).unwrap();
        assert!(load_saved_rooms(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn home_prefers_explicit_path() {
        assert_eq!(agent_room_home(Some(Path::new("/x/y"))), PathBuf::from("/x/y"));
    }

    #[test]
    fn file_token_store_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let s = FileTokenStore::new(dir.path().join("t"));
        let (r, m) = (RoomId("r".into()), MemberId("m".into()));
        assert_eq!(s.get(&r, &m).unwrap(), None);
        s.set(&r, &m, "tok").unwrap();
        assert_eq!(s.get(&r, &m).unwrap().as_deref(), Some("tok"));
        s.delete(&r, &m).unwrap();
        assert_eq!(s.get(&r, &m).unwrap(), None);
    }
}
