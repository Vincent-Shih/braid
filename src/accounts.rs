//! Linked hosting accounts (GitHub and GitLab, including self-hosted GitLab): sign in with the
//! provider's device flow (or a personal access token for self-hosted servers),
//! keep the tokens in the system keychain, list the repositories an account can see, and hand
//! git a short-lived credential for HTTPS clones, fetches and pushes.
//!
//! Network access goes through the system `curl` (present on macOS, Windows 10+ and nearly every
//! Linux) so Braid does not need its own TLS stack. Secrets never appear on a command line: curl
//! reads its configuration, including the Authorization header, from stdin, and git receives the
//! credential through environment variables, so nothing is written to `.git/config`.

use std::collections::HashMap;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use std::io::Write;
use std::path::Path;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Result};
use serde_json::Value;

use crate::net::http;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Provider {
    GitHub,
    GitLab,
}

/// Public identifier of Braid's GitLab application (gitlab.com). Like GitHub's it is not a secret:
/// the device flow needs no client secret. (Self-hosted servers do not know this application, so
/// they use a personal access token instead.)
const GITLAB_CLIENT_ID: &str = "88ffbd58eb3a6db7e9b35d386a5e5e83fb237e65fc5c4544543f4e79c6cdb290";

impl Provider {
    pub const ALL: [Provider; 2] = [Provider::GitHub, Provider::GitLab];

