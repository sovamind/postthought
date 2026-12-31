//! OAuth sign-in in the system browser (authorization code with PKCE).
//! The program never sees a password. Refresh tokens go to the system keychain.
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

#[derive(Clone, Debug)]
pub struct OAuthApp {
    pub auth_url: String,
    pub token_url: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub scopes: String,
    /// "localhost" for Microsoft, "127.0.0.1" for Google.
    pub redirect_host: &'static str,
    /// Keychain entry name.
    pub keychain_name: &'static str,
}

pub fn microsoft(client_id: &str, tenant: &str) -> OAuthApp {
    let tenant = if tenant.trim().is_empty() { "common" } else { tenant.trim() };
    let base = format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0");
    OAuthApp {
        auth_url: format!("{base}/authorize"),
        token_url: format!("{base}/token"),
        client_id: client_id.trim().into(),
        client_secret: None,
        scopes: microsoft_scopes(tenant),
        redirect_host: "localhost",
        keychain_name: "microsoft",
    }
}

/// The delegated permissions on the app registration. Personal accounts have no
/// `.Shared` permissions, so a `consumers` sign-in leaves them out.
fn microsoft_scopes(tenant: &str) -> String {
    const GRAPH: [&str; 8] = [
        "User.Read",
        "Mail.ReadWrite",
        "Mail.ReadWrite.Shared",
        "Mail.Send",
        "Mail.Send.Shared",
        "MailboxSettings.ReadWrite",
        "Contacts.ReadWrite",
        "Contacts.ReadWrite.Shared",
    ];
    let graph = GRAPH
        .iter()
        .filter(|s| !(tenant.eq_ignore_ascii_case("consumers") && s.ends_with(".Shared")))
        .map(|s| format!("https://graph.microsoft.com/{s}"));
    ["openid", "offline_access", "email", "profile"].map(String::from).into_iter().chain(graph).collect::<Vec<_>>().join(" ")
}

pub fn google(client_id: &str, client_secret: &str) -> OAuthApp {
    OAuthApp {
        auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
        token_url: "https://oauth2.googleapis.com/token".into(),
        client_id: client_id.trim().into(),
        client_secret: Some(client_secret.trim().into()),
        scopes: "https://www.googleapis.com/auth/gmail.modify".into(),
        redirect_host: "127.0.0.1",
        keychain_name: "google",
    }
}

#[derive(serde::Deserialize)]
struct TokenReply {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
}

struct State {
    access: String,
    expires: Instant,
    refresh: String,
}

/// Shared by all requests; renews the access token when it is close to expiry.
#[derive(Clone)]
pub struct Token {
    app: Option<Arc<OAuthApp>>,
    state: Arc<Mutex<State>>,
}

impl Token {
    /// A token that never renews, for tests.
    pub fn fixed(access: &str) -> Self {
        let state = State {
            access: access.into(),
            expires: Instant::now() + Duration::from_secs(86400 * 365),
            refresh: String::new(),
        };
        Token { app: None, state: Arc::new(Mutex::new(state)) }
    }

    pub async fn get(&self) -> Result<String> {
        let mut s = self.state.lock().await;
        if let Some(app) = &self.app
            && s.expires < Instant::now() + Duration::from_secs(120)
        {
            let reply = request_token(app, &[("grant_type", "refresh_token"), ("refresh_token", &s.refresh)]).await?;
            if let Some(r) = reply.refresh_token {
                keychain::save(app.keychain_name, &r)?;
                s.refresh = r;
            }
            s.access = reply.access_token;
            s.expires = Instant::now() + Duration::from_secs(reply.expires_in.unwrap_or(3600));
        }
        Ok(s.access.clone())
    }

