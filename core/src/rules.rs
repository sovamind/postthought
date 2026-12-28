//! Tag rules. Loaded from a JSON file so personal rules stay out of the program.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    pub tags: Vec<String>,
    /// The rule matches when any subject, from or header text is found.
    /// With none of the three given, only the conditions below apply.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subject: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub from: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub header: Vec<String>,
    /// A header that must be present, such as "list-id".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_header: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_from: Vec<String>,
    /// Skip when the message already has any of these tags.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unless_tags: Vec<String>,
    /// Only when no tag other than an address has been given.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub only_without_topic: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub address: String,
    /// The tag to add; an alias uses the main address here.
    pub tag: String,
}

/// Everything the user chose. Saved as `mailsort.json`; holds no secrets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub version: u32,
    /// False until the setup interview is finished.
    pub setup_complete: bool,
    pub accounts: Vec<Account>,
    /// File sign-in codes into `Codes`.
    pub file_codes: bool,
    /// File repeat copies into `Processed/Duplicates`.
    pub file_duplicates: bool,
    /// Subjects that mark a sign-in or reset code.
    pub code_subjects: Vec<String>,
    /// Tags to remove from every message, for retiring old ones.
    pub remove_tags: Vec<String>,
    pub rules: Vec<Rule>,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            version: 1,
            setup_complete: false,
            accounts: vec![],
            file_codes: true,
            file_duplicates: true,
            code_subjects: vec![],
            remove_tags: vec![],
            rules: vec![],
        }
    }
}

pub const DEFAULT_RULES: &str = include_str!("default_mailsort.json");

/// A category typed in during setup.
#[derive(Clone, Debug)]
pub struct Custom {
    pub name: String,
    pub from: Vec<String>,
    pub subject: Vec<String>,
}

/// "a, b" as lower-case words, without blanks.
pub fn word_list(text: &str) -> Vec<String> {
    text.split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect()
}

fn has_tag(list: &[String], tag: &str) -> bool {
    list.iter().any(|t| t.eq_ignore_ascii_case(tag))
}

impl Rules {
    pub fn defaults() -> Self {
        Self::parse(DEFAULT_RULES).expect("built-in rules")
    }

    /// Every category to offer in setup, and whether it is in use now.
    pub fn categories(&self) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = Vec::new();
        let mine = self.rules.iter().map(|r| (r, true));
        let defaults = Self::defaults();
        for (rule, used) in mine.chain(defaults.rules.iter().map(|r| (r, false))) {
            for t in &rule.tags {
                if !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(t)) {
                    out.push((t.clone(), used));
                }
            }
        }
        out
    }

    /// Applies the setup answers. Rules already written by hand are kept
    /// for every category that stays.
    pub fn choose(&mut self, keep: &[String], custom: &[Custom]) {
        let before: Vec<String> = self.categories().into_iter().filter(|c| c.1).map(|c| c.0).collect();
        for r in &mut self.rules {
            r.tags.retain(|t| has_tag(keep, t));
        }
        self.rules.retain(|r| !r.tags.is_empty());

        let mut added = Vec::new();
        for mut r in Self::defaults().rules {
            r.tags.retain(|t| has_tag(keep, t) && !has_tag(&before, t));
            if !r.tags.is_empty() {
                added.push(r);
            }
        }
        for c in custom {
            let name = c.name.trim().replace(',', " ");
            if !name.is_empty() && !(c.from.is_empty() && c.subject.is_empty()) {
                added.push(Rule {
                    tags: vec![name],
                    from: c.from.clone(),
                    subject: c.subject.clone(),
                    ..Default::default()
                });
            }
        }
        // The mailing-list rules look at what came before, so they stay last.
        let at = self.rules.iter().position(|r| r.has_header.is_some()).unwrap_or(self.rules.len());
        self.rules.splice(at..at, added);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tags {
    pub list: Vec<String>,
    pub changed: bool,
}

impl Tags {
    pub fn new(list: &[String]) -> Self {
        Tags { list: list.to_vec(), changed: false }
    }
    pub fn has(&self, tag: &str) -> bool {
        self.list.iter().any(|t| t.eq_ignore_ascii_case(tag))
    }
    pub fn add(&mut self, tag: &str) {
        if !self.has(tag) {
            self.list.push(tag.to_string());
            self.changed = true;
        }
    }
    pub fn remove(&mut self, tag: &str) {
        let before = self.list.len();
        self.list.retain(|t| !t.eq_ignore_ascii_case(tag));
        self.changed |= before != self.list.len();
    }
    pub fn has_topic(&self) -> bool {
        self.list.iter().any(|t| !t.contains('@'))
    }
}

fn any_in(text: &str, words: &[String]) -> bool {
    words.iter().any(|w| !w.is_empty() && text.contains(&w.to_lowercase()))
}

fn has_header(headers: &str, name: &str) -> bool {
    let prefix = format!("{}:", name.trim_end_matches(':').to_lowercase());
    headers.lines().any(|l| l.starts_with(&prefix))
}

impl Rules {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        Ok(serde_json::from_str(text)?)
    }

    /// `subject` must already be lower case.
    pub fn is_code(&self, subject: &str) -> bool {
        any_in(subject, &self.code_subjects)
    }

    /// `subject`, `from` and `headers` must already be lower case.
    pub fn apply(&self, tags: &mut Tags, subject: &str, from: &str, headers: &str) {
        for r in &self.rules {
            let unconditional = r.subject.is_empty() && r.from.is_empty() && r.header.is_empty();
            let text_match = unconditional
                || any_in(subject, &r.subject)
                || any_in(from, &r.from)
                || any_in(headers, &r.header);
            if !text_match
                || r.has_header.as_ref().is_some_and(|h| !has_header(headers, h))
                || any_in(from, &r.not_from)
                || r.unless_tags.iter().any(|t| tags.has(t))
                || (r.only_without_topic && tags.has_topic())
            {
                continue;
            }
            for t in &r.tags {
                tags.add(t);
            }
        }
    }
}
