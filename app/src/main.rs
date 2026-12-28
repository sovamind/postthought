#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! The Mail Sort window. All mail work runs on a second thread.
use anyhow::{Context, Result};
use mailsort_core::auth::{self, OAuthApp, Token};
use mailsort_core::config::{self, Settings};
use mailsort_core::engine::{self, Job, Options, Stats};
use mailsort_core::model::Folder;
use mailsort_core::plan::Actions;
use mailsort_core::provider::{Mailbox, gmail::Gmail, graph::Graph};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

slint::include_modules!();

#[derive(Clone, Copy, PartialEq)]
enum Provider {
    Outlook,
    Gmail,
}

impl Provider {
    fn from_index(i: i32) -> Self {
        if i == 1 { Provider::Gmail } else { Provider::Outlook }
    }
    fn key(self) -> &'static str {
        if self == Provider::Gmail { "google" } else { "microsoft" }
    }
    fn app(self, s: &Settings) -> OAuthApp {
        match self {
            Provider::Outlook => auth::microsoft(&s.microsoft_client_id, &s.microsoft_tenant),
            Provider::Gmail => auth::google(&s.google_client_id, &s.google_client_secret),
        }
    }
}

enum Command {
    /// `interactive` opens the browser; otherwise only a stored sign-in is used.
    Connect { provider: Provider, settings: Settings, interactive: bool },
    SignOut(Provider),
    SetUp,
    Run { folder: usize, options: Options },
}

#[allow(clippy::large_enum_variant)]
enum Session {
    Outlook(Graph),
    Gmail(Gmail),
}

macro_rules! with_mailbox {
    ($session:expr, $m:ident => $body:expr) => {
        match $session {
            Session::Outlook($m) => $body,
            Session::Gmail($m) => $body,
        }
    };
}

struct Worker {
    dir: PathBuf,
    ui: Weak<MainWindow>,
    cancel: Arc<AtomicBool>,
    session: Option<(Provider, Session, Vec<Folder>)>,
}

impl Worker {
    fn say(&self, text: String) {
        let _ = self.ui.upgrade_in_event_loop(move |ui| ui.set_status(text.into()));
    }

    fn show_folders(&self) {
        let names: Vec<SharedString> = self
            .session
            .iter()
            .flat_map(|s| s.2.iter())
            .map(|f| f.name().into())
            .collect();
        let signed_in = self.session.is_some();
        let _ = self.ui.upgrade_in_event_loop(move |ui| {
            ui.set_folder(0);
            ui.set_folders(ModelRc::new(VecModel::from(names)));
            ui.set_signed_in(signed_in);
        });
    }

    async fn handle(&mut self, command: Command) -> Result<String> {
        match command {
            Command::Connect { provider, settings, interactive } => {
                self.session = None;
                self.show_folders();
                let app = provider.app(&settings);
                if !interactive && app.client_id.is_empty() {
                    return Ok("Enter your app's client ID under Settings, then sign in.".into());
                }
                let token = if interactive {
                    self.say("Finish signing in in your browser.".into());
                    // A new sign-in may be another mailbox, so forget the kept copies.
                    forget_seen(&self.dir, provider)?;
                    Token::sign_in(app).await?
                } else {
                    match Token::resume(app).await? {
                        Some(t) => t,
                        None => return Ok("Choose a provider and sign in.".into()),
                    }
                };
                let mut session = match provider {
                    Provider::Outlook => Session::Outlook(Graph::new(token)),
                    Provider::Gmail => Session::Gmail(Gmail::new(token)?),
                };
                self.say("Reading the folder list.".into());
                let folders = with_mailbox!(&mut session, m => m.folders().await?);
                self.session = Some((provider, session, folders));
                self.show_folders();
                Ok("Signed in. Run Test first to see what would change.".into())
            }
            Command::SignOut(provider) => {
                auth::sign_out(provider.key())?;
                forget_seen(&self.dir, provider)?;
                self.session = None;
                self.show_folders();
                Ok("Signed out.".into())
            }
            Command::SetUp => {
                let (_, session, folders) = self.session.as_mut().context("Sign in first.")?;
                let made = with_mailbox!(session, m => {
                    let n = engine::setup(m).await?;
                    *folders = m.folders().await?;
                    n
                });
                self.show_folders();
                Ok(format!("{made} sorting folders are in place."))
            }
            Command::Run { folder, options } => {
                let rules = config::load_rules(&self.dir)?;
                let accounts = config::load_accounts(&self.dir)?;
                let report = options.report_dir.clone();
                let (provider, session, folders) = self.session.as_mut().context("Sign in first.")?;
                let source = folders.get(folder).context("Choose a folder.")?.clone();
                let job = Job {
                    rules: &rules,
                    accounts: &accounts,
                    options,
                    cancel: self.cancel.clone(),
                    seen_file: seen_file(&self.dir, *provider),
                };
                let ui = self.ui.clone();
                let mut progress = move |s: &Stats| {
                    let text = s.summary();
                    let _ = ui.upgrade_in_event_loop(move |ui| ui.set_status(text.into()));
                };
                let stats = with_mailbox!(session, m => job.run(m, folders, &source, &mut progress).await?);
                let saved = report.map_or(String::new(), |d| format!("\nReports are in {}", d.display()));
                Ok(format!("{}{saved}", stats.summary()))
            }
        }
    }
}

fn seen_file(dir: &Path, p: Provider) -> PathBuf {
    dir.join(format!("seen-{}.json", p.key()))
}