    /// Uses the stored refresh token. `None` when nobody has signed in.
    pub async fn resume(app: OAuthApp) -> Result<Option<Self>> {
        let Some(refresh) = keychain::load(app.keychain_name)? else {
            return Ok(None);
        };
        let state = State { access: String::new(), expires: Instant::now(), refresh };
        let token = Token { app: Some(Arc::new(app)), state: Arc::new(Mutex::new(state)) };
        token.get().await?;
        Ok(Some(token))
    }

    /// Opens the browser and waits up to five minutes for the answer.
    pub async fn sign_in(app: OAuthApp) -> Result<Self> {
        if app.client_id.is_empty() {
            bail!("Enter the app registration's client ID in Settings first.");
        }
        let v4 = TcpListener::bind("127.0.0.1:0").await?;
        let port = v4.local_addr()?.port();
        // "localhost" may resolve to IPv6 first, so listen there too where possible.
        let v6 = TcpListener::bind(("::1", port)).await.ok();
        let redirect = format!("http://{}:{port}", app.redirect_host);
        let verifier = random_text();
        let state = random_text();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let url = url::Url::parse_with_params(
            &app.auth_url,
            &[
                ("client_id", app.client_id.as_str()),
                ("response_type", "code"),
                ("redirect_uri", &redirect),
                ("scope", &app.scopes),
                ("state", &state),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("access_type", "offline"),
                ("prompt", "select_account"),
            ],
        )?;
        let url = if app.keychain_name == "google" {
            // Google returns a refresh token only with consent.
            url.as_str().replace("prompt=select_account", "prompt=consent")
        } else {
            url.to_string()
        };
        open::that(&url).context("could not open the browser")?;
        let (answer, mut browser) = tokio::time::timeout(Duration::from_secs(300), wait_for_code(v4, v6, &state))
            .await
            .context("sign-in timed out")??;
        // The browser is left waiting so that its page can say how sign-in really ended.
        let provider = if app.keychain_name == "google" { "Google" } else { "Microsoft" };
        let cancelled = matches!(&answer, Err(e) if e.to_string().starts_with("sign-in refused: access_denied"));
        let result = match answer {
            Ok(code) => tokio::time::timeout(Duration::from_secs(60), finish(app, &code, &redirect, &verifier))
                .await
                .unwrap_or_else(|_| Err(anyhow!("no answer from {provider} within a minute"))),
            Err(e) => Err(e),
        };
        let page = result_page(provider, cancelled, result.as_ref().err().map(|e| format!("{e:#}")).as_deref());
        respond(&mut browser, "200 OK", &page).await;
        result
    }
}

/// Exchanges the code for tokens and stores the refresh token.
async fn finish(app: OAuthApp, code: &str, redirect: &str, verifier: &str) -> Result<Token> {
    let reply = request_token(
        &app,
        &[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", redirect), ("code_verifier", verifier)],
    )
    .await?;
    let refresh = reply.refresh_token.ok_or_else(|| anyhow!("no refresh token returned"))?;
    keychain::save(app.keychain_name, &refresh)?;
    let state = State {
        access: reply.access_token,
        expires: Instant::now() + Duration::from_secs(reply.expires_in.unwrap_or(3600)),
        refresh,
    };
    Ok(Token { app: Some(Arc::new(app)), state: Arc::new(Mutex::new(state)) })
}

/// The program's icon, built into the page so it needs nothing from outside.
const LOGO: &str = include_str!("../../app/assets/icon.svg");

/// The page the browser shows at the end. `problem` is `None` when sign-in worked.
fn result_page(provider: &str, cancelled: bool, problem: Option<&str>) -> String {
    let (colour, title, advice) = match problem {
        None => ("CanvasText", "You\u{2019}re signed in", "Go back to PostThought to carry on.".to_string()),
        Some(_) if cancelled => (
            "#9a6700",
            "Sign-in was cancelled",
            format!("{provider} did not give PostThought access. To try again, go back to PostThought and sign in."),
        ),
        Some(_) => (
            "#d1242f",
            "Sign-in didn\u{2019}t work",
            "Nothing in your mailbox was changed. Go back to PostThought and try signing in again.".to_string(),
        ),
    };
    let detail = match problem {
        Some(p) if !cancelled => format!("<details open><summary>What went wrong</summary><p>{}</p></details>", escape(p)),
        _ => String::new(),
    };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title} - PostThought</title><style>\
:root{{color-scheme:light dark}}body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;\
font:17px/1.55 system-ui,sans-serif;background:Canvas;color:CanvasText}}main{{max-width:30rem;padding:2rem;text-align:center}}\
.logo svg{{width:5rem;height:5rem}}\
h1{{font-size:1.6rem;margin:1.2rem 0 .4rem;color:{colour}}}details{{margin-top:1.5rem;text-align:left;font-size:.85rem;opacity:.8;overflow-wrap:anywhere}}\
small{{display:block;margin-top:1.5rem;opacity:.65}}</style></head><body><main><div class=\"logo\" aria-hidden=\"true\">{LOGO}</div>\
<h1>{title}</h1><p>{advice}</p>{detail}<small>You can close this tab.</small></main></body></html>"
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Sends one page and closes. A browser that has gone away is not an error.
async fn respond(stream: &mut TcpStream, status: &str, page: &str) {
    let http = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    stream.write_all(http.as_bytes()).await.ok();
    stream.shutdown().await.ok();
}

