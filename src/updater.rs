//! Update checks and installs. Nothing is downloaded or installed without the user asking.
//!
//! The latest release is read from GitHub's public API. An update is installed only after its
//! SHA-256 matches the release's `SHA256SUMS` and (on macOS) the new app is validly signed and
//! notarized. Installs managed by a package manager (Homebrew, apt) are never overwritten: the
//! user is shown the right command instead.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Result};
use serde_json::Value;

use crate::net;

pub const RELEASES_PAGE: &str = "https://github.com/Vincent-Shih/braid/releases/latest";
const API: &str = "https://api.github.com/repos/Vincent-Shih/braid/releases/latest";

/// The running version. `BRAID_VERSION_OVERRIDE` exists so an update prompt can be tried out.
pub fn current() -> String {
    std::env::var("BRAID_VERSION_OVERRIDE").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String,
    pub assets: Vec<Asset>,
}

/// `v1.2.3`, `1.2.3-beta.1` -> (1, 2, 3). Pre-release suffixes are ignored.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let core = s.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next()?;
    let mut it = core.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().unwrap_or("0").parse().ok()?;
    let patch = it.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn parse_release(body: &str) -> Result<Release> {
    let v: Value = serde_json::from_str(body).map_err(|_| anyhow!("unexpected reply from GitHub"))?;
    let tag = v["tag_name"].as_str().ok_or_else(|| anyhow!("the latest release has no version"))?;
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| Some(Asset { name: x["name"].as_str()?.to_string(), url: x["browser_download_url"].as_str()?.to_string() }))
                .collect()
        })
        .unwrap_or_default();
    Ok(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        notes: v["body"].as_str().unwrap_or_default().trim().to_string(),
        page: v["html_url"].as_str().unwrap_or(RELEASES_PAGE).to_string(),
        assets,
    })
}

/// Asks GitHub for the newest published release.
pub fn check() -> Result<Release> {
    let url = std::env::var("BRAID_UPDATE_API").unwrap_or_else(|_| API.to_string());
    let res = net::http(
        "GET",
        &url,
        &[("Accept", "application/vnd.github+json".into()), ("X-GitHub-Api-Version", "2022-11-28".into())],
        &[],
    )?;
    // A local file (used to try the prompt out) has no HTTP status.
    let local = url.starts_with("file://");
    match res.status {
        200 => {}
        0 if local => {}
        404 => bail!("no release has been published yet"),
        403 | 429 => bail!("GitHub is limiting requests right now; try again later"),
        s => bail!("GitHub returned HTTP {s}"),
    }
    parse_release(&res.body)
}

// ---------------------------------------------------------------- how this copy was installed

#[derive(Clone, Debug, PartialEq)]
pub enum Method {
    /// A macOS app bundle Braid may replace in place.
    MacApp(PathBuf),
    /// Installed with the Windows installer; update by running the new installer.
    Windows(PathBuf),
    /// Managed elsewhere (Homebrew, a Linux package, a development build): show instructions.
    Manual { text: String, command: Option<String> },
}

pub fn method() -> Method {
    let exe = std::env::current_exe().unwrap_or_default();
    if cfg!(target_os = "macos") {
        for caskroom in ["/opt/homebrew/Caskroom/braid", "/usr/local/Caskroom/braid"] {
            if Path::new(caskroom).exists() {
                return Method::Manual {
                    text: "Braid was installed with Homebrew, which keeps its own record of versions. Update it with:".into(),
                    command: Some("brew upgrade --cask braid".into()),
                };
            }
        }
        if let Some(app) = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
            return Method::MacApp(app.to_path_buf());
        }
        return Method::Manual { text: "This copy of Braid is not an installed app. Download the new version from the releases page.".into(), command: None };
    }
    if cfg!(windows) {
        return Method::Windows(exe);
    }
    let packaged = exe.starts_with("/usr/");
    Method::Manual {
        text: if packaged {
            "Download the new .deb from the releases page and install it with:".into()
        } else {
            "Download the new package from the releases page, or run install.sh from the new tarball.".into()
        },
        command: packaged.then(|| "sudo apt install ./braid_<version>_<arch>.deb".to_string()),
    }
}

fn asset_for<'a>(rel: &'a Release, m: &Method) -> Option<&'a Asset> {
    match m {
        Method::MacApp(_) => rel.assets.iter().find(|a| a.name.ends_with("macos-universal.zip")),
        Method::Windows(_) => {
            let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" };
            rel.assets.iter().find(|a| a.name.ends_with(&format!("windows-{arch}-setup.exe")))
        }
        Method::Manual { .. } => None,
    }
}

