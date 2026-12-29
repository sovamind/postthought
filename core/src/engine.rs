//! Scan, plan, then apply, with a log and reports.
use crate::model::{Change, Folder};
use crate::plan::{Accounts, Actions, date_folder, decide};
use crate::provider::Mailbox;
use crate::rules::Rules;
use anyhow::{Context, Result};
use chrono::{Datelike, Local};
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug)]
pub struct Options {
    pub actions: Actions,
    /// A test run changes nothing.
    pub dry_run: bool,
    /// Stop after this many changes; 0 for no limit.
    pub max_changes: usize,
    pub report_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub seen: usize,
    pub tagged: usize,
    pub moved: usize,
    pub duplicates: usize,
    pub codes: usize,
    pub drafts: usize,
    pub no_tag: usize,
    pub no_topic: usize,
    pub errors: usize,
    pub cancelled: bool,
    pub dry_run: bool,
    pub stage: String,
}

impl Stats {
    pub fn summary(&self) -> String {
        let head = if self.dry_run { "TEST: nothing was changed" } else { "RUN" };
        let would = if self.dry_run { "Would be " } else { "" };
        format!(
            "{head}{}\n{}: checked {}, drafts left alone {}\n{would}tagged {}, moved {} (duplicates {}, codes {})\n\
             No tag {}, no topic tag {}\nErrors {}",
            if self.cancelled { " (cancelled)" } else { "" },
            self.stage,
            self.seen,
            self.drafts,
            self.tagged,
            self.moved,
            self.duplicates,
            self.codes,
            self.no_tag,
            self.no_topic,
            self.errors
        )
    }
}

struct Reports {
    log: std::fs::File,
    changes: csv::Writer<std::fs::File>,
    untagged: csv::Writer<std::fs::File>,
}

/// Stops a spreadsheet from reading mail text as a formula.
pub fn safe_cell(text: &str) -> String {
    match text.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r') => format!("'{text}"),
        _ => text.to_string(),
    }
}

impl Reports {
    fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let stamp = Local::now().format("%Y-%m-%d_%H%M%S").to_string();
        let file = |name: &str| std::fs::File::create(dir.join(format!("PostThought_{stamp}{name}")));
        let mut changes = csv::Writer::from_writer(file("_changes.csv")?);
        changes.write_record(["Date", "From", "Subject", "Folder", "Move to", "Old tags", "New tags", "Mode"])?;
        let mut untagged = csv::Writer::from_writer(file("_untagged.csv")?);
        untagged.write_record(["Date", "From", "Subject", "Folder", "Tags"])?;
        Ok(Reports { log: file(".log")?, changes, untagged })
    }
    fn log(&mut self, text: &str) {
        let _ = writeln!(self.log, "{}  {text}", Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

/// Which copy of each message is kept, so later copies count as duplicates.
fn load_seen(path: &Path) -> Result<HashMap<String, String>> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(serde_json::from_str(&t).context("seen-messages file is damaged")?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(e.into()),
    }
}

fn save_seen(path: &Path, seen: &HashMap<String, String>) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string(seen)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub struct Job<'a> {
    pub rules: &'a Rules,
    pub accounts: &'a Accounts,
    pub options: Options,
    pub cancel: Arc<AtomicBool>,
    /// File remembering kept copies, one per mailbox.
    pub seen_file: PathBuf,
}