pub fn sign_out(keychain_name: &str) -> Result<()> {
    keychain::delete(keychain_name)
}

fn random_text() -> String {
    let bytes: [u8; 32] = rand::random();
    URL_SAFE_NO_PAD.encode(bytes)
}

async fn request_token(app: &OAuthApp, extra: &[(&str, &str)]) -> Result<TokenReply> {
    let mut form: Vec<(&str, &str)> = vec![("client_id", &app.client_id)];
    if let Some(s) = &app.client_secret {
        form.push(("client_secret", s));
    }
    form.extend_from_slice(extra);
    crate::init_tls();
    let reply = reqwest::Client::new().post(&app.token_url).form(&form).send().await?;
    let status = reply.status();
    if !status.is_success() {
        let body: serde_json::Value = reply.json().await.unwrap_or_default();
        let why = body["error_description"].as_str().or(body["error"].as_str()).unwrap_or("");
        bail!("sign-in refused ({status}): {why}");
    }
    Ok(reply.json().await?)
}

/// Returns the code from a redirect request line when its state matches.
fn parse_redirect(line: &str, state: &str) -> Option<Result<String>> {
    let target = line.split_whitespace().nth(1)?;
    let url = url::Url::parse(&format!("http://localhost{target}")).ok()?;
    let get = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    if get("state").as_deref() != Some(state) {
        return None;
    }
    if let Some(e) = get("error") {
        let why = get("error_description").map(|d| format!(": {d}")).unwrap_or_default();
        return Some(Err(anyhow!("sign-in refused: {e}{why}")));
    }
    get("code").map(Ok)
}

/// Waits for the redirect. Returns what it said and the connection, still unanswered.
async fn wait_for_code(v4: TcpListener, v6: Option<TcpListener>, state: &str) -> Result<(Result<String>, TcpStream)> {
    loop {
        let (mut stream, _) = match &v6 {
            Some(v6) => tokio::select! { a = v4.accept() => a?, b = v6.accept() => b? },
            None => v4.accept().await?,
        };
        let mut buf = vec![0u8; 16384];
        let mut len = 0;
        // Read the whole request: closing with some of it unread can lose the reply.
        // Browsers also open spare connections that send nothing, so do not wait long.
        while len < buf.len() && !buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
            match tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf[len..])).await {
                Ok(Ok(n)) if n > 0 => len += n,
                _ => break,
            }
        }
        let text = String::from_utf8_lossy(&buf[..len]);
        match parse_redirect(text.lines().next().unwrap_or(""), state) {
            Some(answer) => return Ok((answer, stream)),
            None => respond(&mut stream, "404 Not Found", "Nothing to do here.").await,
        }
    }
}