// ---------------------------------------------------------------- download, verify, install

#[derive(Debug)]
pub struct Prepared {
    kind: PreparedKind,
}

#[derive(Debug)]
enum PreparedKind {
    MacApp { new_app: PathBuf, target: PathBuf },
    Windows { installer: PathBuf, exe: PathBuf },
}

fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let hash = it.next()?;
        let file = it.next()?.trim_start_matches('*');
        (file == name).then(|| hash.to_lowercase())
    })
}

fn can_write_beside(target: &Path) -> bool {
    let Some(dir) = target.parent() else { return false };
    let probe = dir.join(format!(".braid-write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

/// Downloads the new version for this machine and checks it. Does not touch the installed copy.
pub fn prepare(rel: &Release, m: &Method) -> Result<Prepared> {
    let asset = asset_for(rel, m).ok_or_else(|| anyhow!("this release has no download for this computer"))?;
    if let Method::MacApp(target) = m {
        if !can_write_beside(target) {
            bail!("Braid cannot write to {}. Download the new version from the releases page instead.", target.parent().unwrap_or(target).display());
        }
    }
    let tmp = std::env::temp_dir().join(format!("braid-update-{}-{}", rel.version, std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    let sums_asset = rel.assets.iter().find(|a| a.name == "SHA256SUMS").ok_or_else(|| anyhow!("the release has no SHA256SUMS to verify against"))?;
    let sums_path = tmp.join("SHA256SUMS");
    net::download(&sums_asset.url, &sums_path)?;
    let expected = checksum_for(&std::fs::read_to_string(&sums_path)?, &asset.name)
        .ok_or_else(|| anyhow!("{} is not listed in SHA256SUMS", asset.name))?;
    let file = tmp.join(&asset.name);
    net::download(&asset.url, &file)?;
    if sha256_file(&file)? != expected {
        bail!("the downloaded file does not match its checksum, so it was not installed");
    }
    match m {
        Method::MacApp(target) => {
            let out = tmp.join("app");
            let st = Command::new("ditto").args(["-x", "-k"]).arg(&file).arg(&out).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
            let new_app = out.join("Braid.app");
            if !st.success() || !new_app.exists() {
                bail!("could not unpack the downloaded app");
            }
            let signed = Command::new("codesign").args(["--verify", "--deep", "--strict"]).arg(&new_app).stderr(Stdio::null()).status()?.success();
            let notarized = Command::new("spctl").args(["-a", "-t", "exec"]).arg(&new_app).stderr(Stdio::null()).status()?.success();
            if !signed || !notarized {
                bail!("the downloaded app failed macOS's signature check, so it was not installed");
            }
            Ok(Prepared { kind: PreparedKind::MacApp { new_app, target: target.clone() } })
        }
        Method::Windows(exe) => Ok(Prepared { kind: PreparedKind::Windows { installer: file, exe: exe.clone() } }),
        Method::Manual { .. } => unreachable!("asset_for returned None"),
    }
}

/// Starts a helper that finishes the update once this process has exited. The caller must quit.
pub fn apply(p: &Prepared) -> Result<()> {
    match &p.kind {
        PreparedKind::MacApp { new_app, target } => {
            let script = std::env::temp_dir().join(format!("braid-update-{}.sh", std::process::id()));
            std::fs::write(
                &script,
                r#"#!/bin/sh
# $1 = pid of the running Braid, $2 = new app, $3 = installed app
while kill -0 "$1" 2>/dev/null; do sleep 0.3; done
new="$3.new"; old="$3.old"
rm -rf "$new" "$old"
if ditto "$2" "$new" && mv "$3" "$old" && mv "$new" "$3"; then
  rm -rf "$old"
else
  [ -e "$old" ] && [ ! -e "$3" ] && mv "$old" "$3"
  rm -rf "$new"
fi
open "$3"
"#,
            )?;
            Command::new("sh")
                .arg(&script)
                .arg(std::process::id().to_string())
                .arg(new_app)
                .arg(target)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| anyhow!("could not start the updater: {e}"))?;
            Ok(())
        }
        PreparedKind::Windows { installer, exe } => {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let line = format!(
                    "timeout /t 2 /nobreak >nul & \"{}\" /SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS & start \"\" \"{}\"",
                    installer.display(),
                    exe.display()
                );
                Command::new("cmd")
                    .arg("/C")
                    .raw_arg(line)
                    .creation_flags(0x0800_0000 | 0x0000_0200)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| anyhow!("could not start the installer: {e}"))?;
                Ok(())
            }
            #[cfg(not(windows))]
            {
                let _ = (installer, exe);
                bail!("Windows installers can only be run on Windows")
            }
        }
    }
}

// ---------------------------------------------------------------- settings kept between runs

fn config_file(name: &str) -> Option<PathBuf> {
    crate::remote::config_dir().map(|d| d.join(name))
}

/// Automatic checks at start-up can be turned off with an empty file named `no_update_check` in
/// Braid's config folder, or with the environment variable `BRAID_NO_UPDATE_CHECK`.
pub fn auto_check_enabled() -> bool {
    std::env::var_os("BRAID_NO_UPDATE_CHECK").is_none() && !config_file("no_update_check").is_some_and(|f| f.exists())
}

pub fn skipped_version() -> Option<String> {
    config_file("skipped_version").and_then(|f| std::fs::read_to_string(f).ok()).map(|s| s.trim().to_string())
}

pub fn skip_version(v: &str) {
    if let Some(f) = config_file("skipped_version") {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, v);
    }
}

// ---------------------------------------------------------------- SHA-256

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
    0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
    0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
    0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
    0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
    0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    h: [u32; 8],
    buf: Vec<u8>,
    len: u64,
}

