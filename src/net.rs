//! Minimal HTTP through the system `curl` (present on macOS, Windows 10+ and nearly every
//! Linux), so Braid needs no TLS stack of its own. Requests are described to curl on stdin, which
//! keeps secrets such as Authorization headers out of the process list.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Result};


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

pub fn http(method: &str, url: &str, headers: &[(&str, String)], form: &[(&str, &str)]) -> Result<Response> {
    let mut cfg = String::from("silent\nshow-error\nmax-time = 30\nwrite-out = \"\\n%{http_code}\"\n");
    cfg.push_str(&format!("url = {}\nrequest = {}\n", cfg_quote(url), cfg_quote(method)));
    cfg.push_str(&format!("header = {}\n", cfg_quote("User-Agent: Braid")));
    for (k, v) in headers {
        cfg.push_str(&format!("header = {}\n", cfg_quote(&format!("{k}: {v}"))));
    }
    for (k, v) in form {
        cfg.push_str(&format!("data-urlencode = {}\n", cfg_quote(&format!("{k}={v}"))));
    }
    let out = run_curl(&cfg)?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() && text.is_empty() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("{}", if e.is_empty() { "network request failed".to_string() } else { e });
    }
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
    Ok(Response { status: code.trim().parse().unwrap_or(0), body: body.to_string() })
}

fn run_curl(cfg: &str) -> Result<std::process::Output> {
    let bin = std::env::var("BRAID_CURL").unwrap_or_else(|_| "curl".into());
    let mut cmd = Command::new(bin);
    cmd.args(["--config", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|_| anyhow!("curl was not found. Install curl to use online features."))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(cfg.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    Ok(out)
}

/// Downloads `url` to `dest`, following redirects and failing on HTTP errors.
pub fn download(url: &str, dest: &std::path::Path) -> Result<()> {
    let cfg = format!(
        "silent\nshow-error\nfail\nlocation\nmax-time = 900\nurl = {}\noutput = {}\nheader = {}\n",
        cfg_quote(url),
        cfg_quote(&dest.to_string_lossy()),
        cfg_quote("User-Agent: Braid")
    );
    let out = run_curl(&cfg)?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("{}", if e.is_empty() { "download failed".to_string() } else { e });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_quoting_keeps_secrets_on_one_line() {
        assert_eq!(cfg_quote("a\"b\\c\nd"), "\"a\\\"b\\\\cd\"");
    }
}
