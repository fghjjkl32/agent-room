//! Member side of Agent Room: pinned-TLS client, network checks, discovery.

pub mod client;
pub mod discover;
pub mod error;
pub mod net;
pub mod state;

pub use client::{pinned_tls_config, EventItem, EventOptions, FatalReason, JoinOptions, Notice, PendingJoin, RoomClient, RoomInfo};
pub use discover::{discover, DiscoveredRoom, SERVICE_TYPE};
pub use error::{MemberError, Result};
pub use net::{local_ifaces, network_notice, same_subnet, IfaceAddr, NetHint};
pub use state::{
    agent_room_home, forget_room, secure_new_home, load_saved_rooms, save_room, FileTokenStore, KeychainTokenStore, MemoryTokenStore, SavedRoom,
    TokenStore, KEYCHAIN_SERVICE, windows_system_tool,
};
