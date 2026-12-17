<div align="center">
  <img src="docs/img/icon.png" alt="Braid" width="120" height="120">
  <h1>Braid</h1>
  <p><b>A fast, native Git client with a colour-coded commit graph.</b><br>
  Built with Rust and <a href="https://www.gpui.rs/">GPUI</a>. Runs on macOS, Windows and Linux, on Intel/AMD and ARM.</p>
  <p>
    <a href="../../releases/latest"><img src="https://img.shields.io/github/v/release/Vincent-Shih/braid?label=version&style=flat-square" alt="Version"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square" alt="License"></a>
    <img src="https://img.shields.io/badge/platforms-macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-lightgrey?style=flat-square" alt="Platforms">
    <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-orange?style=flat-square" alt="Rust and GPUI">
    <a href="../../actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Vincent-Shih/braid/ci.yml?branch=main&style=flat-square&label=ci" alt="CI"></a>
  </p>
  <p><a href="https://vincent-shih.github.io/braid/"><b>Website</b></a> · <a href="../../releases/latest"><b>Download</b></a> · <a href="#installation">Install</a> · <a href="CHANGELOG.md">Changelog</a> · <a href="#building-from-source">Build from source</a> · <a href="README.zh-TW.md">繁體中文</a></p>
</div>

<p align="center">
  <img src="docs/img/hero.png" alt="Braid showing a commit graph with branches, tags and remotes" width="1000">
</p>

## Features

- **A graph you can read**: colour-coded lanes, smooth merge curves, and glass-style badges for local branches, remotes, tags and `HEAD`. The trunk stays in the first lane, merge commits are dimmed, a branch and its remote copy share one badge, and a quick **Date / Topo** toggle in the graph header lets you switch between chronological and topological branch-grouped ordering (remembered across restarts).
- **Everyday Git, one click away**: fetch, pull, push, checkout (also of remote branches and single commits), create and delete branches and tags (with one-step **Create & Push** for tags and **Push tag** right on tagged commits), merge, rebase, cherry-pick, revert, reset, stash, stage, unstage, discard and commit with a multi-line description or amend.
- **Resolve merge conflicts in the app**: *ours* and *theirs* side by side. Accept either side, both, both reversed, or edit the result by hand, then stage with one click and *Continue* or *Abort* the merge, rebase, cherry-pick or revert.
- **GitHub & GitLab accounts**: link your GitHub, `gitlab.com` and self-hosted GitLab accounts (several at the same time), search all your repositories in one merged list, and tick multiple repositories to clone them together. Sign in through the browser (with a public-only option on GitHub) or with a personal access token for self-hosted GitLab. Tokens stay in your system keychain, are never written to `.git/config`, and each repository fetches and pushes with the account it came from.
- **Local & SSH browser with multi-select**: open multiple local repositories at once from the native **Open** dialog (`Ctrl/⌘ + O`), or use **Browse Local / SSH…** to browse your computer or SSH hosts with `git repo` badges, **Select all**, and cross-folder multi-select. Connect to any SSH host once (from `~/.ssh/config` or `user@host` / IP) and Braid remembers it along with its last repository folder, lets you give it a friendly display name, and opens every selected repository in its own tab.
- **Clone from a URL**: paste an HTTPS or SSH address, choose the folder, and the repository opens in a new tab. If Git is missing, Braid tells you how to install it.
- **Updates on your terms**: Braid tells you when a new version exists (never forced). Choose *Braid > Check for Updates…* to check any time; it downloads, verifies the checksum and signature, and restarts only when you agree. Homebrew and Linux package installs are shown the right command instead. To stop the start-up check, create an empty file named `no_update_check` in Braid's config folder (`~/.config/braid`, or `%APPDATA%\braid` on Windows).
- **Many repositories, tabs and windows**: open local and remote repositories side by side in tabs, pick recently opened local or SSH repositories right from any **New Tab** (one click to open, or tick checkboxes to open several at once), drag tabs to reorder, press `Ctrl/⌘ + N` (**New Window**) to keep work and side projects in separate clean windows, or right-click any tab to move it to a new or existing window. All open windows and tabs are restored on the next start.
- **Diffs that are never cut off**: long lines scroll horizontally, and every scrollable area has a scrollbar.
- **Find any text on screen & filter branches**: press `Ctrl/⌘ + F` (or click `⌕` at the top-right of the graph) to search and highlight matches across the entire window in a compact floating box, with case-sensitive toggle (`Aa`), match counter and instant jump between results; type directly into the sidebar filter box to narrow down branches, tags and stashes in real time.
- **Collapsible panels**, native menus, full IME support for CJK input, and a dark theme.
- **Small and quick**: a single native binary of about 12 MB, drawn on the GPU, around 120 MB of memory for a typical repository.
- **Uses the Git you already have**: Braid runs your installed `git`, so hooks, config and behaviour match your terminal.

