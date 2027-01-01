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
        let mut settings: Self = match std::fs::read_to_string(settings_path(dir)) {
            Ok(t) => toml::from_str(&t)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        if settings.microsoft_client_id.trim().is_empty() {
            settings.microsoft_client_id = MICROSOFT_CLIENT_ID.into();
        }
        if let Some(user) = directories::UserDirs::new()
            && let Some(documents) = user.document_dir()
            && is_old_default(&settings.report_dir, documents)
        {
            settings.report_dir.clear();
        }
        Ok(settings)
    }
    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::write(settings_path(dir), toml::to_string_pretty(self)?)?;
        Ok(())
    }
}

/// PostThought's own app registration, used unless Settings names another. A desktop
/// app's ID is public; signing in uses PKCE and no secret.
pub const MICROSOFT_CLIENT_ID: &str = "8968a7e4-5fd4-4c5a-b598-1aff525e37e2";

/// Mail Sort's default report folder, carried over in its settings. It counts as unset,
/// so the current default applies. Any other folder is the user's own choice.
fn is_old_default(report_dir: &str, documents: &Path) -> bool {
    Path::new(report_dir) == documents.join("MailSort")
}

pub const SETTINGS: &str = "settings.toml";
pub const SIDECAR: &str = "postthought.json";

/// Where a preference file is read from and saved to: the one beside the program if
/// there is one, else the one in the user's config folder. When neither exists, a new
/// one goes beside the program, or in the config folder where that cannot be written.
fn preference_path(program: Option<&Path>, data: &Path, name: &str) -> PathBuf {
    let beside = program.map(|d| d.join(name));
    let fallback = data.join(name);
    match beside {
        Some(p) if p.exists() => p,
        Some(p) if !fallback.exists() && writable(&p) => p,
        _ => fallback,
    }
}

fn program_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// `postthought.json`: accounts and rules.
pub fn sidecar_path(data: &Path) -> PathBuf {
    preference_path(program_dir().as_deref(), data, SIDECAR)
}

/// `settings.toml`: client IDs, tenant and report folder.
pub fn settings_path(data: &Path) -> PathBuf {
    preference_path(program_dir().as_deref(), data, SETTINGS)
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
    // Never replace a file the user already has.
    if target.exists() {
        return;
    }
    let finished = |p: &Path| p.exists() && load_rules(p).is_ok_and(|r| r.setup_complete);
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

        adopt(&old, &data.join("mailsort.json"), &data, &target);
        assert_eq!(load_rules(&target).unwrap(), mine);
        assert_eq!(Settings::load(&data).unwrap().microsoft_client_id, "abc");

        // Running it again must not touch what is there now.
        save_rules(&target, &rules::Rules::defaults()).unwrap();
        adopt(&old, &data.join("mailsort.json"), &data, &target);
        assert_eq!(load_rules(&target).unwrap(), rules::Rules::defaults());
    }

    #[test]
    fn only_the_old_default_report_folder_is_dropped() {
        let documents = Path::new("home").join("Documents");
        let text = |p: PathBuf| p.display().to_string();
        assert!(is_old_default(&text(documents.join("MailSort")), &documents));
        assert!(!is_old_default(&text(documents.join("PostThought")), &documents));
        assert!(!is_old_default(&text(Path::new("elsewhere").join("MailSort")), &documents));
        assert!(!is_old_default("", &documents));
    }

    #[test]
    fn blank_client_id_means_the_built_in_one() {
        let dir = std::env::temp_dir().join(format!("pt-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Settings::load(&dir).unwrap().microsoft_client_id, MICROSOFT_CLIENT_ID);
        std::fs::write(dir.join("settings.toml"), "microsoft_client_id = \"\"\n").unwrap();
        assert_eq!(Settings::load(&dir).unwrap().microsoft_client_id, MICROSOFT_CLIENT_ID);
        std::fs::write(dir.join("settings.toml"), "microsoft_client_id = \"mine\"\n").unwrap();
        assert_eq!(Settings::load(&dir).unwrap().microsoft_client_id, "mine");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_beside_the_program_wins_and_is_saved_back_there() {
        let root = std::env::temp_dir().join(format!("pt-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (program, data) = (root.join("program"), root.join("data"));
        std::fs::create_dir_all(&program).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        for name in [SETTINGS, SIDECAR] {
            let at = |program: &Path| preference_path(Some(program), &data, name);
            assert_eq!(at(&program), program.join(name), "new files go beside the program");
            std::fs::write(data.join(name), "").unwrap();
            assert_eq!(at(&program), data.join(name), "the only copy is used");
            std::fs::write(program.join(name), "").unwrap();
            assert_eq!(at(&program), program.join(name), "beside wins");
            assert_eq!(at(&root.join("missing")), data.join(name), "unwritable folder");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
