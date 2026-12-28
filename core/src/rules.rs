//! Tag rules. Loaded from a TOML file so personal rules stay out of the program.
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    pub tags: Vec<String>,
    /// The rule matches when any subject, from or header text is found.
    /// With none of the three given, only the conditions below apply.
    pub subject: Vec<String>,
    pub from: Vec<String>,
    pub header: Vec<String>,
    /// A header that must be present, such as "list-id".
    pub has_header: Option<String>,
    pub not_from: Vec<String>,
    /// Skip when the message already has any of these tags.
    pub unless_tags: Vec<String>,
    /// Only when no tag other than an address has been given.
    pub only_without_topic: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    /// Subjects that mark a sign-in or reset code.
    pub code_subjects: Vec<String>,
    /// Tags to remove from every message, for retiring old ones.
    pub remove_tags: Vec<String>,
    #[serde(rename = "rule")]
    pub rules: Vec<Rule>,
}

pub const DEFAULT_RULES: &str = include_str!("default_rules.toml");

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
        Ok(toml::from_str(text)?)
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