    pub fn id(self) -> &'static str {
        match self {
            Provider::GitHub => "github",
            Provider::GitLab => "gitlab",
        }
    }

    pub fn from_id(id: &str) -> Option<Provider> {
        Provider::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Provider::GitHub => "GitHub",
            Provider::GitLab => "GitLab",
        }
    }

    /// The hosted service (self-hosted GitLab servers have their own host name).
    pub fn default_host(self) -> &'static str {
        match self {
            Provider::GitHub => "github.com",
            Provider::GitLab => "gitlab.com",
        }
    }

    /// Public identifier of Braid's OAuth app. It is not a secret: the device flow needs no
    /// client secret.
    fn client_id(self) -> &'static str {
        match self {
            Provider::GitHub => "Ov23liFe3tybmxceGg2b",
            Provider::GitLab => GITLAB_CLIENT_ID,
        }
    }

    fn device_code_url(self) -> &'static str {
        match self {
            Provider::GitHub => "https://github.com/login/device/code",
            Provider::GitLab => "https://gitlab.com/oauth/authorize_device",
        }
    }

    fn token_url(self) -> &'static str {
        match self {
            Provider::GitHub => "https://github.com/login/oauth/access_token",
            Provider::GitLab => "https://gitlab.com/oauth/token",
        }
    }

    fn api(self, host: &str) -> String {
        // Development builds can point at a local stand-in server (never compiled into releases).
        #[cfg(debug_assertions)]
        {
            let var = match self {
                Provider::GitHub => "BRAID_GITHUB_API",
                Provider::GitLab => "BRAID_GITLAB_API",
            };
            if let Ok(url) = std::env::var(var) {
                return url;
            }
        }
        match self {
            Provider::GitHub => "https://api.github.com".into(),
            Provider::GitLab => format!("https://{host}/api/v4"),
        }
    }

    /// `private`: also read private repositories (GitHub offers no read-only scope for them).
    pub fn scope(self, private: bool) -> &'static str {
        match self {
            Provider::GitHub => if private { "repo read:org" } else { "public_repo" },
            Provider::GitLab => "read_api read_repository write_repository",
        }
    }

    /// Is signing in through the browser available (it needs Braid's app registered there)?
    pub fn browser_sign_in(self) -> bool {
        !self.client_id().is_empty()
    }

    /// Can the user choose to share only public repositories when signing in?
    pub fn offers_public_only(self) -> bool {
        self == Provider::GitHub
    }

    /// User name git sends together with the token over HTTPS.
    fn git_user(self) -> &'static str {
        match self {
            Provider::GitHub => "x-access-token",
            Provider::GitLab => "oauth2",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct Account {
    pub provider: Provider,
    /// `github.com`, `gitlab.com` or the host name of a self-hosted GitLab server.
    pub host: String,
    pub login: String,
}

impl Account {
    pub fn new(provider: Provider, host: &str, login: &str) -> Account {
        Account { provider, host: host.to_string(), login: login.to_string() }
    }

    fn on_default_host(&self) -> bool {
        self.host == self.provider.default_host()
    }

    /// Name under which the token is kept in the keychain. Accounts on the hosted services keep
    /// the plain `provider:login` form, so sign-ins made by earlier versions still work.
    pub fn key(&self) -> String {
        if self.on_default_host() {
            format!("{}:{}", self.provider.id(), self.login)
        } else {
            format!("{}:{}:{}", self.provider.id(), self.host, self.login)
        }
    }

    pub fn label(&self) -> String {
        if self.on_default_host() {
            format!("{} @{}", self.provider.name(), self.login)
        } else {
            format!("{} @{} ({})", self.provider.name(), self.login, self.host)
        }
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
            let host = it.next().map(str::trim).filter(|h| !h.is_empty()).unwrap_or(p.default_host());
            let a = Account::new(p, host, login.trim());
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
        let text: String = list.iter().map(|a| format!("{}\t{}\t{}\n", a.provider.id(), a.login, a.host)).collect();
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

    /// Development builds can keep secrets out of the real keychain while testing.
    fn memory_only() -> bool {
        cfg!(debug_assertions) && std::env::var_os("BRAID_TEST_TOKEN").is_some()
    }

    pub fn set(key: &str, secret: &str) -> Result<()> {
        SESSION.lock().unwrap().insert(key.to_string(), secret.to_string());
        if memory_only() {
            return Ok(());
        }
        persist(key, secret)
    }

    pub fn get(key: &str) -> Option<String> {
        if let Some(s) = SESSION.lock().unwrap().get(key) {
            return Some(s.clone());
        }
        if memory_only() {
            return None;
        }
        let s = load(key)?;
        SESSION.lock().unwrap().insert(key.to_string(), s.clone());
        Some(s)
    }

    pub fn delete(key: &str) {
        SESSION.lock().unwrap().remove(key);
        if !memory_only() {
            erase(key);
        }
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
    #[cfg(debug_assertions)]
    if let Ok(t) = std::env::var("BRAID_TEST_TOKEN") {
        return Ok(t);
    }
    let t = load_tokens(a).ok_or_else(|| anyhow!("{} is signed out. Sign in again.", a.label()))?;
    let stale = t.expires_at.is_some_and(|e| e <= now() + 60);
    if !stale {
        return Ok(t.access);
    }
    let Some(refresh) = t.refresh.clone() else {
        bail!("The sign-in for {} has expired. Sign in again.", a.label());
    };
    let p = a.provider;
    if p.client_id().is_empty() {
        bail!("The sign-in for {} has expired. Sign in again.", a.label());
    }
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

fn bearer(p: Provider, token: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![("Authorization", format!("Bearer {token}"))];
    match p {
        Provider::GitHub => {
            h.push(("Accept", "application/vnd.github+json".into()));
            h.push(("X-GitHub-Api-Version", "2022-11-28".into()));
        }
        Provider::GitLab => h.push(("Accept", "application/json".into())),
    }
    h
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
            bail!("Device sign-in is turned off for Braid's app.");
        }
        bail!("{}", v["error_description"].as_str().unwrap_or(e));
    }
    Ok(DeviceCode {
        device_code: v["device_code"].as_str().ok_or_else(|| anyhow!("missing device code"))?.to_string(),
        user_code: v["user_code"].as_str().ok_or_else(|| anyhow!("missing user code"))?.to_string(),
        verification_uri: v["verification_uri_complete"]
            .as_str()
            .or(v["verification_uri"].as_str())
            .unwrap_or("https://github.com/login/device")
            .to_string(),
        interval: v["interval"].as_u64().unwrap_or(5).max(1),
        expires_in: v["expires_in"].as_u64().unwrap_or(900),
    })
}

pub fn start_device_flow(p: Provider, private: bool) -> Result<DeviceCode> {
    if p.client_id().is_empty() {
        bail!("Signing in to {} with the browser is not available yet. Add it with an access token instead.", p.name());
    }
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
                let login = fetch_login(p, p.default_host(), &tokens.access)?;
                let acct = Account::new(p, p.default_host(), &login);
                let warn = store_tokens(&acct, &tokens).err().map(|e| format!("{e}. You will need to sign in again next time."));
                add_account(&acct);
                return Ok((acct, warn));
            }
        }
    }
}

