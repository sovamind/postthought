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

/// How finely filed mail is split by date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderBy {
    Year,
    #[default]
    Quarter,
    Month,
}

/// Everything the user chose. Saved as `postthought.json`; holds no secrets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub version: u32,
    /// False until the setup interview is finished.
    pub setup_complete: bool,
    pub accounts: Vec<Account>,
    /// Folders under Processed: by year, quarter or month.
    pub folder_by: FolderBy,
    /// File sign-in codes into `Codes`.
    pub file_codes: bool,
    /// File repeat copies into `Processed/Duplicates`.
    pub file_duplicates: bool,
    /// The category given to sign-in codes; empty for none.
    pub code_tag: String,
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
            folder_by: FolderBy::default(),
            file_codes: true,
            file_duplicates: true,
            code_tag: "Account".into(),
            code_subjects: vec![],
            remove_tags: vec![],
            rules: vec![],
        }
    }
}

pub const DEFAULT_RULES: &str = include_str!("default_postthought.json");

/// One category as the setup interview shows it. Word lists hold one entry per line.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub name: String,
    /// The name it was loaded with, so that renaming follows through.
    pub was: String,
    pub on: bool,
    pub from: String,
    pub subject: String,
    /// Mailing lists, matched against the headers.
    pub lists: String,
    /// Matches on a header alone, with no words needed.
    pub automatic: bool,
    /// Conditions kept from the rule the words came from.
    base: Rule,
    /// Other rules for this category with different conditions, kept as written.
    extra: Vec<Rule>,
}

impl Draft {
    pub fn new() -> Self {
        Draft { on: true, ..Default::default() }
    }
}

/// What each built-in category is for, to ask about it.
pub fn question(name: &str) -> &'static str {
    match name {
        "Action" => "Mail that needs you to do something",
        "Bills" => "Bills and invoices",
        "Records" => "Statements, receipts and tax forms to keep",
        "Orders" => "Purchases and deliveries",
        "Account" => "Changes to your online accounts",
        "Travel" => "Trips and bookings",
        "Alerts" => "Security and payment warnings",
        "Notifications" => "Automatic notices from services",
        "Legal & Government" => "Government and legal mail",
        "Financial" => "Banks, cards and payment services",
        "Job Search" => "Job boards and applications",
        "Newsletters" => "Newsletters",
        "Promotions" => "Sales and offers",
        "Mailing Lists" => "Mail from discussion lists",
        "Feed" => "Other bulk mail with an unsubscribe link",
        _ => "",
    }
}

/// One entry per line. Leading spaces are kept, so " sale" skips "wholesale".
pub fn lines(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in text.lines().map(|l| l.trim_end().to_lowercase()) {
        if !l.trim().is_empty() && !out.contains(&l) {
            out.push(l);
        }
    }
    out
}

fn same_conditions(a: &Rule, b: &Rule) -> bool {
    a.has_header == b.has_header
        && a.not_from == b.not_from
        && a.unless_tags == b.unless_tags
        && a.only_without_topic == b.only_without_topic
}

fn no_words(r: &Rule) -> bool {
    r.from.is_empty() && r.subject.is_empty() && r.header.is_empty()
}

fn drafts_of(rules: &[Rule], on: bool) -> Vec<Draft> {
    let mut out: Vec<Draft> = Vec::new();
    for rule in rules {
        for tag in &rule.tags {
            let mut one = rule.clone();
            one.tags = vec![tag.clone()];
            let Some(d) = out.iter_mut().find(|d| d.name.eq_ignore_ascii_case(tag)) else {
                out.push(Draft { name: tag.clone(), was: tag.clone(), on, base: one, ..Default::default() });
                continue;
            };
            if same_conditions(&d.base, &one) && !no_words(&d.base) && !no_words(&one) {
                for (to, from) in [(&mut d.base.from, one.from), (&mut d.base.subject, one.subject), (&mut d.base.header, one.header)] {
                    for w in from {
                        if !to.contains(&w) {
                            to.push(w);
                        }
                    }
                }
            } else {
                d.extra.push(one);
            }
        }
    }
    for d in &mut out {
        d.from = d.base.from.join("\n");
        d.subject = d.base.subject.join("\n");
        d.lists = d.base.header.join("\n");
        d.automatic = d.base.has_header.is_some() && no_words(&d.base);
    }
    out
}

impl Rules {
    pub fn defaults() -> Self {
        Self::parse(DEFAULT_RULES).expect("built-in rules")
    }

    /// The categories in use, then the built-in ones that are not.
    pub fn drafts(&self) -> Vec<Draft> {
        let mut out = drafts_of(&self.rules, true);
        for d in drafts_of(&Self::defaults().rules, false) {
            if !out.iter().any(|o| o.name.eq_ignore_ascii_case(&d.name)) {
                out.push(d);
            }
        }
        out
    }

    /// Rebuilds the rules from the interview's answers.
    pub fn set_drafts(&mut self, drafts: &[Draft]) {
        let clean = |name: &str| name.trim().replace(',', " ");
        let renamed: Vec<(String, String)> = drafts
            .iter()
            .filter(|d| !d.was.is_empty() && !clean(&d.name).is_empty())
            .map(|d| (d.was.clone(), clean(&d.name)))
            .collect();
        let rename = |tag: &mut String| {
            if let Some((_, new)) = renamed.iter().find(|(old, _)| old.eq_ignore_ascii_case(tag)) {
                *tag = new.clone();
            }
        };

        let mut out = Vec::new();
        for d in drafts.iter().filter(|d| d.on && !clean(&d.name).is_empty()) {
            let mut main = d.base.clone();
            main.tags = vec![clean(&d.name)];
            main.from = lines(&d.from);
            main.subject = lines(&d.subject);
            main.header = lines(&d.lists);
            // A rule with no words and no header test would match every message.
            if !no_words(&main) || d.automatic {
                out.push(main);
            }
            for mut r in d.extra.clone() {
                r.tags = vec![clean(&d.name)];
                out.push(r);
            }
        }
        for r in &mut out {
            r.unless_tags.iter_mut().for_each(&rename);
        }
        rename(&mut self.code_tag);
        // The header rules look at what came before, so they stay last.
        out.sort_by_key(|r| r.has_header.is_some());
        self.rules = out;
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
