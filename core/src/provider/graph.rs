//! Outlook through Microsoft Graph: folders and categories.
use super::Mailbox;
use crate::auth::Token;
use crate::model::{Change, Folder, Message};
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use futures::stream::{self, StreamExt};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Graph allows 4 requests at once and 10,000 per 10 minutes for each mailbox.
const CONCURRENCY: usize = 4;
const SPACING: Duration = Duration::from_millis(61);
const HEADERS_PROPERTY: &str = "String 0x007D";

pub struct Graph {
    base: String,
    token: Token,
    http: reqwest::Client,
    next_slot: Mutex<Instant>,
    /// Lower-case folder path to id.
    ids: HashMap<String, String>,
}

fn key(path: &[String]) -> String {
    path.join("\u{1}").to_lowercase()
}

impl Graph {
    pub fn new(token: Token) -> Self {
        Self::with_base("https://graph.microsoft.com/v1.0", token)
    }
    pub fn with_base(base: &str, token: Token) -> Self {
        crate::init_tls();
        Graph {
            base: base.trim_end_matches('/').into(),
            token,
            http: reqwest::Client::new(),
            next_slot: Mutex::new(Instant::now()),
            ids: HashMap::new(),
        }
    }

    async fn pace(&self) {
        let mut slot = self.next_slot.lock().await;
        let at = (*slot).max(Instant::now());
        *slot = at + SPACING;
        drop(slot);
        tokio::time::sleep_until(at.into()).await;
    }

    async fn call(&self, method: Method, url: &str, body: Option<&Value>) -> Result<Value> {
        // Never send the token anywhere but the Graph address.
        let url = if url.starts_with('/') {
            format!("{}{url}", self.base)
        } else if url.starts_with(&format!("{}/", self.base)) {
            url.to_string()
        } else {
            bail!("unexpected address in a Graph reply");
        };
        for attempt in 0..6u32 {
            self.pace().await;
            let mut req = self
                .http
                .request(method.clone(), &url)
                .bearer_auth(self.token.get().await?)
                .header("Prefer", "IdType=\"ImmutableId\"")
                .timeout(Duration::from_secs(100));
            if let Some(b) = body {
                req = req.json(b);
            }
            let reply = req.send().await;
            let backoff = Duration::from_secs(1 << attempt);
            let reply = match reply {
                Ok(r) => r,
                // Only a read is safe to repeat when the outcome is unknown.
                Err(_) if method == Method::GET && attempt < 5 => {
                    tokio::time::sleep(backoff).await;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let status = reply.status();
            let throttled = status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE;
            if (throttled || (method == Method::GET && status.is_server_error())) && attempt < 5 {
                let wait = reply
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok()?.parse().ok())
                    .map_or(backoff, Duration::from_secs);
                tokio::time::sleep(wait).await;
                continue;
            }
            let text = reply.text().await?;
            let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if !status.is_success() {
                bail!("Graph {status}: {}", value["error"]["message"].as_str().unwrap_or(""));
            }
            return Ok(value);
        }
        Err(anyhow!("Graph kept asking to wait"))
    }

    async fn all(&self, url: &str) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut next = Some(url.to_string());
        while let Some(u) = next {
            let v = self.call(Method::GET, &u, None).await?;
            out.extend(v["value"].as_array().context("Graph reply had no list")?.iter().cloned());
            next = v["@odata.nextLink"].as_str().map(String::from);
        }
        Ok(out)
    }

    async fn apply_one(&self, change: &Change) -> Result<()> {
        if let Some(tags) = &change.tags {
            let url = format!("/me/messages/{}", change.id);
            self.call(Method::PATCH, &url, Some(&json!({ "categories": tags }))).await?;
        }
        if let Some(path) = &change.move_to {
            let folder = self.ids.get(&key(path)).context("destination folder missing")?;
            let url = format!("/me/messages/{}/move", change.id);
            self.call(Method::POST, &url, Some(&json!({ "destinationId": folder }))).await?;
        }
        Ok(())
    }
}

fn address(v: &Value) -> String {
    v["emailAddress"]["address"].as_str().unwrap_or("").to_string()
}

