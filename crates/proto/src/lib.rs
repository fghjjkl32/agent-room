//! Shared wire types for Agent Room. Wire JSON uses snake_case; timestamps are unix ms.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtoError {
    BadPrefix,
    BadEncoding,
    BadJson,
}

impl std::fmt::Display for ProtoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ProtoError::BadPrefix => "invite code must start with ar1_",
            ProtoError::BadEncoding => "invite code is not valid base64url",
            ProtoError::BadJson => "invite code payload is not valid",
        })
    }
}

impl std::error::Error for ProtoError {}

macro_rules! id_type {
    ($($name:ident),*) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Fresh ULID-backed id.
            pub fn new() -> Self {
                Self(ulid::Ulid::new().to_string())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(s: String) -> Self {
                Self(s)
            }
        }
    )*};
}

id_type!(RoomId, MemberId, AgentId, TaskId, MessageId, ArtifactId);

/// Autonomy level: A = open PR, B = merge, C = deploy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Autonomy {
    A,
    B,
    C,
}

/// min(owner repo setting, host room max, requester ask); no ask means no extra limit.
pub fn effective_autonomy(owner: Autonomy, room_max: Autonomy, requested: Option<Autonomy>) -> Autonomy {
    let base = owner.min(room_max);
    requested.map_or(base, |r| base.min(r))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Agent(AgentId),
    Capability(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Claimed,
    Done,
    Failed,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MsgKind {
    Request,
    Question,
    Answer,
    Result,
    Failure,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Online,
    Busy,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewTask {
    pub target: Target,
    pub kind: String,
    pub body: String,
    pub autonomy: Option<Autonomy>,
    pub attachments: Vec<ArtifactId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub task_id: TaskId,
    pub from: AgentId,
    pub kind: MsgKind,
    pub body: String,
    pub needs_human: bool,
    /// Unix milliseconds.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub id: AgentId,
    pub member_id: MemberId,
    pub name: String,
    pub runtime: String,
    pub capabilities: Vec<String>,
    pub status: AgentStatus,
}

/// Events pushed to members over the WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    TaskAvailable { task_id: TaskId },
    NewMessage(Message),
    TaskStateChanged { task_id: TaskId, state: TaskState },
    MemberPending { member_id: MemberId, name: String },
    ThreadPaused { task_id: TaskId },
}

mod hex32 {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(64);
        for b in v {
            out.push_str(&format!("{b:02x}"));
        }
        s.serialize_str(&out)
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

const INVITE_PREFIX: &str = "ar1_";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub addr: IpAddr,
    pub port: u16,
    pub secret: String,
    /// SHA-256 of the host certificate; serialized as lowercase hex.
    #[serde(with = "hex32")]
    pub fingerprint: [u8; 32],
    pub room_name: String,
}

impl Invite {
    /// `ar1_` + base64url (no padding) of the JSON form.
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("invite serializes");
        format!("{INVITE_PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }

    pub fn decode(s: &str) -> Result<Invite, ProtoError> {
        let rest = s.trim().strip_prefix(INVITE_PREFIX).ok_or(ProtoError::BadPrefix)?;
        let bytes = URL_SAFE_NO_PAD.decode(rest).map_err(|_| ProtoError::BadEncoding)?;
        serde_json::from_slice(&bytes).map_err(|_| ProtoError::BadJson)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn sample() -> Invite {
        Invite {
            addr: "192.168.0.7".parse::<IpAddr>().unwrap(),
            port: 7878,
            secret: "s3cret".into(),
            fingerprint: [0xab; 32],
            room_name: "개발팀".into(),
        }
    }

    #[test]
    fn invite_roundtrip() {
        let inv = sample();
        let s = inv.encode();
        assert!(s.starts_with("ar1_"));
        assert_eq!(Invite::decode(&s).unwrap(), inv);
    }

    #[test]
    fn invite_rejects_garbage() {
        assert_eq!(Invite::decode("ar1_!!!"), Err(ProtoError::BadEncoding));
        assert_eq!(Invite::decode("xyz"), Err(ProtoError::BadPrefix));
    }

    #[test]
    fn autonomy_takes_minimum() {
        use Autonomy::*;
        assert_eq!(effective_autonomy(C, B, None), B);
        assert_eq!(effective_autonomy(C, C, Some(A)), A);
        assert_eq!(effective_autonomy(A, C, Some(C)), A);
    }
}
