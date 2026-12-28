use chrono::{DateTime, Utc};

/// One message, as either provider reports it.
#[derive(Clone, Debug, Default)]
pub struct Message {
    pub id: String,
    pub message_id: String,
    pub subject: String,
    pub from: String,
    /// To/Cc addresses, used when the headers hold no recipient line.
    pub recipients: Vec<String>,
    /// Raw internet headers, one "name: value" per line.
    pub headers: String,
    pub tags: Vec<String>,
    pub date: Option<DateTime<Utc>>,
    pub is_draft: bool,
    /// Folder path for Outlook, empty for Gmail.
    pub folder: Vec<String>,
}

/// A folder (Outlook) or label (Gmail) that can be chosen as the source.
#[derive(Clone, Debug)]
pub struct Folder {
    pub id: String,
    pub path: Vec<String>,
    pub count: usize,
    /// Trash, junk, drafts and outbox: left alone unless chosen directly.
    pub protected: bool,
}

impl Folder {
    pub fn name(&self) -> String {
        if self.path.is_empty() {
            return "All mail".into();
        }
        self.path.join("/")
    }
}

/// What to do to one message.
#[derive(Clone, Debug)]
pub struct Change {
    pub id: String,
    /// The full new tag list, when it changes.
    pub tags: Option<Vec<String>>,
    pub old_tags: Vec<String>,
    /// Where it is filed now.
    pub old_folder: Vec<String>,
    pub move_to: Option<Vec<String>>,
}
