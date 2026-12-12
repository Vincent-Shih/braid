//! Linked hosting accounts (GitHub now, GitLab later): sign in with the provider's device flow,
//! keep the tokens in the system keychain, list the repositories an account can see, and hand
//! git a short-lived credential for HTTPS clones, fetches and pushes.
//!
//! Network access goes through the system `curl` (present on macOS, Windows 10+ and nearly every
//! Linux) so Braid does not need its own TLS stack. Secrets never appear on a command line: curl
//! reads its configuration, including the Authorization header, from stdin, and git receives the
//! credential through environment variables, so nothing is written to `.git/config`.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Result};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Provider {
    GitHub,
}

impl Provider {
    pub const ALL: [Provider; 1] = [Provider::GitHub];

    pub fn id(self) -> &'static str {
        match self {
            Provider::GitHub => "github",
        }
    }

    pub fn from_id(id: &str) -> Option<Provider> {
        Provider::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Provider::GitHub => "GitHub",
        }
    }

    pub fn host(self) -> &'static str {
        match self {
            Provider::GitHub => "github.com",
        }
    }

    /// Public identifier of Braid's OAuth app. It is not a secret: the device flow needs no
    /// client secret.
    fn client_id(self) -> &'static str {
        match self {
            Provider::GitHub => "Ov23liFe3tybmxceGg2b",
        }
    }

    fn device_code_url(self) -> &'static str {
        "https://github.com/login/device/code"
    }

    fn token_url(self) -> &'static str {
        "https://github.com/login/oauth/access_token"
    }

    fn api(self) -> &'static str {
        "https://api.github.com"
    }

    /// `private`: also read private repositories (GitHub offers no read-only scope for them).
    pub fn scope(self, private: bool) -> &'static str {
        if private { "repo read:org" } else { "public_repo" }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct Account {
    pub provider: Provider,
    pub login: String,
}

impl Account {
    fn key(&self) -> String {
        format!("{}:{}", self.provider.id(), self.login)
    }

    pub fn label(&self) -> String {
        format!("{} @{}", self.provider.name(), self.login)
    }
}

// ---------------------------------------------------------------- account list on disk

fn accounts_file() -> Option<std::path::PathBuf> {
    crate::remote::config_dir().map(|d| d.join("accounts"))
}

fn parse_accounts(text: &str) -> Vec<Account> {
    let mut out: Vec<Account> = Vec::new();
    for line in text.lines() {
        let mut it = line.split('\t');
        if let (Some(p), Some(login)) = (it.next().and_then(Provider::from_id), it.next()) {
            let a = Account { provider: p, login: login.trim().to_string() };
            if !a.login.is_empty() && !out.contains(&a) {
                out.push(a);
            }
        }
    }
    out
}

pub fn list() -> Vec<Account> {
    accounts_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| parse_accounts(&t)).unwrap_or_default()
}

fn save_list(list: &[Account]) {
    if let Some(f) = accounts_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text: String = list.iter().map(|a| format!("{}\t{}\n", a.provider.id(), a.login)).collect();
        let _ = std::fs::write(f, text);
    }
}

fn add_account(a: &Account) {
    let mut l = list();
    if !l.contains(a) {
        l.push(a.clone());
        save_list(&l);
    }
}

/// Forget the account: its tokens leave the keychain and its saved repositories are dropped.
/// (The token itself stays valid at the provider until revoked in the provider's settings.)
pub fn sign_out(a: &Account) {
    vault::delete(&a.key());
    let l: Vec<Account> = list().into_iter().filter(|x| x != a).collect();
    save_list(&l);
    CACHE.lock().unwrap().remove(a);
}

// ---------------------------------------------------------------- token storage

mod vault {
    //! Secrets go to the system keychain (macOS Keychain, Windows Credential Manager, Linux
    //! Secret Service through `secret-tool`). If that is unavailable they are kept in memory for
    //! this run only, and the caller is told.

    use super::*;

    const SERVICE: &str = "Braid";
    static SESSION: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

    pub fn set(key: &str, secret: &str) -> Result<()> {
        SESSION.lock().unwrap().insert(key.to_string(), secret.to_string());
        persist(key, secret)
    }

    pub fn get(key: &str) -> Option<String> {
        if let Some(s) = SESSION.lock().unwrap().get(key) {
            return Some(s.clone());
        }
        let s = load(key)?;
        SESSION.lock().unwrap().insert(key.to_string(), s.clone());
        Some(s)
    }