fn compress(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        hh = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
        *x = x.wrapping_add(y);
    }
}

impl Sha256 {
    fn new() -> Self {
        Sha256 { h: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19], buf: Vec::new(), len: 0 }
    }

    fn update(&mut self, data: &[u8]) {
        self.len += data.len() as u64;
        self.buf.extend_from_slice(data);
        let whole = self.buf.len() / 64 * 64;
        for block in self.buf[..whole].chunks(64) {
            compress(&mut self.h, block);
        }
        self.buf.drain(..whole);
    }

    fn finish(mut self) -> String {
        let bits = self.len * 8;
        self.buf.push(0x80);
        while self.buf.len() % 64 != 56 {
            self.buf.push(0);
        }
        self.buf.extend_from_slice(&bits.to_be_bytes());
        for block in self.buf.chunks(64) {
            compress(&mut self.h, block);
        }
        self.h.iter().map(|x| format!("{x:08x}")).collect()
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut s = Sha256::new();
    s.update(data);
    s.finish()
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut s = Sha256::new();
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        s.update(&chunk[..n]);
    }
    Ok(s.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // Feeding data in odd-sized pieces gives the same answer as all at once.
        let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
        let mut s = Sha256::new();
        for part in data.chunks(37) {
            s.update(part);
        }
        assert_eq!(s.finish(), sha256_hex(&data));
    }

    #[test]
    fn version_comparison() {
        assert_eq!(parse_version("v0.1.1"), Some((0, 1, 1)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("0.2.0-beta.1"), Some((0, 2, 0)));
        assert_eq!(parse_version("nonsense"), None);
        assert!(is_newer("0.1.2", "0.1.1"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("0.1.1", "0.1.1"));
        assert!(!is_newer("0.1.0", "0.1.1"));
        assert!(!is_newer("garbage", "0.1.1"));
    }

    #[test]
    fn release_reply_and_checksums() {
        let body = r#"{"tag_name":"v0.1.2","body":" Fixes. ","html_url":"https://github.com/x/y/releases/tag/v0.1.2",
          "assets":[{"name":"Braid-0.1.2-macos-universal.zip","browser_download_url":"https://e/x.zip"},{"name":"SHA256SUMS","browser_download_url":"https://e/s"},{"bad":1}]}"#;
        let r = parse_release(body).unwrap();
        assert_eq!((r.version.as_str(), r.notes.as_str(), r.assets.len()), ("0.1.2", "Fixes.", 2));
        assert!(asset_for(&r, &Method::MacApp(PathBuf::from("/Applications/Braid.app"))).is_some());
        assert!(asset_for(&r, &Method::Manual { text: String::new(), command: None }).is_none());
        let sums = "aaa111  braid-0.1.2-linux-x86_64.tar.gz\nBBB222 *Braid-0.1.2-macos-universal.zip\n";
        assert_eq!(checksum_for(sums, "Braid-0.1.2-macos-universal.zip").as_deref(), Some("bbb222"));
        assert_eq!(checksum_for(sums, "missing"), None);
        assert!(parse_release("<html>").is_err());
    }
}
