//! Files in the user's own config folder. Nothing secret is stored here.
use crate::{plan::Accounts, rules};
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

fn read_or_create(path: &Path, default: &str) -> Result<String> {
    if !path.exists() {
        std::fs::write(path, default)?;
    }
    Ok(std::fs::read_to_string(path)?)
}

const DEFAULT_ACCOUNTS: &str =
    "# One address per line. 'alias=address' tags mail for the alias as the address.\n";

pub fn load_rules(dir: &Path) -> Result<rules::Rules> {
    let text = read_or_create(&dir.join("rules.toml"), rules::DEFAULT_RULES)?;
    rules::Rules::parse(&text).context("rules.toml")
}

pub fn load_accounts(dir: &Path) -> Result<Accounts> {
    Ok(Accounts::parse(&read_or_create(&dir.join("accounts.txt"), DEFAULT_ACCOUNTS)?))
}