    pub fn delete(key: &str) {
        SESSION.lock().unwrap().remove(key);
        erase(key);
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn persist(key: &str, secret: &str) -> Result<()> {
        keyring::Entry::new(SERVICE, key)
            .and_then(|e| e.set_password(secret))
            .map_err(|e| anyhow!("could not save to the system keychain: {e}"))
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn load(key: &str) -> Option<String> {
        keyring::Entry::new(SERVICE, key).ok()?.get_password().ok()
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn erase(key: &str) {
        if let Ok(e) = keyring::Entry::new(SERVICE, key) {
            let _ = e.delete_credential();
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn persist(key: &str, secret: &str) -> Result<()> {
        let mut child = Command::new("secret-tool")
            .args(["store", "--label", "Braid", "service", SERVICE, "account", key])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| anyhow!("no system keychain found (install libsecret-tools to remember sign-ins)"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(secret.as_bytes());
        }
        if child.wait()?.success() {
            Ok(())
        } else {
            bail!("could not save to the system keychain")
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn load(key: &str) -> Option<String> {
        let out = Command::new("secret-tool")
            .args(["lookup", "service", SERVICE, "account", key])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let s = String::from_utf8(out.stdout).ok()?;
        (out.status.success() && !s.is_empty()).then_some(s)
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn erase(key: &str) {
        let _ = Command::new("secret-tool")
            .args(["clear", "service", SERVICE, "account", key])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Tokens {
    access: String,
    refresh: Option<String>,
    expires_at: Option<u64>,
}

impl Tokens {
    fn to_json(&self) -> String {
        serde_json::json!({ "access": self.access, "refresh": self.refresh, "expires_at": self.expires_at }).to_string()
    }

    fn from_json(s: &str) -> Option<Tokens> {
        let v: Value = serde_json::from_str(s).ok()?;
        Some(Tokens {
            access: v["access"].as_str()?.to_string(),
            refresh: v["refresh"].as_str().map(str::to_string),
            expires_at: v["expires_at"].as_u64(),
        })
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn load_tokens(a: &Account) -> Option<Tokens> {
    vault::get(&a.key()).and_then(|s| Tokens::from_json(&s))
}

fn store_tokens(a: &Account, t: &Tokens) -> Result<()> {
    vault::set(&a.key(), &t.to_json())
}

/// A currently valid access token, refreshed first when it is about to expire.
pub fn access_token(a: &Account) -> Result<String> {
    let t = load_tokens(a).ok_or_else(|| anyhow!("{} is signed out. Sign in again.", a.label()))?;
    let stale = t.expires_at.is_some_and(|e| e <= now() + 60);
    if !stale {
        return Ok(t.access);
    }
    let Some(refresh) = t.refresh.clone() else {
        bail!("The sign-in for {} has expired. Sign in again.", a.label());
    };
    let p = a.provider;
    let res = http(
        "POST",
        p.token_url(),
        &[("Accept", "application/json".into())],
        &[("client_id", p.client_id()), ("grant_type", "refresh_token"), ("refresh_token", &refresh)],
    )?;
    match parse_token_reply(&res.body) {
        TokenReply::Granted(n) => {
            let _ = store_tokens(a, &n);
            Ok(n.access)
        }
        _ => bail!("The sign-in for {} has expired. Sign in again.", a.label()),
    }
}

// ---------------------------------------------------------------- HTTP through curl

pub struct Response {
    pub status: u16,
    pub body: String,
}

fn cfg_quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' | '\r' => {}
            _ => o.push(c),
        }
    }
    o.push('"');
    o
}

fn http(method: &str, url: &str, headers: &[(&str, String)], form: &[(&str, &str)]) -> Result<Response> {
    let mut cfg = String::from("silent\nshow-error\nmax-time = 30\nwrite-out = \"\\n%{http_code}\"\n");
    cfg.push_str(&format!("url = {}\nrequest = {}\n", cfg_quote(url), cfg_quote(method)));
    cfg.push_str(&format!("header = {}\n", cfg_quote("User-Agent: Braid")));
    for (k, v) in headers {
        cfg.push_str(&format!("header = {}\n", cfg_quote(&format!("{k}: {v}"))));
    }
    for (k, v) in form {
        cfg.push_str(&format!("data-urlencode = {}\n", cfg_quote(&format!("{k}={v}"))));
    }
    let bin = std::env::var("BRAID_CURL").unwrap_or_else(|_| "curl".into());
    let mut cmd = Command::new(bin);
    cmd.args(["--config", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|_| anyhow!("curl was not found. Install curl to use account sign-in."))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(cfg.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() && text.is_empty() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("{}", if e.is_empty() { "network request failed".to_string() } else { e });
    }
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
    Ok(Response { status: code.trim().parse().unwrap_or(0), body: body.to_string() })
}

fn bearer(token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", format!("Bearer {token}")),
        ("Accept", "application/vnd.github+json".into()),
        ("X-GitHub-Api-Version", "2022-11-28".into()),
    ]
}

// ---------------------------------------------------------------- device flow

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
    pub expires_in: u64,
}

fn parse_device_code(body: &str) -> Result<DeviceCode> {
    let v: Value = serde_json::from_str(body).map_err(|_| anyhow!("unexpected reply from the sign-in server"))?;
    if let Some(e) = v["error"].as_str() {
        if e == "device_flow_disabled" {
            bail!("Device sign-in is turned off for Braid's GitHub app.");
        }
        bail!("{}", v["error_description"].as_str().unwrap_or(e));
    }
    Ok(DeviceCode {
        device_code: v["device_code"].as_str().ok_or_else(|| anyhow!("missing device code"))?.to_string(),
        user_code: v["user_code"].as_str().ok_or_else(|| anyhow!("missing user code"))?.to_string(),
        verification_uri: v["verification_uri"].as_str().unwrap_or("https://github.com/login/device").to_string(),
        interval: v["interval"].as_u64().unwrap_or(5).max(1),
        expires_in: v["expires_in"].as_u64().unwrap_or(900),
    })
}

pub fn start_device_flow(p: Provider, private: bool) -> Result<DeviceCode> {
    let res = http(
        "POST",
        p.device_code_url(),
        &[("Accept", "application/json".into())],
        &[("client_id", p.client_id()), ("scope", p.scope(private))],
    )?;
    parse_device_code(&res.body)
}

#[derive(Debug, PartialEq)]
enum TokenReply {
    Granted(Tokens),
    Pending,
    SlowDown(u64),
    Failed(String),
}

fn parse_token_reply(body: &str) -> TokenReply {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return TokenReply::Failed("unexpected reply from the sign-in server".into());
    };
    if let Some(access) = v["access_token"].as_str() {
        return TokenReply::Granted(Tokens {
            access: access.to_string(),
            refresh: v["refresh_token"].as_str().map(str::to_string),
            expires_at: v["expires_in"].as_u64().map(|s| now() + s),
        });
    }
    match v["error"].as_str().unwrap_or("") {
        "authorization_pending" => TokenReply::Pending,
        "slow_down" => TokenReply::SlowDown(v["interval"].as_u64().unwrap_or(10)),
        "expired_token" => TokenReply::Failed("The code expired. Start the sign-in again.".into()),
        "access_denied" => TokenReply::Failed("Sign-in was cancelled on the website.".into()),
        other => TokenReply::Failed(v["error_description"].as_str().unwrap_or(other).to_string()),
    }
}

static LOGIN_SEQ: AtomicU64 = AtomicU64::new(0);

/// Starting a new sign-in, or calling this, makes any sign-in still polling give up.
pub fn cancel_sign_in() -> u64 {
    LOGIN_SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Marks a new sign-in attempt and returns its id for `finish_device_flow`.
pub fn begin_sign_in() -> u64 {
    cancel_sign_in()
}

/// Waits (blocking) until the user approves the code, then saves the tokens and the account.
/// Returns the account and a warning if the keychain could not be used.
pub fn finish_device_flow(p: Provider, code: &DeviceCode, attempt: u64) -> Result<(Account, Option<String>)> {
    let deadline = now() + code.expires_in;
    let mut interval = code.interval;
    loop {
        for _ in 0..interval * 2 {
            if LOGIN_SEQ.load(Ordering::SeqCst) != attempt {
                bail!("cancelled");
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        if now() > deadline {
            bail!("The code expired. Start the sign-in again.");
        }
        let res = http(
            "POST",
            p.token_url(),
            &[("Accept", "application/json".into())],
            &[
                ("client_id", p.client_id()),
                ("device_code", &code.device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        );
        let Ok(res) = res else { continue }; // a dropped connection: try again at the next tick
        match parse_token_reply(&res.body) {
            TokenReply::Pending => {}
            TokenReply::SlowDown(i) => interval = i.max(interval + 5),
            TokenReply::Failed(e) => bail!("{e}"),
            TokenReply::Granted(tokens) => {
                let login = fetch_login(p, &tokens.access)?;
                let acct = Account { provider: p, login };
                let warn = store_tokens(&acct, &tokens).err().map(|e| format!("{e}. You will need to sign in again next time."));
                add_account(&acct);
                return Ok((acct, warn));
            }
        }
    }
}

fn fetch_login(p: Provider, token: &str) -> Result<String> {
    let res = http("GET", &format!("{}/user", p.api()), &bearer(token), &[])?;
    if res.status != 200 {
        bail!("could not read the account name (HTTP {})", res.status);
    }
    let v: Value = serde_json::from_str(&res.body)?;
    v["login"].as_str().map(str::to_string).ok_or_else(|| anyhow!("the server did not return an account name"))
}

// ---------------------------------------------------------------- repositories

#[derive(Clone, Debug, PartialEq)]
pub struct RepoEntry {
    pub account: Account,
    pub full_name: String,
    pub https_url: String,
    pub ssh_url: String,
    pub private: bool,
    pub description: String,
    pub pushed: String,
}

fn parse_repos(body: &str, account: &Account) -> Result<Vec<RepoEntry>> {
    let v: Value = serde_json::from_str(body)?;
    let arr = v.as_array().ok_or_else(|| anyhow!("unexpected reply from {}", account.provider.name()))?;
    Ok(arr
        .iter()
        .filter_map(|r| {
            Some(RepoEntry {
                account: account.clone(),
                full_name: r["full_name"].as_str()?.to_string(),
                https_url: r["clone_url"].as_str()?.to_string(),
                ssh_url: r["ssh_url"].as_str().unwrap_or_default().to_string(),
                private: r["private"].as_bool().unwrap_or(false),
                description: r["description"].as_str().unwrap_or_default().to_string(),
                pushed: r["pushed_at"].as_str().or(r["updated_at"].as_str()).unwrap_or_default().to_string(),
            })
        })
        .collect())
}

static CACHE: LazyLock<Mutex<HashMap<Account, Vec<RepoEntry>>>> = LazyLock::new(Default::default);

/// Repositories fetched earlier in this run, so the list can show instantly while it refreshes.
pub fn cached_repos(a: &Account) -> Vec<RepoEntry> {
    CACHE.lock().unwrap().get(a).cloned().unwrap_or_default()
}

/// Every repository the account can read (its own, shared with it, and its organisations'),
/// most recently pushed first. Stops after 1000.
pub fn list_repos(a: &Account) -> Result<Vec<RepoEntry>> {
    let token = access_token(a)?;
    let mut all = Vec::new();
    for page in 1..=10 {
        let url = format!(
            "{}/user/repos?per_page=100&sort=pushed&direction=desc&affiliation=owner,collaborator,organization_member&page={page}",
            a.provider.api()
        );
        let res = http("GET", &url, &bearer(&token), &[])?;
        match res.status {
            200 => {}
            401 => bail!("The sign-in for {} is no longer valid. Sign in again.", a.label()),
            403 => bail!("{} refused the request (rate limit or the organisation blocks Braid).", a.provider.name()),
            s => bail!("{} returned HTTP {s}", a.provider.name()),
        }
        let batch = parse_repos(&res.body, a)?;
        let n = batch.len();
        all.extend(batch);
        if n < 100 {
            break;
        }
    }
    CACHE.lock().unwrap().insert(a.clone(), all.clone());
    Ok(all)
}

// ---------------------------------------------------------------- credentials for git

fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in input.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Environment variables that make git send the account's token to the provider's HTTPS host
/// (and only to that host) for one command. Nothing is stored in the repository.
pub fn git_auth_env(a: &Account) -> Result<Vec<(String, String)>> {
    let token = access_token(a)?;
    let header = format!("Authorization: Basic {}", base64(format!("x-access-token:{token}").as_bytes()));
    Ok(vec![
        ("GIT_CONFIG_COUNT".into(), "1".into()),
        ("GIT_CONFIG_KEY_0".into(), format!("http.https://{}/.extraHeader", a.provider.host())),
        ("GIT_CONFIG_VALUE_0".into(), header),
    ])
}

/// Does this URL belong to the provider (so the account's token may be offered for it)?
pub fn url_matches(p: Provider, url: &str) -> bool {
    url.trim().to_lowercase().starts_with(&format!("https://{}/", p.host()))
}

fn repo_accounts_file() -> Option<std::path::PathBuf> {
    crate::remote::config_dir().map(|d| d.join("repo_accounts"))
}

/// Remember which account a repository was cloned with, so later fetches and pushes use it too.
pub fn remember_repo(path: &Path, a: &Account) {
    let Some(f) = repo_accounts_file() else { return };
    let key = path.to_string_lossy().to_string();
    let mut lines: Vec<String> = std::fs::read_to_string(&f)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.split('\t').next() != Some(key.as_str()))
        .map(str::to_string)
        .collect();
    lines.push(format!("{key}\t{}\t{}", a.provider.id(), a.login));
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, lines.join("\n") + "\n");
}

pub fn account_for_repo(path: &Path) -> Option<Account> {
    let key = path.to_string_lossy().to_string();
    let text = std::fs::read_to_string(repo_accounts_file()?).ok()?;
    text.lines().find_map(|l| {
        let mut it = l.split('\t');
        if it.next()? != key {
            return None;
        }
        let provider = Provider::from_id(it.next()?)?;
        let login = it.next()?.to_string();
        let a = Account { provider, login };
        list().contains(&a).then_some(a)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acct() -> Account {
        Account { provider: Provider::GitHub, login: "octo".into() }
    }

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"x-access-token:abc"), "eC1hY2Nlc3MtdG9rZW46YWJj");
    }

    #[test]
    fn device_code_reply() {
        let ok = r#"{"device_code":"dc","user_code":"ABCD-1234","verification_uri":"https://github.com/login/device","expires_in":899,"interval":5}"#;
        let d = parse_device_code(ok).unwrap();
        assert_eq!((d.user_code.as_str(), d.interval, d.expires_in), ("ABCD-1234", 5, 899));
        let off = r#"{"error":"device_flow_disabled","error_description":"x"}"#;
        assert!(parse_device_code(off).unwrap_err().to_string().contains("turned off"));
        assert!(parse_device_code("<html>").is_err());
    }

    #[test]
    fn token_replies() {
        let granted = parse_token_reply(r#"{"access_token":"t","refresh_token":"r","expires_in":28800}"#);
        match granted {
            TokenReply::Granted(t) => {
                assert_eq!((t.access.as_str(), t.refresh.as_deref()), ("t", Some("r")));
                assert!(t.expires_at.unwrap() > now());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(parse_token_reply(r#"{"error":"authorization_pending"}"#), TokenReply::Pending);
        assert_eq!(parse_token_reply(r#"{"error":"slow_down","interval":10}"#), TokenReply::SlowDown(10));
        assert!(matches!(parse_token_reply(r#"{"error":"expired_token"}"#), TokenReply::Failed(_)));
        assert!(matches!(parse_token_reply(r#"{"error":"access_denied"}"#), TokenReply::Failed(_)));
        assert!(matches!(parse_token_reply("nope"), TokenReply::Failed(_)));
    }

    #[test]
    fn tokens_round_trip() {
        let t = Tokens { access: "a".into(), refresh: Some("r".into()), expires_at: Some(5) };
        assert_eq!(Tokens::from_json(&t.to_json()), Some(t));
        let no_refresh = Tokens { access: "a".into(), refresh: None, expires_at: None };
        assert_eq!(Tokens::from_json(&no_refresh.to_json()), Some(no_refresh));
        assert_eq!(Tokens::from_json("garbage"), None);
    }

    #[test]
    fn repo_list_reply() {
        let body = r#"[{"full_name":"octo/hello","clone_url":"https://github.com/octo/hello.git","ssh_url":"git@github.com:octo/hello.git","private":true,"description":null,"pushed_at":"2026-01-02T00:00:00Z"},
                       {"name":"broken"}]"#;
        let r = parse_repos(body, &acct()).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].full_name, "octo/hello");
        assert!(r[0].private);
        assert_eq!(r[0].description, "");
        assert!(parse_repos(r#"{"message":"Bad credentials"}"#, &acct()).is_err());
    }

    #[test]
    fn account_file_parsing() {
        let l = parse_accounts("github\tocto\ngithub\tocto\nnonsense\tx\ngithub\t\ngithub\tother\n");
        assert_eq!(l.iter().map(|a| a.login.as_str()).collect::<Vec<_>>(), ["octo", "other"]);
    }

    #[test]
    fn config_quoting_keeps_secrets_on_one_line() {
        assert_eq!(cfg_quote("a\"b\\c\nd"), "\"a\\\"b\\\\cd\"");
    }

    #[test]
    fn provider_urls() {
        assert!(url_matches(Provider::GitHub, "https://github.com/a/b.git"));
        assert!(url_matches(Provider::GitHub, "HTTPS://GitHub.com/a/b"));
        assert!(!url_matches(Provider::GitHub, "git@github.com:a/b.git"));
        assert!(!url_matches(Provider::GitHub, "https://github.com.evil.example/a/b"));
    }
}