fn fetch_login(p: Provider, host: &str, token: &str) -> Result<String> {
    let res = http("GET", &format!("{}/user", p.api(host)), &bearer(p, token), &[])?;
    if res.status == 401 {
        bail!("{} did not accept the token.", p.name());
    }
    if res.status != 200 {
        bail!("could not read the account name (HTTP {})", res.status);
    }
    let v: Value = serde_json::from_str(&res.body)?;
    let key = match p {
        Provider::GitHub => "login",
        Provider::GitLab => "username",
    };
    v[key].as_str().map(str::to_string).ok_or_else(|| anyhow!("the server did not return an account name"))
}

/// A host name typed by the user (`gitlab.example.com`, possibly with `https://`, a port or a
/// trailing slash) -> the bare host, or None if it is not one.
pub fn clean_host(input: &str) -> Option<String> {
    let t = input.trim().trim_start_matches("https://").trim_end_matches('/');
    let ok = !t.is_empty()
        && t.len() <= 253
        && !t.starts_with(['.', '-', ':'])
        && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
        && t.contains('.');
    ok.then(|| t.to_lowercase())
}

/// Links a GitLab account with a personal access token (the way in for self-hosted servers).
/// The token is checked against the server before anything is saved.
pub fn sign_in_with_token(p: Provider, host: &str, token: &str) -> Result<(Account, Option<String>)> {
    let token = token.trim();
    if token.is_empty() {
        bail!("Paste the access token first.");
    }
    let login = fetch_login(p, host, token)?;
    let acct = Account::new(p, host, &login);
    let tokens = Tokens { access: token.to_string(), refresh: None, expires_at: None };
    let warn = store_tokens(&acct, &tokens).err().map(|e| format!("{e}. You will need to sign in again next time."));
    add_account(&acct);
    Ok((acct, warn))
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

impl RepoEntry {
    /// Identifies the repository across accounts (the same name can exist under two accounts).
    pub fn key(&self) -> String {
        format!("{}/{}", self.account.key(), self.full_name)
    }
}

fn parse_repos(body: &str, account: &Account) -> Result<Vec<RepoEntry>> {
    let v: Value = serde_json::from_str(body)?;
    let arr = v.as_array().ok_or_else(|| anyhow!("unexpected reply from {}", account.provider.name()))?;
    let gitlab = account.provider == Provider::GitLab;
    Ok(arr
        .iter()
        .filter_map(|r| {
            let text = |k: &str| r[k].as_str().unwrap_or_default().to_string();
            Some(if gitlab {
                RepoEntry {
                    account: account.clone(),
                    full_name: r["path_with_namespace"].as_str()?.to_string(),
                    https_url: r["http_url_to_repo"].as_str()?.to_string(),
                    ssh_url: text("ssh_url_to_repo"),
                    // GitLab also has "internal" (visible to every signed-in user): not public.
                    private: r["visibility"].as_str().is_some_and(|v| v != "public"),
                    description: text("description"),
                    pushed: r["last_activity_at"].as_str().map_or_else(|| text("updated_at"), str::to_string),
                }
            } else {
                RepoEntry {
                    account: account.clone(),
                    full_name: r["full_name"].as_str()?.to_string(),
                    https_url: r["clone_url"].as_str()?.to_string(),
                    ssh_url: text("ssh_url"),
                    private: r["private"].as_bool().unwrap_or(false),
                    description: text("description"),
                    pushed: r["pushed_at"].as_str().map_or_else(|| text("updated_at"), str::to_string),
                }
            })
        })
        .collect())
}

static CACHE: LazyLock<Mutex<HashMap<Account, Vec<RepoEntry>>>> = LazyLock::new(Default::default);

/// Repositories fetched earlier in this run, so the list can show instantly while it refreshes.
pub fn cached_repos(a: &Account) -> Vec<RepoEntry> {
    CACHE.lock().unwrap().get(a).cloned().unwrap_or_default()
}

/// One page (up to 100) of the account's repositories, plus the start of the raw reply (kept for
/// error messages).
fn fetch_page(a: &Account, token: &str, page: usize) -> Result<(Vec<RepoEntry>, String)> {
    let api = a.provider.api(&a.host);
    let url = match a.provider {
        Provider::GitHub => format!(
            "{api}/user/repos?per_page=100&sort=pushed&direction=desc&affiliation=owner,collaborator,organization_member&page={page}"
        ),
        Provider::GitLab => format!(
            "{api}/projects?membership=true&archived=false&order_by=last_activity_at&sort=desc&per_page=100&page={page}"
        ),
    };
    let res = http("GET", &url, &bearer(a.provider, token), &[])?;
    let snippet: String = res.body.chars().filter(|c| !c.is_control()).take(160).collect();
    match res.status {
        200 => {}
        401 => bail!("The sign-in for {} is no longer valid. Sign in again.", a.label()),
        403 => bail!("{} refused the request (rate limit, or a missing permission): {snippet}", a.provider.name()),
        s => bail!("{} returned HTTP {s}: {snippet}", a.provider.name()),
    }
    Ok((parse_repos(&res.body, a)?, snippet))
}

/// Every repository the account can read (its own, shared with it, and its organisations' or
/// groups'), most recently active first. Pages are requested four at a time, because accounts
/// with many repositories otherwise wait for one round trip per page. Stops after 1000.
pub fn list_repos(a: &Account) -> Result<Vec<RepoEntry>> {
    const AT_ONCE: usize = 4;
    const LAST_PAGE: usize = 10;
    let token = access_token(a)?;
    let mut all: Vec<RepoEntry> = Vec::new();
    let mut first = 1;
    'pages: while first <= LAST_PAGE {
        let pages: Vec<usize> = (first..first + AT_ONCE).filter(|p| *p <= LAST_PAGE).collect();
        let results: Vec<Result<(Vec<RepoEntry>, String)>> = std::thread::scope(|s| {
            let handles: Vec<_> = pages
                .iter()
                .map(|&p| {
                    let token = token.as_str();
                    s.spawn(move || fetch_page(a, token, p))
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(anyhow!("the request failed")))).collect()
        });
        for (page, result) in pages.iter().zip(results) {
            let (batch, snippet) = result?;
            if *page == 1 && batch.is_empty() {
                bail!(
                    "{} lists no repositories for @{}. Is this the account that owns or belongs to your projects? (reply: {snippet})",
                    a.provider.name(),
                    a.login
                );
            }
            let n = batch.len();
            all.extend(batch);
            if n < 100 {
                break 'pages;
            }
        }
        first += AT_ONCE;
    }
    all.sort_by(|x, y| y.pushed.cmp(&x.pushed));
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
    let header = format!("Authorization: Basic {}", base64(format!("{}:{token}", a.provider.git_user()).as_bytes()));
    Ok(vec![
        ("GIT_CONFIG_COUNT".into(), "1".into()),
        ("GIT_CONFIG_KEY_0".into(), format!("http.https://{}/.extraHeader", a.host)),
        ("GIT_CONFIG_VALUE_0".into(), header),
    ])
}