/// Windows limits one credential to 2560 bytes, which a refresh token can pass,
/// so long values are split across numbered entries.
mod keychain {
    use anyhow::Result;
    use keyring::Entry;
    const SERVICE: &str = "TekSolutions PostThought";
    const PART: usize = 1000;
    const MAX_PARTS: usize = 16;

    fn entry(name: &str, i: usize) -> Result<Entry> {
        Ok(Entry::new(SERVICE, &format!("{name}.{i}"))?)
    }
    pub fn save(name: &str, value: &str) -> Result<()> {
        delete(name)?;
        let chars: Vec<char> = value.chars().collect();
        for (i, part) in chars.chunks(PART).enumerate() {
            entry(name, i)?.set_password(&part.iter().collect::<String>())?;
        }
        Ok(())
    }
    pub fn load(name: &str) -> Result<Option<String>> {
        let mut value = String::new();
        for i in 0..MAX_PARTS {
            match entry(name, i)?.get_password() {
                Ok(p) => value.push_str(&p),
                Err(keyring::Error::NoEntry) => break,
                Err(e) => return Err(e.into()),
            }
        }
        Ok((!value.is_empty()).then_some(value))
    }
    pub fn delete(name: &str) -> Result<()> {
        for i in 0..MAX_PARTS {
            match entry(name, i)?.delete_credential() {
                Ok(()) => {}
                Err(keyring::Error::NoEntry) => break,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn microsoft_scopes_follow_the_account_type() {
        let work = microsoft("id", "");
        assert_eq!(work.scopes.split(' ').count(), 12);
        assert!(work.scopes.contains("/Mail.Send.Shared"));
        let personal = microsoft("id", "consumers");
        assert_eq!(personal.scopes.split(' ').count(), 9);
        assert!(!personal.scopes.contains(".Shared"));
        assert!(personal.scopes.contains("/Mail.Send "));
    }
    #[test]
    fn redirect_needs_matching_state() {
        assert!(parse_redirect("GET /?code=abc&state=wrong HTTP/1.1", "s").is_none());
        assert!(parse_redirect("GET /favicon.ico HTTP/1.1", "s").is_none());
        assert_eq!(parse_redirect("GET /?code=a%2Fb&state=s HTTP/1.1", "s").unwrap().unwrap(), "a/b");
        assert!(parse_redirect("GET /?error=access_denied&state=s HTTP/1.1", "s").unwrap().is_err());
    }
    #[test]
    fn result_page_tells_success_from_failure() {
        let ok = result_page("Microsoft", false, None);
        assert!(ok.contains("re signed in") && ok.contains("<svg "));
        assert!(result_page("Microsoft", true, Some("sign-in refused: access_denied")).contains("was cancelled"));
        let failed = result_page("Google", false, Some("sign-in refused (400): <script>x</script>"));
        assert!(failed.contains("work</h1>") && !failed.contains("re signed in"));
        assert!(failed.contains("&lt;script&gt;") && !failed.contains("<script>"));
    }
    #[tokio::test]
    async fn the_browser_waits_for_the_answer() {
        let v4 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = v4.local_addr().unwrap().port();
        let browser = tokio::spawn(async move {
            let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            c.write_all(b"GET /?code=abc&state=s HTTP/1.1\r\nHost: localhost\r\n\r\n").await.unwrap();
            let mut got = String::new();
            c.read_to_string(&mut got).await.unwrap();
            got
        });
        let (answer, mut stream) = wait_for_code(v4, None, "s").await.unwrap();
        assert_eq!(answer.unwrap(), "abc");
        assert!(!browser.is_finished());
        respond(&mut stream, "200 OK", &result_page("Microsoft", false, None)).await;
        let got = browser.await.unwrap();
        assert!(got.starts_with("HTTP/1.1 200 OK") && got.contains("text/html") && got.ends_with("</html>"));
    }
}