fn forget_seen(dir: &Path, p: Provider) -> Result<()> {
    match std::fs::remove_file(seen_file(dir, p)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Reads the settings fields for the chosen provider into the saved settings.
fn settings_from(ui: &MainWindow, mut s: Settings) -> Settings {
    match Provider::from_index(ui.get_provider()) {
        Provider::Outlook => {
            s.microsoft_client_id = ui.get_client_id().into();
            s.microsoft_tenant = ui.get_tenant().into();
        }
        Provider::Gmail => {
            s.google_client_id = ui.get_client_id().into();
            s.google_client_secret = ui.get_client_secret().into();
        }
    }
    s.report_dir = ui.get_report_dir().into();
    s
}

fn show_settings(ui: &MainWindow, s: &Settings) {
    let gmail = ui.get_provider() == 1;
    ui.set_client_id(if gmail { &s.google_client_id } else { &s.microsoft_client_id }.into());
    ui.set_tenant(s.microsoft_tenant.as_str().into());
    ui.set_client_secret(s.google_client_secret.as_str().into());
}

fn main() -> Result<()> {
    let dir = config::data_dir()?;
    let settings = Settings::load(&dir)?;
    // Write the starting rules and accounts files so they can be edited.
    config::load_rules(&dir).map(drop).unwrap_or_else(|e| eprintln!("{e:#}"));
    config::load_accounts(&dir)?;

    let ui = MainWindow::new()?;
    show_settings(&ui, &settings);
    let report_dir = if settings.report_dir.is_empty() {
        directories::UserDirs::new()
            .and_then(|u| u.document_dir().map(Path::to_path_buf))
            .unwrap_or_else(|| dir.clone())
            .join("MailSort")
            .display()
            .to_string()
    } else {
        settings.report_dir.clone()
    };
    ui.set_report_dir(report_dir.into());

    let cancel = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::channel::<Command>();
    let mut worker = Worker { dir: dir.clone(), ui: ui.as_weak(), cancel: cancel.clone(), session: None };
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("background tasks");
        for command in receive {
            let text = match runtime.block_on(worker.handle(command)) {
                Ok(t) => t,
                Err(e) => format!("Stopped: {e:#}"),
            };
            let _ = worker.ui.upgrade_in_event_loop(move |ui| {
                ui.set_status(text.into());
                ui.set_busy(false);
            });
        }
    });

    // Every command marks the window busy until the worker answers.
    let start = {
        let weak = ui.as_weak();
        let cancel = cancel.clone();
        move |command: Command| {
            if let Some(ui) = weak.upgrade() {
                ui.set_busy(true);
                ui.set_confirming(false);
                cancel.store(false, Ordering::Relaxed);
                let _ = send.send(command);
            }
        }
    };

    let connect = {
        let weak = ui.as_weak();
        let dir = dir.clone();
        let start = start.clone();
        move |interactive: bool| {
            let Some(ui) = weak.upgrade() else { return };
            let settings = settings_from(&ui, Settings::load(&dir).unwrap_or_default());
            if let Err(e) = settings.save(&dir) {
                ui.set_status(format!("Could not save settings: {e:#}").into());
            }
            let provider = Provider::from_index(ui.get_provider());
            start(Command::Connect { provider, settings, interactive });
        }
    };

    ui.on_sign_in({
        let connect = connect.clone();
        move || connect(true)
    });
    ui.on_provider_changed({
        let weak = ui.as_weak();
        let dir = dir.clone();
        let connect = connect.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                show_settings(&ui, &Settings::load(&dir).unwrap_or_default());
                ui.set_signed_in(false);
                connect(false);
            }
        }
    });
    ui.on_sign_out({
        let weak = ui.as_weak();
        let start = start.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                start(Command::SignOut(Provider::from_index(ui.get_provider())));
            }
        }
    });
    ui.on_set_up({
        let start = start.clone();
        move || start(Command::SetUp)
    });
    let run = {
        let weak = ui.as_weak();
        let start = start.clone();
        move |dry_run: bool| {
            let Some(ui) = weak.upgrade() else { return };
            let actions = Actions { sort: ui.get_sort(), tag: ui.get_tag() };
            if !actions.sort && !actions.tag {
                ui.set_status("Check Sort, Tag or both.".into());
                return;
            }
            let report_dir = ui.get_save_report().then(|| PathBuf::from(ui.get_report_dir().as_str()));
            let options = Options { actions, dry_run, max_changes: ui.get_limit().max(0) as usize, report_dir };
            start(Command::Run { folder: ui.get_folder().max(0) as usize, options });
        }
    };
    ui.on_test({
        let run = run.clone();
        move || run(true)
    });
    ui.on_run(move || run(false));
    ui.on_cancel(move || cancel.store(true, Ordering::Relaxed));
    ui.on_browse({
        let weak = ui.as_weak();
        move || {
            if let (Some(folder), Some(ui)) = (rfd::FileDialog::new().pick_folder(), weak.upgrade()) {
                ui.set_report_dir(folder.display().to_string().into());
            }
        }
    });
    ui.on_open_settings({
        let weak = ui.as_weak();
        let dir = dir.clone();
        move || {
            if let Err(e) = open::that(&dir)
                && let Some(ui) = weak.upgrade()
            {
                ui.set_status(format!("Could not open {}: {e}", dir.display()).into());
            }
        }
    });

    connect(false);
    ui.run()?;
    Ok(())
}
