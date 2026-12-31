//! Decides what happens to one message. No network or disk here.
use crate::model::{Change, Message};
use crate::rules::{FolderBy, Rules, Tags};
use chrono::{DateTime, Datelike, Local, TimeZone, Utc};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct Actions {
    pub sort: bool,
    pub tag: bool,
}

/// Address to tag, with aliases.
#[derive(Clone, Debug, Default)]
pub struct Accounts(pub Vec<(String, String)>);

impl Accounts {
    pub fn from_list(list: &[crate::rules::Account]) -> Self {
        let lower = |s: &str| s.trim().to_lowercase();
        Accounts(list.iter().map(|a| (lower(&a.address), lower(&a.tag))).collect())
    }
    pub fn parse(text: &str) -> Self {
        let mut list = Vec::new();
        for line in text.lines() {
            let line = line.trim().to_lowercase();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (a, b) = line.split_once('=').unwrap_or((&line, &line));
            list.push((a.trim().to_string(), b.trim().to_string()));
        }
        Accounts(list)
    }
    fn alias(&self, address: &str) -> String {
        self.0
            .iter()
            .find(|(a, _)| a == address)
            .map_or_else(|| address.to_string(), |(_, b)| b.clone())
    }
}

/// True when `address` appears in `text` and is not the tail of a longer one.
fn contains_address(text: &str, address: &str) -> bool {
    text.match_indices(address).any(|(at, _)| {
        !text[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || "._-+".contains(c))
    })
}

fn account_tags(m: &Message, accounts: &Accounts, headers: &str, from: &str, tags: &mut Tags) {
    if let Some((_, tag)) = accounts.0.iter().find(|(a, _)| a == from) {
        tags.add(tag);
    }
    // A folder named after an address decides the account.
    if let Some(name) = m.folder.iter().find(|n| n.contains('@')) {
        tags.add(&accounts.alias(&name.to_lowercase()));
        return;
    }
    let unfolded = headers.replace("\r\n", "\n").replace("\n ", " ").replace("\n\t", " ");
    let mut to: Vec<&str> = unfolded
        .lines()
        .filter(|l| {
            ["to:", "cc:", "delivered-to:", "resent-from:", "x-forwarded-"]
                .iter()
                .any(|p| l.starts_with(p))
        })
        .collect();
    let fallback = m.recipients.join(" ").to_lowercase();
    if to.is_empty() {
        to.push(&fallback);
    }
    let text = to.join(" ");
    if let Some((_, tag)) = accounts.0.iter().find(|(a, _)| contains_address(&text, a)) {
        tags.add(tag);
    }
}

/// `Processed/2020s/2026`, with a quarter or month under it when chosen.
pub fn date_folder(year: i32, month: u32, by: FolderBy) -> Vec<String> {
    let mut path = vec!["Processed".into(), format!("{}0s", year / 10), year.to_string()];
    match by {
        FolderBy::Year => {}
        FolderBy::Quarter => path.push(format!("Q{}", (month - 1) / 3 + 1)),
        FolderBy::Month => path.push(format!("{month:02}")),
    }
    path
}

/// The date folder for mail received at `date`, going by the calendar in `zone`:
/// the evening of December 31 belongs to that year, though UTC may say the next.
pub fn filing_folder<Z: TimeZone>(date: DateTime<Utc>, zone: &Z, by: FolderBy) -> Vec<String> {
    let there = date.with_timezone(zone);
    date_folder(there.year(), there.month(), by)
}

pub fn usable_date(date: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    date.filter(|d| d.year() >= 1971 && d.year() <= now.year() + 1)
}

/// Message-ID header, or date, sender and subject when there is none.
pub fn duplicate_key(m: &Message) -> String {
    if !m.message_id.is_empty() {
        return m.message_id.clone();
    }
    format!(
        "{}|{}|{}",
        m.date.map(|d| d.format("%Y%m%d%H%M%S").to_string()).unwrap_or_default(),
        m.from.to_lowercase(),
        m.subject.to_lowercase()
    )
}

#[derive(Clone, Debug)]
pub struct Decision {
    pub change: Option<Change>,
    pub duplicate: bool,
    pub code: bool,
    pub no_tag: bool,
    pub no_topic: bool,
    pub tags: Vec<String>,
}

/// `seen` maps a duplicate key to the id of the copy that is kept.
pub fn decide(
    m: &Message,
    actions: Actions,
    rules: &Rules,
    accounts: &Accounts,
    seen: &mut HashMap<String, String>,
) -> Decision {
    let subject = m.subject.to_lowercase();
    let from = m.from.to_lowercase();
    let headers = m.headers.to_lowercase();
    let code = rules.is_code(&subject);
    let file_code = code && rules.file_codes;

    let mut tags = Tags::new(&m.tags);
    if actions.tag {
        for t in &rules.remove_tags {
            tags.remove(t);
        }
        account_tags(m, accounts, &headers, &from, &mut tags);
        if code {
            if !rules.code_tag.is_empty() {
                tags.add(&rules.code_tag);
            }
        } else {
            rules.apply(&mut tags, &subject, &from, &headers);
        }
    }

    let mut duplicate = false;
    let mut move_to = None;
    if actions.sort {
        if rules.file_duplicates {
            let kept = seen.entry(duplicate_key(m)).or_insert_with(|| m.id.clone());
            duplicate = *kept != m.id;
        }
        let target = if duplicate {
            Some(vec!["Processed".to_string(), "Duplicates".to_string()])
        } else if file_code {
            Some(vec!["Codes".to_string()])
        } else {
            usable_date(m.date, Utc::now()).map(|d| filing_folder(d, &Local, rules.folder_by))
        };
        move_to = target.filter(|t| *t != m.folder);
    }

    let new_tags = tags.changed.then(|| tags.list.clone());
    let change = (new_tags.is_some() || move_to.is_some()).then(|| Change {
        id: m.id.clone(),
        tags: new_tags,
        old_tags: m.tags.clone(),
        old_folder: m.folder.clone(),
        move_to,
    });
    Decision {
        change,
        duplicate,
        code: file_code,
        no_tag: tags.list.is_empty(),
        no_topic: !tags.has_topic(),
        tags: tags.list,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn mail_is_filed_by_the_local_date() {
        let portland = |hours: i32| FixedOffset::west_opt(hours * 3600).unwrap();
        for (utc, hours, folder) in [
            // the evening of September 30 and of December 31, 2006, in Portland
            ("2006-10-01T02:30:00Z", 7, "Processed/2000s/2006/Q3"),
            ("2007-01-01T04:30:00Z", 8, "Processed/2000s/2006/Q4"),
            // and just after midnight there
            ("2007-01-01T08:00:00Z", 8, "Processed/2000s/2007/Q1"),
        ] {
            let date: DateTime<Utc> = utc.parse().unwrap();
            assert_eq!(filing_folder(date, &portland(hours), FolderBy::Quarter).join("/"), folder, "{utc}");
        }
    }
}
