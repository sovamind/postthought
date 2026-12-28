//! Whole runs against stand-in Graph and Gmail servers.
use mailsort_core::auth::Token;
use mailsort_core::config;
use mailsort_core::engine::{Job, Options};
use mailsort_core::model::{Folder, Message};
use mailsort_core::plan::{Accounts, Actions, decide};
use mailsort_core::provider::{Mailbox, gmail::Gmail, graph::Graph};
use mailsort_core::rules::{Custom, Rules, word_list};
use mailsort_core::skill;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn rules() -> Rules {
    Rules::defaults()
}
const BOTH: Actions = Actions { sort: true, tag: true };

async fn on(server: &MockServer, verb: &str, at: &str, body: Value) {
    Mock::given(method(verb))
        .and(path(at))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

fn job<'a>(rules: &'a Rules, accounts: &'a Accounts, dry_run: bool, dir: &std::path::Path) -> Job<'a> {
    Job {
        rules,
        accounts,
        options: Options { actions: BOTH, dry_run, max_changes: 0, report_dir: Some(dir.join("reports")) },
        cancel: Arc::new(AtomicBool::new(false)),
        seen_file: dir.join("seen.json"),
    }
}

async fn run<M: Mailbox>(m: &mut M, source: &str, dry_run: bool, dir: &std::path::Path) -> mailsort_core::engine::Stats {
    let rules = rules();
    let accounts = Accounts::parse("me@example.com\nold@example.com=me@example.com\n");
    let folders = m.folders().await.unwrap();
    let source: Folder = folders.iter().find(|f| f.name() == source).unwrap().clone();
    job(&rules, &accounts, dry_run, dir).run(m, &folders, &source, &mut |_| {}).await.unwrap()
}

fn temp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("mailsort-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn sidecar_saves_loads_and_takes_setup_answers() {
    assert!(rules().rules.len() > 10);
    assert!(Rules::parse(r#"{"tagz": []}"#).is_err());
    let d = temp("cfg");
    let file = d.join("mailsort.json");
    let mut r = config::load_rules(&file).unwrap();
    assert!(!r.setup_complete);
    let keep: Vec<String> = r.categories().into_iter().map(|c| c.0).filter(|c| c != "Travel").collect();
    let custom = Custom { name: "Clients".into(), from: word_list("Acme.example, "), subject: vec![] };
    r.choose(&keep, &[custom]);
    assert!(r.categories().contains(&("Travel".to_string(), false)));
    let custom_at = r.rules.iter().position(|x| x.tags == ["Clients"]).unwrap();
    assert!(custom_at < r.rules.iter().position(|x| x.has_header.is_some()).unwrap());
    config::save_rules(&file, &r).unwrap();
    assert_eq!(config::load_rules(&file).unwrap(), r);
    // Ticking Travel again brings its rule back once.
    let mut keep = keep;
    keep.extend(["Travel".into(), "Clients".into()]);
    r.choose(&keep, &[]);
    assert_eq!(r.rules.iter().filter(|x| x.tags.iter().any(|t| t == "Travel")).count(), 1);
}

#[test]
fn skill_zip_holds_the_skill_and_rules() {
    let d = temp("skill");
    let file = d.join("mail-sort.zip");
    skill::export(&rules(), &file).unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("mail-sort/SKILL.md").unwrap(), &mut text).unwrap();
    assert!(text.starts_with("---\nname: mail-sort\ndescription: "));
    assert!(zip.by_name("mail-sort/mailsort.json").is_ok());
}

#[test]
fn plan_tags_sorts_and_finds_duplicates() {
    let rules = rules();
    let accounts = Accounts::parse("me@example.com\n");
    let mut seen = HashMap::new();
    let mut m = Message {
        id: "1".into(),
        message_id: "<a@b>".into(),
        subject: "Your invoice".into(),
        from: "billing@shop.example".into(),
        headers: "To: Me <me@example.com>\r\nList-Id: x".into(),
        date: "2026-11-05T10:00:00Z".parse().ok(),
        ..Default::default()
    };
    let d = decide(&m, BOTH, &rules, &accounts, &mut seen);
    let c = d.change.unwrap();
    assert_eq!(c.tags.unwrap(), ["me@example.com", "Bills", "Financial", "Mailing Lists"]);
    assert_eq!(c.move_to.unwrap().join("/"), "Processed/2020s/2026/Q4");
    // The same message seen again is not a duplicate of itself.
    assert!(!decide(&m, BOTH, &rules, &accounts, &mut seen).duplicate);
    m.id = "2".into();
    let d = decide(&m, BOTH, &rules, &accounts, &mut seen);
    assert_eq!(d.change.unwrap().move_to.unwrap().join("/"), "Processed/Duplicates");
    // A sign-in code is filed apart; a longer address is not ours.
    m = Message { id: "3".into(), subject: "Your verification code".into(), headers: "to: notme@example.com".into(), ..Default::default() };
    let c = decide(&m, BOTH, &rules, &accounts, &mut seen).change.unwrap();
    assert_eq!(c.tags.unwrap(), ["Account"]);
    assert_eq!(c.move_to.unwrap(), ["Codes"]);
}

async fn graph_server() -> MockServer {
    let s = MockServer::start().await;
    on(&s, "GET", "/me/mailFolders/drafts", json!({"id": "D"})).await;
    on(&s, "GET", "/me/mailFolders", json!({"value": [
        {"id": "I", "displayName": "Inbox", "totalItemCount": 3, "childFolderCount": 0},
        {"id": "D", "displayName": "Drafts", "totalItemCount": 0, "childFolderCount": 0}]})).await;
    let mail = |id: &str, subject: &str, draft: bool| json!({"id": id, "subject": subject,
        "internetMessageId": format!("<{id}>"), "isDraft": draft,
        "from": {"emailAddress": {"address": "a@shop.example"}},
        "receivedDateTime": "2026-03-01T00:00:00Z", "categories": []});
    on(&s, "GET", "/me/mailFolders/I/messages", json!({"value": [mail("m1", "Your invoice", false), mail("m2", "=cmd", false), mail("m3", "x", true)]})).await;
    s
}

#[tokio::test]
async fn outlook_test_run_writes_nothing_and_run_tags_then_moves() {
    let server = graph_server().await;
    let dir = temp("graph");
    let mut g = Graph::with_base(&server.uri(), Token::fixed("t"));
    let s = run(&mut g, "Inbox", true, &dir).await;
    assert_eq!((s.seen, s.drafts, s.moved, s.tagged, s.errors), (3, 1, 2, 1, 0));
    assert!(server.received_requests().await.unwrap().iter().all(|r| r.method.as_str() == "GET"));
    assert!(!dir.join("seen.json").exists());

    for (at, id) in [("/me/mailFolders", "P"), ("/me/mailFolders/P/childFolders", "S"),
        ("/me/mailFolders/S/childFolders", "Y"), ("/me/mailFolders/Y/childFolders", "Q")] {
        on(&server, "POST", at, json!({"id": id})).await;
    }
    for m in ["m1", "m2"] {
        on(&server, "PATCH", &format!("/me/messages/{m}"), json!({})).await;
        on(&server, "POST", &format!("/me/messages/{m}/move"), json!({})).await;
    }
    let s = run(&mut g, "Inbox", false, &dir).await;
    assert_eq!((s.moved, s.tagged, s.errors), (2, 1, 0));
    let writes: Vec<String> = server.received_requests().await.unwrap().iter()
        .filter(|r| r.url.path().starts_with("/me/messages/m1"))
        .map(|r| format!("{} {}", r.method, String::from_utf8_lossy(&r.body))).collect();
    assert_eq!(writes, [r#"PATCH {"categories":["Bills","Financial"]}"#, r#"POST {"destinationId":"Q"}"#]);
    let csv = std::fs::read_dir(dir.join("reports")).unwrap().flatten()
        .filter(|f| f.file_name().to_string_lossy().ends_with("_changes.csv"))
        .map(|f| std::fs::read_to_string(f.path()).unwrap()).collect::<String>();
    assert!(csv.contains("'=cmd"));
}

#[tokio::test]
async fn gmail_labels_and_leaves_inbox() {
    let s = MockServer::start().await;
    on(&s, "GET", "/gmail/v1/users/me/labels", json!({"labels": [{"id": "INBOX", "name": "INBOX"}]})).await;
    on(&s, "GET", "/gmail/v1/users/me/messages", json!({"messages": [{"id": "g1"}]})).await;
    on(&s, "GET", "/gmail/v1/users/me/messages/g1", json!({"id": "g1", "labelIds": ["INBOX"],
        "internalDate": "1772323200000", "payload": {"headers": [
            {"name": "Subject", "value": "Your invoice"}, {"name": "From", "value": "Shop <a@shop.example>"}]}})).await;
    Mock::given(method("POST")).and(path("/gmail/v1/users/me/labels"))
        .respond_with(|r: &wiremock::Request| {
            let name = serde_json::from_slice::<Value>(&r.body).unwrap()["name"].as_str().unwrap().to_string();
            ResponseTemplate::new(200).set_body_json(json!({"id": format!("Label_{name}"), "name": name}))
        })
        .mount(&s).await;
    Mock::given(method("POST")).and(path("/gmail/v1/users/me/messages/batchModify"))
        .respond_with(ResponseTemplate::new(204)).mount(&s).await;
    let dir = temp("gmail");
    let mut g = Gmail::with_base(&format!("{}/", s.uri()), Token::fixed("t")).unwrap();
    let stats = run(&mut g, "INBOX", false, &dir).await;
    assert_eq!((stats.seen, stats.moved, stats.tagged, stats.errors), (1, 1, 1, 0), "{}", std::fs::read_dir(dir.join("reports")).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "log")).map(|f| std::fs::read_to_string(f.path()).unwrap()).collect::<String>());
    let all = s.received_requests().await.unwrap();
    let edit = all.iter().find(|r| r.url.path().ends_with("batchModify")).unwrap();
    let body: Value = serde_json::from_slice(&edit.body).unwrap();
    assert_eq!(body["removeLabelIds"], json!(["INBOX"]));
    assert_eq!(body["addLabelIds"], json!(["Label_Bills", "Label_Financial", "Label_Processed/2020s/2026/Q1"]));
}
