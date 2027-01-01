#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! The PostThought window. All mail work runs on a second thread.
use anyhow::{Context, Result};
use postthought_core::auth::{self, OAuthApp, Token};
use postthought_core::config::{self, Settings};
use postthought_core::engine::{self, Job, Options, Stats};
use postthought_core::model::Folder;
use postthought_core::plan::{Accounts, Actions};
use postthought_core::provider::{Mailbox, gmail::Gmail, graph::Graph};
use postthought_core::rules::{Account, Draft, FolderBy, Rules, question};
use postthought_core::skill;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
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
                let rules = config::load_rules(&config::sidecar_path(&self.dir))?;
                let (_, session, folders) = self.session.as_mut().context("Sign in first.")?;
                let made = with_mailbox!(session, m => {
                    let n = engine::setup(m, &rules).await?;
                    *folders = m.folders().await?;
                    n
                });
                self.show_folders();
                Ok(format!("{made} sorting folders are in place."))
            }
            Command::Run { folder, options } => {
                let rules = config::load_rules(&config::sidecar_path(&self.dir))?;
                if !rules.setup_complete {
                    anyhow::bail!("Finish the Setup tab first.");
                }
                let accounts = Accounts::from_list(&rules.accounts);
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

/// Keeps the chosen report folder for next time. A damaged settings file is left alone.
fn remember_report_dir(dir: &Path, chosen: &str) {
    if let Ok(mut settings) = Settings::load(dir)
        && settings.report_dir != chosen
    {
        settings.report_dir = chosen.into();
        if let Err(e) = settings.save(dir) {
            eprintln!("could not save the report folder: {e:#}");
        }
    }
}

fn show_settings(ui: &MainWindow, s: &Settings) {
    let gmail = ui.get_provider() == 1;
    ui.set_client_id(if gmail { &s.google_client_id } else { &s.microsoft_client_id }.into());
    ui.set_tenant(s.microsoft_tenant.as_str().into());
    ui.set_client_secret(s.google_client_secret.as_str().into());
}

fn account_text(list: &[Account]) -> String {
    list.iter()
        .map(|a| if a.tag == a.address { a.address.clone() } else { format!("{}={}", a.address, a.tag) })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The interview's answers while it is open.
#[derive(Default)]
struct Interview {
    drafts: Vec<Draft>,
    /// Which ticked category the matching step is on.
    at: usize,
}

impl Interview {
    fn ticked(&self) -> Vec<usize> {
        (0..self.drafts.len())
            .filter(|&i| self.drafts[i].on && !self.drafts[i].name.trim().is_empty())
            .collect()
    }

    fn list(&self, ui: &MainWindow) {
        let list: Vec<Category> = self
            .drafts
            .iter()
            .map(|d| Category { name: d.name.as_str().into(), on: d.on, hint: question(&d.was).into() })
            .collect();
        ui.set_categories(ModelRc::new(VecModel::from(list)));
    }

    /// Shows the current category's words.
    fn show_match(&self, ui: &MainWindow) {
        let ticked = self.ticked();
        let Some(d) = ticked.get(self.at).map(|&i| &self.drafts[i]) else { return };
        ui.set_match_title(format!("{} of {}: {}", self.at + 1, ticked.len(), d.name).into());
        let note = if d.automatic {
            "Filled automatically from the message headers. Leave the boxes empty to keep it that way."
        } else {
            "Any one match puts a message here. Edit anything below."
        };
        ui.set_match_note(note.into());
        ui.set_match_from(d.from.as_str().into());
        ui.set_match_subject(d.subject.as_str().into());
        ui.set_match_lists(d.lists.as_str().into());
    }

    fn keep_match(&mut self, ui: &MainWindow) {
        if let Some(&i) = self.ticked().get(self.at) {
            let d = &mut self.drafts[i];
            d.from = ui.get_match_from().into();
            d.subject = ui.get_match_subject().into();
            d.lists = ui.get_match_lists().into();
        }
    }

    fn step(&mut self, ui: &MainWindow, forward: bool) {
        let step = ui.get_step();
        if step == 2 {
            self.keep_match(ui);
            let next = if forward { Some(self.at + 1) } else { self.at.checked_sub(1) };
            if let Some(n) = next.filter(|&n| n < self.ticked().len()) {
                self.at = n;
                self.show_match(ui);
                return;
            }
        }
        let mut to = if forward { step + 1 } else { step - 1 };
        if to == 2 {
            if self.ticked().is_empty() {
                to = if forward { 3 } else { 1 };
            } else {
                self.at = if forward { 0 } else { self.ticked().len() - 1 };
                self.show_match(ui);
            }
        }
        ui.set_step(to.clamp(0, 4));
    }
}

/// Fills the Setup tab from the saved profile.
fn show_profile(ui: &MainWindow, rules: &Rules, interview: &mut Interview) {
    ui.set_accounts_text(account_text(&rules.accounts).into());
    interview.drafts = rules.drafts();
    interview.at = 0;
    interview.list(ui);
    ui.set_folder_by(match rules.folder_by {
        FolderBy::Year => 0,
        FolderBy::Quarter => 1,
        FolderBy::Month => 2,
    });
    ui.set_file_codes(rules.file_codes);
    ui.set_file_duplicates(rules.file_duplicates);
}

/// Saves the Setup answers to `postthought.json` and returns the profile.
fn save_profile(ui: &MainWindow, path: &Path, interview: &mut Interview) -> Result<Rules> {
    let mut rules = config::load_rules(path)?;
    rules.accounts = Accounts::parse(&ui.get_accounts_text())
        .0
        .into_iter()
        .map(|(address, tag)| Account { address, tag })
        .collect();
    rules.set_drafts(&interview.drafts);
    rules.folder_by = match ui.get_folder_by() {
        0 => FolderBy::Year,
        2 => FolderBy::Month,
        _ => FolderBy::Quarter,
    };
    rules.file_codes = ui.get_file_codes();
    rules.file_duplicates = ui.get_file_duplicates();
    rules.setup_complete = true;
    config::save_rules(path, &rules)?;
    show_profile(ui, &rules, interview);
    Ok(rules)
}

fn main() -> Result<()> {
    let dir = config::data_dir()?;
    config::adopt_old_files(&dir);
    let settings = Settings::load(&dir)?;
    let sidecar = config::sidecar_path(&dir);

    let ui = MainWindow::new()?;
    let interview = Rc::new(RefCell::new(Interview::default()));
    match config::load_rules(&sidecar) {
        Ok(rules) => {
            show_profile(&ui, &rules, &mut interview.borrow_mut());
            // First run opens on the interview.
            ui.set_tab(if rules.setup_complete { 1 } else { 0 });
        }
        Err(e) => ui.set_setup_status(format!("Could not read the settings: {e:#}").into()),
    }
    ui.on_toggle_category({
        let interview = interview.clone();
        move |i, on| {
            if let Some(d) = interview.borrow_mut().drafts.get_mut(i as usize) {
                d.on = on;
            }
        }
    });
    ui.on_rename_category({
        let interview = interview.clone();
        move |i, name| {
            if let Some(d) = interview.borrow_mut().drafts.get_mut(i as usize) {
                d.name = name.into();
            }
        }
    });
    ui.on_add_category({
        let weak = ui.as_weak();
        let interview = interview.clone();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut interview = interview.borrow_mut();
            interview.drafts.insert(0, Draft::new());
            interview.list(&ui);
            ui.set_setup_status("Type the new category's name in the top row.".into());
        }
    });
    let step = {
        let weak = ui.as_weak();
        let interview = interview.clone();
        move |forward: bool| {
            if let Some(ui) = weak.upgrade() {
                ui.set_setup_status(SharedString::new());
                interview.borrow_mut().step(&ui, forward);
            }
        }
    };
    ui.on_next({
        let step = step.clone();
        move || step(true)
    });
    ui.on_back(move || step(false));
    ui.on_skip_matching({
        let weak = ui.as_weak();
        let interview = interview.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                interview.borrow_mut().keep_match(&ui);
                ui.set_step(3);
            }
        }
    });
    ui.on_save_setup({
        let weak = ui.as_weak();
        let interview = interview.clone();
        let sidecar = sidecar.clone();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let text = match save_profile(&ui, &sidecar, &mut interview.borrow_mut()) {
                Ok(_) => format!("Saved to {}", sidecar.display()),
                Err(e) => format!("Could not save: {e:#}"),
            };
            ui.set_setup_status(text.into());
        }
    });
    ui.on_export_skill({
        let weak = ui.as_weak();
        let interview = interview.clone();
        let sidecar = sidecar.clone();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let Some(to) = rfd::FileDialog::new().set_file_name("post-thought.zip").save_file() else { return };
            let done = save_profile(&ui, &sidecar, &mut interview.borrow_mut()).and_then(|r| skill::export(&r, &to));
            let text = match done {
                Ok(()) => format!("Saved {}. In Claude, add it under Customize, Skills.", to.display()),
                Err(e) => format!("Could not export: {e:#}"),
            };
            ui.set_setup_status(text.into());
        }
    });
    show_settings(&ui, &settings);
    let report_dir = if settings.report_dir.is_empty() {
        directories::UserDirs::new()
            .and_then(|u| u.document_dir().map(Path::to_path_buf))
            .unwrap_or_else(|| dir.clone())
            .join("PostThought")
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
            // Saving over a file that could not be read would lose it.
            let settings = match Settings::load(&dir) {
                Ok(s) => settings_from(&ui, s),
                Err(e) => {
                    ui.set_status(format!("Could not read {}: {e:#}", config::settings_path(&dir).display()).into());
                    return;
                }
            };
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
        let dir = dir.clone();
        move |dry_run: bool| {
            let Some(ui) = weak.upgrade() else { return };
            let actions = Actions { sort: ui.get_sort(), tag: ui.get_tag() };
            if !actions.sort && !actions.tag {
                ui.set_status("Check Sort, Tag or both.".into());
                return;
            }
            if ui.get_save_report() {
                remember_report_dir(&dir, ui.get_report_dir().as_str());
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
        let dir = dir.clone();
        move || {
            if let (Some(folder), Some(ui)) = (rfd::FileDialog::new().pick_folder(), weak.upgrade()) {
                let chosen = folder.display().to_string();
                remember_report_dir(&dir, &chosen);
                ui.set_report_dir(chosen.into());
            }
        }
    });
    ui.on_open_settings({
        let weak = ui.as_weak();
        let dir = sidecar.parent().map(Path::to_path_buf).unwrap_or_else(|| dir.clone());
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