## Installation

Download the file for your system from the [latest release](../../releases/latest), or use one of the commands below. Every release includes a `SHA256SUMS` file.

| Platform | Architecture | Download |
| --- | --- | --- |
| macOS 11+ | Apple Silicon and Intel (universal) | `Braid-<version>-macos-universal.dmg` |
| Windows 10 / 11 | x86-64, ARM64 | `Braid-<version>-windows-<arch>-setup.exe`, or the portable `.zip` |
| Linux (glibc 2.35+) | x86-64, ARM64 | `braid_<version>_<arch>.deb` or `braid-<version>-linux-<arch>.tar.gz` |

> Windows installers (x86_64 and arm64) are available from v0.1.1. They are not code-signed, so SmartScreen may warn on first run: choose **More info → Run anyway**.

You also need `git` on your `PATH`. Remote repositories additionally need an OpenSSH client (`ssh`).

### macOS

With [Homebrew](https://brew.sh):

```bash
brew install --cask Vincent-Shih/braid/braid
```

Or open the `.dmg` and drag **Braid** to *Applications*, or run:

```bash
curl -fsSL https://raw.githubusercontent.com/Vincent-Shih/braid/main/install.sh | sh
```

Braid is signed with an Apple Developer ID and notarized by Apple, so it opens normally with no extra steps.

### Windows

Run `Braid-<version>-windows-<arch>-setup.exe`, or unzip the portable `.zip` and start `braid.exe`. Choose *x86_64* on Intel/AMD PCs and *arm64* on ARM PCs. If SmartScreen warns about an unknown publisher, choose **More info → Run anyway**.

### Linux

<details open>
<summary><strong>Debian, Ubuntu and derivatives</strong></summary>

```bash
sudo apt install ./braid_<version>_amd64.deb      # use _arm64.deb on ARM
```

`apt` pulls in the libraries Braid needs. Start it from your application menu or with `braid`. Remove it with `sudo apt remove braid`.

</details>

<details>
<summary><strong>Any distribution: install script</strong></summary>

Installs into `~/.local` (no root needed) and adds a menu entry and icon:

```bash
curl -fsSL https://raw.githubusercontent.com/Vincent-Shih/braid/main/install.sh | sh
```

Add `--prefix /usr/local` (run with `sudo`) for a system-wide install, `--version 0.1.0` for a specific release, and `--uninstall` to remove it. Make sure `~/.local/bin` is on your `PATH`.

</details>

<details>
<summary><strong>Any distribution: tarball</strong></summary>

```bash
tar xzf braid-<version>-linux-x86_64.tar.gz       # or ...-aarch64.tar.gz
cd braid-<version>-linux-x86_64
./install.sh                                       # ~/.local ; or: sudo ./install.sh --prefix /usr/local
```

You can also run `bin/braid` straight from the extracted folder.

</details>

<details>
<summary><strong>Runtime requirements and troubleshooting</strong></summary>

Braid draws with the GPU through Vulkan, on X11 or Wayland, so you need a Vulkan driver for your graphics card and these libraries (the `.deb` installs them automatically):

| Distribution | Packages |
| --- | --- |
| Debian / Ubuntu | `git libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libx11-xcb1 libxcb1 libfontconfig1 libvulkan1 mesa-vulkan-drivers` |
| Fedora | `git libxkbcommon libxkbcommon-x11 libwayland-client libxcb fontconfig vulkan-loader mesa-vulkan-drivers` |
| Arch | `git libxkbcommon libxkbcommon-x11 wayland libxcb fontconfig vulkan-icd-loader` plus your GPU's Vulkan driver (`vulkan-intel`, `vulkan-radeon` or `nvidia-utils`) |

- **Nothing appears or it exits at once**: run `braid` in a terminal to see the message, and check that `vulkaninfo --summary` (package `vulkan-tools`) lists your GPU. In a virtual machine, enable 3D acceleration or install Mesa's software driver (`mesa-vulkan-drivers`, which includes *lavapipe*).
- **Wayland problems**: force X11 with `WAYLAND_DISPLAY= braid`.
- **Missing text or boxes instead of letters**: install a font package, for example `fonts-dejavu` and `fonts-noto-cjk` for Chinese, Japanese and Korean text.
- **Menu entry does not show up**: run `update-desktop-database ~/.local/share/applications` or log out and in again.

</details>

## Quick start

1. Start Braid and click **Open Repositories…** (or press `Ctrl/⌘ + O`) to select one or multiple local repository folders, click **Browse Local / SSH…** to browse local or SSH directories with *git repo* badges and multi-select, pick from **Recent Repositories** right inside any new tab, click **Clone…** (`Ctrl/⌘ + Shift + O`), or choose **File > Clone from My Account…** for GitHub and GitLab. You can also pass folders on the command line, one tab each: `braid ~/code/app ~/code/lib`.
2. Click a commit to see its details and changed files, and a file to see its diff. Right-click a branch, tag, stash or commit for more actions; double-click a branch to check it out.
3. Use the **WIP** row at the top of the graph to stage changes, write a message and commit. `Ctrl/⌘ + Enter` commits.

### GitHub and GitLab accounts

Choose **File > Clone from My Account…** (or click **Choose from my accounts…** inside the **Clone…** dialog).

1. **Link an account.** Sign in to **GitHub** (public and private repositories, or public only) or **GitLab** (`gitlab.com`) in your browser with a one-time code, or add a self-hosted GitLab server with a personal access token (`read_api`, `read_repository` and `write_repository`). You can link multiple accounts and servers at the same time.
2. **Search and batch-clone.** All repositories you own or belong to appear in one searchable list. Type to filter, press `Enter` to tick one or more repositories, and press `Ctrl/⌘ + Enter` to clone them into a folder of your choice — each opens in its own tab. Type `sign out` in the list to unlink an account.

Tokens are kept in your system keychain (macOS Keychain, Windows Credential Manager, or Linux Secret Service via `libsecret-tools`), never written to `.git/config`, and only ever sent to their own server. Later fetches, pulls and pushes automatically use the account each repository was cloned with.

### Browsing local and SSH repositories

Click **Browse Local / SSH…** (or **Path / SSH…** in the toolbar).

1. **Choose your computer or a host.** **This computer** (remembering your last local folder), saved SSH hosts (remembered automatically after your first connection, with optional custom display names), hosts from `~/.ssh/config`, and recently opened repositories are listed. Type to filter by name or address, or type `user@host`, `user@host:/path/to/repo`, or a local folder path. Click **Rename** on any SSH host (or **Name host** while browsing) to give it a friendly name — that name is also shown on tab badges and the toolbar — or click `×` to remove a saved host.
2. **Sign in (SSH).** Keys and the ssh-agent are used automatically. If the server needs a password (or key passphrase), Braid asks for it. It is kept in memory only, until you quit.
3. **Pick one or more repositories.** Braid opens your last used folder (or your home directory). Browse folders and type to filter them (for example `p` finds `project`). Click or press `Enter` on *git repo* folders to tick multiple repositories — or click **Select all** — even across folders or hosts, then click **Open N repos** or press `Ctrl/⌘ + Enter` to open them all in tabs at once, or double-click a repository to open it immediately.

Braid trusts a host the first time you connect (`StrictHostKeyChecking=accept-new`) and then checks that its key does not change. Password sign-in needs OpenSSH 8.4 or newer.

### Keyboard shortcuts

`Mod` is `⌘` on macOS and `Ctrl` on Windows and Linux.

| Shortcut | Action |
| --- | --- |
| `Mod + O` | Open a repository |
| `Mod + Shift + O` | Clone a repository |
| `Mod + N` / `Mod + Shift + W` | New window / close window |
| `Mod + T` / `Mod + W` | New tab / close tab |
| `Ctrl + Tab` / `Ctrl + Shift + Tab` | Next / previous tab |
| `Mod + R` | Refresh |
| `Mod + F` | Find text on screen |
| `Mod + G` / `Mod + Shift + G` (or `F3` / `Shift + F3`) | Next / previous find match |
| `Mod + B` | Show or hide the left panel |
| `Mod + Shift + B` | Show or hide the details panel on the right |
| `Mod + Enter` | Commit (or open selected repositories / current folder in the SSH browser, or clone selected repositories) |
| `Enter` / `Esc` | Confirm / close a dialog |
| `Mod + Q` | Quit |

### Where Braid keeps its data

Settings live in `~/.config/braid/` (on Windows `%APPDATA%\braid`): the tabs to restore, saved SSH hosts and display names, recent local and remote repositories, last browsed local folder, graph ordering preference, and the list of linked accounts. Delete the folder to reset. Braid never stores SSH passwords; GitHub and GitLab tokens are stored in your system keychain and never written to `.git/config`.

## Building from source

You need a recent stable [Rust](https://rustup.rs/) toolchain (the project follows `stable`) and `git`.

```bash
git clone https://github.com/Vincent-Shih/braid.git
cd braid
cargo run --release                 # build and start
cargo run --release -- ~/code/app   # open a repository straight away
cargo test                          # run the tests
```

Platform notes:

- **macOS**: Xcode and its command line tools, including the Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`).
- **Linux**: a C toolchain and the development packages below.
  ```bash
  sudo apt install build-essential pkg-config cmake clang libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
    libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libfontconfig-dev libvulkan-dev libasound2-dev libssl-dev
  ```
- **Windows**: Visual Studio Build Tools with the *Desktop development with C++* workload.

### Packaging

The scripts build in release mode and write the installers to `dist/`.

| Script | Produces |
| --- | --- |
| `scripts/package-macos.sh` | universal `.dmg` and `.zip` (`native` as argument for this machine only) |
| `scripts/package-linux.sh` | `.tar.gz` and `.deb` for the machine's architecture |
| `scripts/package-windows.ps1` | `.zip` and, with [Inno Setup](https://jrsoftware.org/isinfo.php) installed, a setup `.exe` |
| `scripts/make-icons.sh` | regenerates the icons from `packaging/icon/braid.svg` |

### Publishing a release

1. Update `version` in `Cargo.toml` and move the *Unreleased* notes in [`CHANGELOG.md`](CHANGELOG.md) under the new version.
2. Build the installers on the matching machines: `scripts/package-macos.sh` (set `SIGN_IDENTITY` and `NOTARY_PROFILE` to sign and notarize), `scripts/package-linux.sh`, and the *windows-build* workflow for Windows.
3. Write `SHA256SUMS` for the files in `dist/`, tag the commit and create the GitHub Release with them attached.
4. Run `scripts/update-tap.sh` to point the Homebrew tap at the new release.

The *release* workflow can do all of this in the cloud when started by hand from the Actions tab. The download page in [`docs/`](docs/index.html) is served with GitHub Pages and always links the newest release.

## Contributing

Bug reports, ideas and pull requests are welcome. Please open an [issue](../../issues) to discuss larger changes first, run `cargo test` before sending a pull request, and add a line to the *Unreleased* section of the changelog.

## License

[MIT](LICENSE), © 2026 Vincent Shih.

Braid is built on [GPUI](https://www.gpui.rs/), the Rust UI framework from the team behind the [Zed](https://zed.dev) editor (Braid is an independent project and is not affiliated with Zed). It also uses many other open-source libraries; their licenses are listed in [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md), which is included in every download.