/// The sorting folders that should exist ahead of time: this year and next.
pub fn setup_folders(year: i32, rules: &Rules) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    if rules.file_codes {
        out.push(vec!["Codes".into()]);
    }
    if rules.file_duplicates {
        out.push(vec!["Processed".into(), "Duplicates".into()]);
    }
    for y in [year, year + 1] {
        for month in 1..=12 {
            let path = date_folder(y, month, rules.folder_by);
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

pub async fn setup<M: Mailbox>(mailbox: &mut M, rules: &Rules) -> Result<usize> {
    mailbox.folders().await?;
    let list = setup_folders(Local::now().year(), rules);
    for path in &list {
        mailbox.ensure(path).await?;
    }
    Ok(list.len())
}

impl Job<'_> {
    /// Runs over `source` and, for Outlook, the folders under it.
    pub async fn run<M: Mailbox>(
        &self,
        mailbox: &mut M,
        all_folders: &[Folder],
        source: &Folder,
        progress: &mut (dyn FnMut(&Stats) + Send),
    ) -> Result<Stats> {
        let o = &self.options;
        let mut stats = Stats { dry_run: o.dry_run, stage: "Reading".into(), ..Default::default() };
        let mut reports = o.report_dir.as_deref().map(Reports::open).transpose()?;
        let mut seen = if o.actions.sort { load_seen(&self.seen_file)? } else { HashMap::new() };
        if let Some(r) = &mut reports {
            r.log(&format!(
                "START {} sort={} tag={} source={}",
                if o.dry_run { "TEST" } else { "RUN" },
                o.actions.sort,
                o.actions.tag,
                source.name()
            ));
        }

        let mut folders: Vec<&Folder> = std::iter::once(source)
            .chain(all_folders.iter().filter(|f| {
                !f.protected && f.path.len() > source.path.len() && f.path.starts_with(&source.path)
            }))
            // Gmail labels hold no messages of their children, and ids are empty only for "All mail".
            .collect();
        // Copies already filed are read first, so they are the ones kept.
        folders.sort_by_key(|f| !f.path.first().is_some_and(|p| p.eq_ignore_ascii_case("Processed")));

        // Read everything before changing anything, so that moves cannot upset paging.
        let mut plan: Vec<(Change, bool, bool)> = Vec::new();
        for folder in folders {
            if self.stopped(&plan) {
                break;
            }
            if let Some(r) = &mut reports {
                r.log(&format!("FOLDER {}", folder.name()));
            }
            let name = folder.name();
            let result = mailbox
                .scan(folder, &mut |page| {
                    for message in page {
                        if self.stopped(&plan) {
                            break;
                        }
                        let m = match message {
                            Ok(m) => m,
                            Err(e) => {
                                stats.errors += 1;
                                if let Some(r) = &mut reports {
                                    r.log(&format!("ERROR reading a message in {name}: {e:#}"));
                                }
                                continue;
                            }
                        };
                        stats.seen += 1;
                        if m.is_draft {
                            stats.drafts += 1;
                            continue;
                        }
                        let d = decide(&m, o.actions, self.rules, self.accounts, &mut seen);
                        stats.no_tag += d.no_tag as usize;
                        stats.no_topic += d.no_topic as usize;
                        let date = m.date.map(|d| d.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
                        if let Some(r) = &mut reports {
                            if d.no_topic {
                                let row = [&date, &m.from, &m.subject, &name, &d.tags.join(", ")].map(|c| safe_cell(c));
                                stats.errors += r.untagged.write_record(row).is_err() as usize;
                            }
                            if let Some(c) = &d.change {
                                let row = [
                                    date.clone(),
                                    m.from.clone(),
                                    m.subject.clone(),
                                    name.clone(),
                                    c.move_to.as_ref().map_or("(not moved)".into(), |p| p.join("/")),
                                    c.old_tags.join(", "),
                                    c.tags.as_ref().map_or("(unchanged)".into(), |t| t.join(", ")),
                                    if o.dry_run { "TEST" } else { "RUN" }.to_string(),
                                ]
                                .map(|c| safe_cell(&c));
                                stats.errors += r.changes.write_record(row).is_err() as usize;
                            }
                        }
                        if let Some(change) = d.change {
                            plan.push((change, d.duplicate, d.code));
                        }
                    }
                    progress(&stats);
                    !self.stopped(&plan)
                })
                .await;
            if let Err(e) = result {
                stats.errors += 1;
                if let Some(r) = &mut reports {
                    r.log(&format!("ERROR reading {name}: {e:#}"));
                }
            }
        }

        if o.dry_run {
            for (c, duplicate, code) in &plan {
                count(&mut stats, c, *duplicate, *code);
            }
        } else {
            stats.stage = "Applying".into();
            // Make the destinations once, before any message moves.
            let targets: BTreeSet<Vec<String>> = plan.iter().filter_map(|p| p.0.move_to.clone()).collect();
            for path in targets {
                if self.cancel.load(Ordering::Relaxed) {
                    break;
                }
                if let Err(e) = mailbox.ensure(&path).await {
                    stats.errors += 1;
                    if let Some(r) = &mut reports {
                        r.log(&format!("ERROR creating {}: {e:#}", path.join("/")));
                    }
                }
            }
            for part in plan.chunks(100) {
                if self.cancel.load(Ordering::Relaxed) {
                    break;
                }
                let changes: Vec<Change> = part.iter().map(|p| p.0.clone()).collect();
                let results = mailbox.apply(&changes).await;
                for ((c, duplicate, code), result) in part.iter().zip(results) {
                    match result {
                        Ok(()) => count(&mut stats, c, *duplicate, *code),
                        Err(e) => {
                            stats.errors += 1;
                            if let Some(r) = &mut reports {
                                r.log(&format!("ERROR changing {}: {e:#}", c.id));
                            }
                        }
                    }
                }
                progress(&stats);
            }
            if o.actions.sort {
                save_seen(&self.seen_file, &seen)?;
            }
        }

        stats.cancelled = self.cancel.load(Ordering::Relaxed);
        stats.stage = "Finished".into();
        if let Some(r) = &mut reports {
            r.changes.flush()?;
            r.untagged.flush()?;
            r.log(&format!("FINISHED {}", stats.summary().replace('\n', "  ")));
        }
        progress(&stats);
        Ok(stats)
    }

    fn stopped(&self, plan: &[(Change, bool, bool)]) -> bool {
        self.cancel.load(Ordering::Relaxed)
            || (self.options.max_changes > 0 && plan.len() >= self.options.max_changes)
    }
}

fn count(stats: &mut Stats, c: &Change, duplicate: bool, code: bool) {
    stats.tagged += c.tags.is_some() as usize;
    if c.move_to.is_some() {
        stats.moved += 1;
        stats.duplicates += duplicate as usize;
        stats.codes += (code && !duplicate) as usize;
    }
}
