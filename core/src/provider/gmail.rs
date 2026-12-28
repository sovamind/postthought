//! Gmail through the Gmail API: tags and folders are both labels.
use super::Mailbox;
use crate::auth::Token;
use crate::model::{Change, Folder, Message};
use anyhow::{Context, Result, anyhow, bail};
use chrono::DateTime;
use futures::stream::{self, StreamExt};
use google_gmail1::api::{BatchModifyMessagesRequest, Label, Message as ApiMessage};
use google_gmail1::common::{self, GetToken};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use google_gmail1::hyper_util::client::legacy::{Client, connect::HttpConnector};
use google_gmail1::hyper_util::rt::TokioExecutor;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

const SCOPE: &str = "https://www.googleapis.com/auth/gmail.modify";
const CONCURRENCY: usize = 5;
const HEADERS: [&str; 12] = [
    "Subject", "From", "To", "Cc", "Delivered-To", "Resent-From", "X-Forwarded-To",
    "X-Forwarded-For", "Message-ID", "List-Id", "List-Unsubscribe", "Date",
];

#[derive(Clone)]
struct Bearer(Token);

impl GetToken for Bearer {
    fn get_token<'a>(
        &'a self,
        _scopes: &'a [&str],
    ) -> Pin<Box<dyn Future<Output = Result<Option<String>, Box<dyn std::error::Error + Send + Sync>>> + Send + 'a>> {
        Box::pin(async move {
            let t = self.0.get().await.map_err(|e| e.to_string())?;
            Ok(Some(t))
        })
    }
}

pub struct Gmail {
    hub: google_gmail1::Gmail<HttpsConnector<HttpConnector>>,
    /// Label name to id.
    labels: BTreeMap<String, String>,
}

fn retryable(e: &common::Error) -> bool {
    match e {
        common::Error::Failure(r) => matches!(r.status().as_u16(), 429 | 500 | 502 | 503),
        common::Error::BadRequest(v) => {
            let text = v.to_string();
            text.contains("rateLimitExceeded") || text.contains("userRateLimitExceeded") || v["error"]["code"] == 429
        }
        _ => false,
    }
}

/// Runs a request, waiting and repeating while Gmail asks for less speed.
macro_rules! call {
    ($make:expr) => {{
        let mut attempt = 0u32;
        loop {
            match $make.add_scope(SCOPE).doit().await {
                Ok(v) => break Ok(v),
                Err(e) if attempt < 6 && retryable(&e) => {
                    tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                    attempt += 1;
                }
                Err(e) => break Err(anyhow!("Gmail: {e}")),
            }
        }
    }};
}

impl Gmail {
    pub fn new(token: Token) -> Result<Self> {
        Self::with_base("https://gmail.googleapis.com/", token)
    }
    pub fn with_base(base: &str, token: Token) -> Result<Self> {
        crate::init_tls();
        let builder = HttpsConnectorBuilder::new().with_tls_config(tls_config());
        // Plain HTTP is only for the local test server.
        let https = if base.starts_with("http://127.0.0.1") {
            builder.https_or_http().enable_http1().build()
        } else {
            builder.https_only().enable_http1().build()
        };
        let client = Client::builder(TokioExecutor::new()).build(https);
        let mut hub = google_gmail1::Gmail::new(client, Bearer(token));
        hub.base_url(base.to_string());
        hub.root_url(base.to_string());
        Ok(Gmail { hub, labels: BTreeMap::new() })
    }

    async fn load_labels(&mut self) -> Result<Vec<Label>> {
        let (_, list) = call!(self.hub.users().labels_list("me"))?;
        let labels = list.labels.unwrap_or_default();
        self.labels = labels
            .iter()
            .filter_map(|l| Some((l.name.clone()?, l.id.clone()?)))
            .collect();
        Ok(labels)
    }

    fn label_id(&self, name: &str) -> Option<&String> {
        self.labels
            .get(name)
            .or_else(|| self.labels.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, i)| i))
    }

    fn parse(&self, m: ApiMessage) -> Result<Message> {
        let label_ids = m.label_ids.unwrap_or_default();
        let headers = m.payload.and_then(|p| p.headers).unwrap_or_default();
        let value = |name: &str| {
            headers
                .iter()
                .find(|h| h.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name)))
                .and_then(|h| h.value.clone())
                .unwrap_or_default()
        };
        let from = value("From");
        let from = match (from.rfind('<'), from.rfind('>')) {
            (Some(a), Some(b)) if a < b => from[a + 1..b].to_string(),
            _ => from,
        };
        let user_labels = self.labels.iter().filter(|(_, id)| label_ids.contains(id) && id.starts_with("Label_"));
        let (folders, tags): (Vec<&String>, Vec<&String>) = user_labels
            .map(|(n, _)| n)
            .partition(|n| n.as_str() == "Codes" || n.as_str() == "Processed" || n.starts_with("Processed/"));
        Ok(Message {
            id: m.id.context("message without an id")?,
            message_id: value("Message-ID"),
            subject: value("Subject"),
            from,
            recipients: vec![value("To"), value("Cc")],
            headers: headers
                .iter()
                .filter_map(|h| Some(format!("{}: {}", h.name.as_ref()?, h.value.as_ref()?)))
                .collect::<Vec<_>>()
                .join("\n"),
            tags: tags.into_iter().cloned().collect(),
            date: m.internal_date.and_then(DateTime::from_timestamp_millis),
            is_draft: label_ids.iter().any(|l| l == "DRAFT"),
            // The deepest sorting label is where the message is filed now.
            folder: folders
                .into_iter()
                .max_by_key(|n| n.len())
                .map(|n| n.split('/').map(String::from).collect())
                .unwrap_or_default(),
        })
    }

    async fn fetch(&self, id: &str) -> Result<Message> {
        // The builder is consumed by a call, so a retry builds it again.
        let (_, m) = call!({
            let mut r = self.hub.users().messages_get("me", id).format("metadata");
            for h in HEADERS {
                r = r.add_metadata_headers(h);
            }
            r
        })?;
        self.parse(m)
    }

    /// Label ids to add and remove for one change.
    fn label_edit(&self, c: &Change) -> Result<(Vec<String>, Vec<String>)> {
        let id = |name: &str| self.label_id(name).cloned().with_context(|| format!("label {name} missing"));
        let (mut add, mut remove) = (Vec::new(), Vec::new());
        if let Some(tags) = &c.tags {
            for t in tags {
                if !c.old_tags.contains(t) {
                    add.push(id(t)?);
                }
            }
            for t in &c.old_tags {
                if !tags.contains(t) {
                    remove.push(id(t)?);
                }
            }
        }
        if let Some(path) = &c.move_to {
            let target = id(&path.join("/"))?;
            // Leave one sorting label: drop the one it had, and take it out of the inbox.
            if let Some(old) = self.label_id(&c.old_folder.join("/"))
                && *old != target
            {
                remove.push(old.clone());
            }
            remove.push("INBOX".into());
            add.push(target);
        }
        Ok((add, remove))
    }
}

