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
    let dirs = directories::ProjectDirs::from("co", "TekSolutions", "PostThought")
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

pub const SIDECAR: &str = "postthought.json";

/// `postthought.json` sits beside the program. Where that folder cannot be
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

/// The app was called Mail Sort before 0.4.0. Brings that version's files over.
pub fn adopt_old_files(data: &Path) {
    let Some(old) = directories::ProjectDirs::from("co", "TekSolutions", "MailSort") else {
        return;
    };
    let target = sidecar_path(data);
    let beside = target.with_file_name("mailsort.json");
    adopt(old.config_dir(), &beside, data, &target);
}

fn adopt(old: &Path, beside: &Path, data: &Path, target: &Path) {
    for name in ["settings.toml", "seen-microsoft.json", "seen-google.json"] {
        if !data.join(name).exists() {
            let _ = std::fs::copy(old.join(name), data.join(name));
        }
    }
    // The package ships starting categories; finished answers replace those.
    let finished = |p: &Path| p.exists() && load_rules(p).is_ok_and(|r| r.setup_complete);
    if finished(target) {
        return;
    }
    let found = [beside.to_path_buf(), old.join("mailsort.json")].into_iter().find(|p| finished(p));
    if let Some(rules) = found.and_then(|p| load_rules(&p).ok()) {
        let _ = save_rules(target, &rules);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_setup_from_the_old_name_is_kept() {
        let root = std::env::temp_dir().join(format!("postthought-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, data) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(old.join("settings.toml"), "microsoft_client_id = \"abc\"").unwrap();
        let mut mine = rules::Rules::defaults();
        mine.setup_complete = true;
        mine.remove_tags = vec!["Old".into()];
        save_rules(&old.join("mailsort.json"), &mine).unwrap();
        let target = data.join(SIDECAR);
        save_rules(&target, &rules::Rules::defaults()).unwrap();

        adopt(&old, &data.join("mailsort.json"), &data, &target);
        assert_eq!(load_rules(&target).unwrap(), mine);
        assert_eq!(Settings::load(&data).unwrap().microsoft_client_id, "abc");
    }
}
