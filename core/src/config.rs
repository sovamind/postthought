//! Files in the user's own config folder. Nothing secret is stored here.
use crate::rules;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub microsoft_client_id: String,
    /// "common", or one tenant id to limit sign-in to it.
    pub microsoft_tenant: String,
    pub google_client_id: String,
    pub google_client_secret: String,
    pub report_dir: String,
}

pub fn data_dir() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("co", "TekSolutions", "MailSort")
        .context("no home folder")?;
    let dir = dirs.config_dir().to_path_buf();
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

impl Settings {
    pub fn load(dir: &Path) -> Result<Self> {
        match std::fs::read_to_string(dir.join("settings.toml")) {
            Ok(t) => Ok(toml::from_str(&t)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::write(dir.join("settings.toml"), toml::to_string_pretty(self)?)?;
        Ok(())
    }
}

pub const SIDECAR: &str = "mailsort.json";

/// `mailsort.json` sits beside the program. Where that folder cannot be
/// written to, it goes in the user's config folder instead.
pub fn sidecar_path(data: &Path) -> PathBuf {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join(SIDECAR)));
    let fallback = data.join(SIDECAR);
    match beside {
        Some(p) if p.exists() => p,
        Some(p) if !fallback.exists() && writable(&p) => p,
        _ => fallback,
    }
}

fn writable(path: &Path) -> bool {
    let probe = path.with_extension("probe");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

pub fn load_rules(path: &Path) -> Result<rules::Rules> {
    match std::fs::read_to_string(path) {
        Ok(t) => rules::Rules::parse(&t).with_context(|| format!("{}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(rules::Rules::defaults()),
        Err(e) => Err(e.into()),
    }
}

/// Writes a new copy and swaps it in, keeping the last one as `.bak`.
pub fn save_rules(path: &Path, rules: &rules::Rules) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(rules)?)?;
    if path.exists() {
        std::fs::copy(path, path.with_extension("bak"))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}