fn parse_message(v: &Value, folder: &[String]) -> Result<Message> {
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let date = ["receivedDateTime", "sentDateTime"]
        .iter()
        .find_map(|k| DateTime::parse_from_rfc3339(v[*k].as_str()?).ok())
        .map(|d| d.with_timezone(&Utc));
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    Ok(Message {
        id: v["id"].as_str().context("message without an id")?.to_string(),
        message_id: text("internetMessageId"),
        subject: text("subject"),
        from: address(&v["from"]),
        recipients: list("toRecipients").iter().chain(&list("ccRecipients")).map(address).collect(),
        headers: list("singleValueExtendedProperties")
            .first()
            .and_then(|p| p["value"].as_str())
            .unwrap_or("")
            .to_string(),
        tags: list("categories").iter().filter_map(|c| c.as_str().map(String::from)).collect(),
        date,
        is_draft: v["isDraft"].as_bool().unwrap_or(false),
        folder: folder.to_vec(),
    })
}

impl Mailbox for Graph {
    async fn folders(&mut self) -> Result<Vec<Folder>> {
        let mut protected = Vec::new();
        for name in ["deleteditems", "outbox", "drafts", "junkemail"] {
            // Not every mailbox has each of these.
            if let Ok(v) = self.call(Method::GET, &format!("/me/mailFolders/{name}?$select=id"), None).await {
                protected.extend(v["id"].as_str().map(String::from));
            }
        }
        let mut out: Vec<Folder> = Vec::new();
        let mut todo: Vec<(String, Vec<String>, bool)> = vec![("/me/mailFolders?$top=100".into(), vec![], false)];
        while let Some((url, parent, parent_protected)) = todo.pop() {
            for f in self.all(&url).await? {
                let id = f["id"].as_str().context("folder without an id")?.to_string();
                let mut path = parent.clone();
                path.push(f["displayName"].as_str().unwrap_or("").to_string());
                let is_protected = parent_protected
                    || protected.contains(&id)
                    || key(&path) == key(&["Processed".into(), "Duplicates".into()]);
                if f["childFolderCount"].as_u64().unwrap_or(0) > 0 {
                    todo.push((format!("/me/mailFolders/{id}/childFolders?$top=100"), path.clone(), is_protected));
                }
                self.ids.insert(key(&path), id.clone());
                out.push(Folder {
                    id,
                    path,
                    count: f["totalItemCount"].as_u64().unwrap_or(0) as usize,
                    protected: is_protected,
                });
            }
        }
        out.sort_by_key(|f| key(&f.path));
        // The whole mailbox, including Sent. An empty path covers every folder.
        out.insert(0, Folder { id: String::new(), path: vec![], count: 0, protected: false });
        Ok(out)
    }

    async fn scan(&mut self, folder: &Folder, each: &mut dyn FnMut(Vec<Result<Message>>) -> bool) -> Result<()> {
        if folder.id.is_empty() {
            return Ok(());
        }
        let mut next = Some(format!(
            "/me/mailFolders/{}/messages?$top=100&$select=id,subject,from,toRecipients,ccRecipients,categories,\
             receivedDateTime,sentDateTime,internetMessageId,isDraft\
             &$expand=singleValueExtendedProperties($filter=id%20eq%20'{}')",
            folder.id,
            HEADERS_PROPERTY.replace(' ', "%20")
        ));
        while let Some(url) = next {
            let v = self.call(Method::GET, &url, None).await?;
            let page = v["value"].as_array().context("Graph reply had no list")?;
            if !each(page.iter().map(|m| parse_message(m, &folder.path)).collect()) {
                break;
            }
            next = v["@odata.nextLink"].as_str().map(String::from);
        }
        Ok(())
    }

    async fn ensure(&mut self, path: &[String]) -> Result<()> {
        for depth in 1..=path.len() {
            let k = key(&path[..depth]);
            if self.ids.contains_key(&k) {
                continue;
            }
            let url = match depth {
                1 => "/me/mailFolders".to_string(),
                _ => format!("/me/mailFolders/{}/childFolders", self.ids[&key(&path[..depth - 1])]),
            };
            let v = self.call(Method::POST, &url, Some(&json!({ "displayName": path[depth - 1] }))).await?;
            let id = v["id"].as_str().context("new folder has no id")?;
            self.ids.insert(k, id.to_string());
        }
        Ok(())
    }

    async fn apply(&mut self, changes: &[Change]) -> Vec<Result<()>> {
        let this = &*self;
        stream::iter(changes)
            .map(|c| this.apply_one(c))
            .buffered(CONCURRENCY)
            .collect()
            .await
    }
}
