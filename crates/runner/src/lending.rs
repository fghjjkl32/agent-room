//! Lending limits (spec §7.6): a per-day task count per lending capability, kept in
//! `<agent-room home>/lending-usage.json` as `{"2026-12-18": {"이미지 생성": 3}}` (local dates).

use crate::config::{CapabilityCfg, CapabilityKind};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const USAGE_FILE: &str = "lending-usage.json";

/// Serializes read-modify-write of the usage file within this process.
static USAGE_LOCK: Mutex<()> = Mutex::new(());

/// Whether a capability may take one more task today. Code capabilities have no daily limit.
pub fn can_accept(cfg: &CapabilityCfg, used_today: u32) -> bool {
    cfg.kind != CapabilityKind::Lending || used_today < cfg.daily_limit
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Lent task counts by local date and capability name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LendingUsage {
    pub days: BTreeMap<String, BTreeMap<String, u32>>,
}

fn path(home: &Path) -> PathBuf {
    home.join(USAGE_FILE)
}

impl LendingUsage {
    /// Missing or unreadable file → empty.
    pub fn load(home: &Path) -> LendingUsage {
        let days = std::fs::read(path(home)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        LendingUsage { days }
    }

    pub fn used_today(&self, capability: &str) -> u32 {
        self.days.get(&today()).and_then(|d| d.get(capability)).copied().unwrap_or(0)
    }

    /// Takes one slot for today if the limit allows it, persisting the new count. Returns
    /// whether the slot was taken.
    pub fn try_take(home: &Path, cfg: &CapabilityCfg) -> std::io::Result<bool> {
        let _guard = USAGE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut usage = LendingUsage::load(home);
        if !can_accept(cfg, usage.used_today(&cfg.name)) {
            return Ok(false);
        }
        *usage.days.entry(today()).or_default().entry(cfg.name.clone()).or_default() += 1;
        usage.save(home)?;
        Ok(true)
    }

    /// Gives back a slot taken for a task that was then not claimed.
    pub fn give_back(home: &Path, capability: &str) -> std::io::Result<()> {
        let _guard = USAGE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut usage = LendingUsage::load(home);
        if let Some(n) = usage.days.get_mut(&today()).and_then(|d| d.get_mut(capability)) {
            *n = n.saturating_sub(1);
            usage.save(home)?;
        }
        Ok(())
    }

    fn save(&self, home: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(home)?;
        let tmp = home.join(format!("{USAGE_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.days).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, path(home))
    }
}