impl Mailbox for Gmail {
    async fn folders(&mut self) -> Result<Vec<Folder>> {
        let labels = self.load_labels().await?;
        let mut out = vec![Folder { id: String::new(), path: vec!["All mail".into()], count: 0, protected: false }];
        for l in labels {
            let (Some(id), Some(name)) = (l.id, l.name) else { continue };
            if id == "INBOX" || id == "SENT" || id.starts_with("Label_") {
                out.push(Folder {
                    id,
                    path: name.split('/').map(String::from).collect(),
                    count: 0,
                    protected: false,
                });
            }
        }
        Ok(out)
    }

    async fn scan(&mut self, folder: &Folder, each: &mut dyn FnMut(Vec<Result<Message>>) -> bool) -> Result<()> {
        // Collect the ids first: relabelling while paging would skip messages.
        let mut ids = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let (_, list) = call!({
                let mut r = self.hub.users().messages_list("me").max_results(500);
                if !folder.id.is_empty() {
                    r = r.add_label_ids(&folder.id);
                }
                if let Some(p) = &page {
                    r = r.page_token(p);
                }
                r
            })?;
            ids.extend(list.messages.unwrap_or_default().into_iter().filter_map(|m| m.id));
            page = list.next_page_token;
            if page.is_none() {
                break;
            }
        }
        for chunk in ids.chunks(100) {
            let this = &*self;
            let messages: Vec<Result<Message>> =
                stream::iter(chunk).map(|id| this.fetch(id)).buffered(CONCURRENCY).collect().await;
            if !each(messages) {
                break;
            }
        }
        Ok(())
    }

    async fn ensure(&mut self, path: &[String]) -> Result<()> {
        // Parents first, so that Gmail shows the labels nested.
        for depth in 1..=path.len() {
            let name = path[..depth].join("/");
            if self.label_id(&name).is_some() {
                continue;
            }
            let label = Label {
                name: Some(name.clone()),
                label_list_visibility: Some("labelShow".into()),
                message_list_visibility: Some("show".into()),
                ..Default::default()
            };
            let (_, made) = call!(self.hub.users().labels_create(label.clone(), "me"))?;
            self.labels.insert(name, made.id.context("new label has no id")?);
        }
        Ok(())
    }

    async fn apply(&mut self, changes: &[Change]) -> Vec<Result<()>> {
        let mut results: Vec<Result<()>> = changes.iter().map(|_| Ok(())).collect();
        // Tags are labels here, so make any that are new.
        let mut wanted: HashMap<String, ()> = HashMap::new();
        for c in changes {
            for t in c.tags.iter().flatten() {
                wanted.insert(t.clone(), ());
            }
        }
        for tag in wanted.keys() {
            // A label Gmail refuses fails only the messages that need it, below.
            let _ = self.ensure(std::slice::from_ref(tag)).await;
        }
        // Messages with the same edit share one request.
        let mut groups: BTreeMap<(Vec<String>, Vec<String>), Vec<usize>> = BTreeMap::new();
        for (i, c) in changes.iter().enumerate() {
            match self.label_edit(c) {
                Ok(edit) => groups.entry(edit).or_default().push(i),
                Err(e) => results[i] = Err(e),
            }
        }
        for ((add, remove), members) in groups {
            for part in members.chunks(1000) {
                let request = BatchModifyMessagesRequest {
                    ids: Some(part.iter().map(|&i| changes[i].id.clone()).collect()),
                    add_label_ids: Some(add.clone()),
                    remove_label_ids: Some(remove.clone()),
                };
                let outcome: Result<()> = async {
                    if add.len() > 100 || remove.len() > 100 {
                        bail!("more than 100 labels in one change");
                    }
                    call!(self.hub.users().messages_batch_modify(request.clone(), "me"))?;
                    Ok(())
                }
                .await;
                if let Err(e) = outcome {
                    for &i in part {
                        results[i] = Err(anyhow!("{e}"));
                    }
                }
            }
        }
        results
    }
}

#[allow(deprecated)]
fn tls_config() -> rustls::ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring supports the default versions")
        .with_root_certificates(roots).with_no_client_auth()
}