/// Does this URL belong to the account's host (so its token may be offered for it)?
pub fn url_matches(a: &Account, url: &str) -> bool {
    url.trim().to_lowercase().starts_with(&format!("https://{}/", a.host.to_lowercase()))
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
    lines.push(format!("{key}\t{}\t{}\t{}", a.provider.id(), a.login, a.host));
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
        let host = it.next().map(str::trim).filter(|h| !h.is_empty()).unwrap_or(provider.default_host()).to_string();
        let a = Account { provider, host, login };
        list().contains(&a).then_some(a)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acct() -> Account {
        Account::new(Provider::GitHub, "github.com", "octo")
    }

    fn lab(host: &str) -> Account {
        Account::new(Provider::GitLab, host, "tux")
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
    fn provider_urls() {
        let g = acct();
        assert!(url_matches(&g, "https://github.com/a/b.git"));
        assert!(url_matches(&g, "HTTPS://GitHub.com/a/b"));
        assert!(!url_matches(&g, "git@github.com:a/b.git"));
        assert!(!url_matches(&g, "https://github.com.evil.example/a/b"));
        // A token for one GitLab server is never offered to another host.
        let corp = lab("git.corp.example");
        assert!(url_matches(&corp, "https://git.corp.example/team/app.git"));
        assert!(!url_matches(&corp, "https://gitlab.com/team/app.git"));
        assert!(!url_matches(&lab("gitlab.com"), "https://git.corp.example/team/app.git"));
    }

    #[test]
    fn keychain_names_stay_compatible() {
        // GitHub sign-ins made by 0.2.0 were stored as "github:<login>".
        assert_eq!(acct().key(), "github:octo");
        assert_eq!(lab("gitlab.com").key(), "gitlab:tux");
        assert_eq!(lab("git.corp.example").key(), "gitlab:git.corp.example:tux");
        assert_eq!(lab("git.corp.example").label(), "GitLab @tux (git.corp.example)");
        assert_eq!(lab("gitlab.com").label(), "GitLab @tux");
    }

    #[test]
    fn account_file_keeps_hosts() {
        let l = parse_accounts("github\tocto\ngitlab\ttux\tgit.corp.example\ngitlab\ttux\ngitlab\ttux\tgitlab.com\n");
        assert_eq!(l.len(), 3); // the last line repeats the plain gitlab.com one
        assert_eq!(l[1].host, "git.corp.example");
        assert_eq!(l[2].host, "gitlab.com");
        assert_eq!(l[0].host, "github.com");
    }

    #[test]
    fn gitlab_project_list_reply() {
        let body = r#"[{"path_with_namespace":"team/app","http_url_to_repo":"https://git.corp.example/team/app.git","ssh_url_to_repo":"git@git.corp.example:team/app.git","visibility":"internal","description":"The app","last_activity_at":"2026-02-03T00:00:00Z"},
                       {"path_with_namespace":"me/open","http_url_to_repo":"https://git.corp.example/me/open.git","visibility":"public","description":null},
                       {"id":1}]"#;
        let r = parse_repos(body, &lab("git.corp.example")).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].full_name.as_str(), r[0].private, r[0].pushed.as_str()), ("team/app", true, "2026-02-03T00:00:00Z"));
        assert!(!r[1].private);
        assert_eq!(r[1].description, "");
        assert!(parse_repos(r#"{"message":"401 Unauthorized"}"#, &lab("gitlab.com")).is_err());
    }

    #[test]
    fn host_names_are_cleaned() {
        assert_eq!(clean_host(" https://GitLab.Corp.example/ ").as_deref(), Some("gitlab.corp.example"));
        assert_eq!(clean_host("git.corp.example:8443").as_deref(), Some("git.corp.example:8443"));
        assert_eq!(clean_host("localhost"), None);
        assert_eq!(clean_host("a.com/evil path"), None);
        assert_eq!(clean_host("http://a.com"), None);
        assert_eq!(clean_host(""), None);
    }

    #[test]
    fn gitlab_device_reply_prefers_the_complete_link() {
        let body = r#"{"device_code":"dc","user_code":"ABCD","verification_uri":"https://gitlab.com/oauth/device","verification_uri_complete":"https://gitlab.com/oauth/device?user_code=ABCD","expires_in":300,"interval":5}"#;
        assert!(parse_device_code(body).unwrap().verification_uri.ends_with("user_code=ABCD"));
    }
}
