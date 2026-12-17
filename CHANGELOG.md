# Changelog

All notable changes to Braid are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.6.4] - 2026-12-17

### Added
- **Multi-select local repositories**: the native **Open Repositories…** dialog (`Ctrl/⌘ + O`) now lets you select multiple local folders at once, and **Browse Local / SSH…** adds **This computer** so you can browse local folders with *git repo* badges, **Select all**, and cross-folder multi-select (and even mix local and SSH repositories) before opening them all in tabs.
- **Recent repositories on New Tab**: every blank / new tab displays your recently opened local and SSH repositories (persisted in `~/.config/braid/recent_repos`), with one-click open, checkbox multi-select to open several at once, custom SSH host badges, and a quick `×` remove button.

### Fixed
- Toolbar `SSH` host badges now display the host's custom display name, matching tab badges and window titles.

## [0.6.3] - 2026-12-17

### Added
- **Saved SSH hosts & custom display names**: connecting to any SSH host (including ad-hoc `user@ip` addresses) automatically saves it to `~/.config/braid/ssh_hosts.json` along with the last repository folder you used, so next time you can click the host and jump straight to your repositories. Click **Rename** in the host list (or **Name host** / **Rename** while browsing) to give any host a friendly display name that also appears on tab badges and window titles, or click `×` to remove a saved host.
- **Multi-select SSH repositories**: while browsing a remote host, click or press `Enter` on *git repo* folders to tick multiple repositories (even across folders or hosts), then click **Open N repos** or press `Ctrl/⌘ + Enter` to open them all in tabs at once. Double-click any repository to open it immediately.

## [0.6.2] - 2026-12-15

### Added
- **Easier tag pushing**: the **Create tag** dialog now has an **Also push tag to origin** checkbox (remembered across restarts, changing the action button to **Create & Push**), and right-clicking any tagged commit on the commit graph lists **Push tag \<name\>** directly in the context menu. Both push via explicit `refs/tags/<name>` refspecs.

## [0.6.1] - 2026-12-15

### Added
- **Tab right-click menu & move between windows**: right-click any tab to **Move to New Window**, **Move to Window: …** (send directly to another open window and focus it), **Close Tab**, **Close Other Tabs**, or **Close Window**.

## [0.6.0] - 2026-12-14

### Added
- **Multiple windows** (`Ctrl/⌘ + N`, **File > New Window**, or the **New Window** button on the right end of the tab bar): open fresh, independent windows to keep work and side projects separated, close a window with `Ctrl/⌘ + Shift + W` (**File > Close Window**), and restore all open windows and their tabs automatically on the next start.

## [0.5.0] - 2026-12-14

### Added
- **Graph ordering toggle (`Date` / `Topo`)**: switch instantaneously in memory between chronological date order (now the default so parallel branches like `dev` and `stg` interleave by time and close merge lanes immediately) and topological branch-grouped order right from the commit graph header bar or **File > Toggle Graph Order (Date / Topo)**. Your choice is remembered across restarts.
- **Sidebar live filter**: type directly in the filter box at the top of the left sidebar to filter local branches, remote branches, tags and stashes in real time (`×` or `Esc` to clear).

### Changed
- **Find on screen** (`Ctrl/⌘ + F`): moved the search trigger (crisp vector magnifying glass icon) to the top-right corner of the commit graph (and diff / conflict views) and turned the search bar into a compact floating box at the top-right of the graph so opening it does not shift the layout.

## [0.4.0] - 2026-12-14

### Added
- **Find on screen** (`Ctrl/⌘ + F`, `Edit > Find…`, or the **Find** toolbar button): search and highlight any text currently displayed across the commit graph, diff viewer, conflict resolver, commit details, changed files and sidebar. Toggle case sensitivity (`Aa`), see the match count and area badge, and jump between matches with `Enter` / `Shift + Enter` or `Ctrl/⌘ + G` / `Ctrl/⌘ + Shift + G` (`F3` / `Shift + F3`).

## [0.3.0] - 2026-12-14

### Added
- **GitLab accounts**: sign in to gitlab.com from the browser, or add a self-hosted GitLab server with a personal access token. GitHub, gitlab.com and several servers can be linked at the same time; their repositories appear in one list, and each repository is cloned, fetched and pushed with the account it came from. A token is only ever sent to its own server.
- A loading indicator with progress while the repository list is fetched, and a clear message when an account lists no repositories (for example when the browser was signed in to a different GitLab account).

### Changed
- Repository lists are fetched four pages at a time, which makes accounts with many repositories load much faster.

### Fixed
- **Windows:** after installing Git while Braid was open, "Check again" did not find it. Braid now re-reads the current PATH and the usual Git install folders.

## [0.2.0] - 2026-12-14

### Added
- Update checks: a non-blocking notice at start-up when a newer release exists, and **Braid > Check for Updates…**. Updating needs your confirmation, verifies the SHA-256 and (macOS) the signature, and restarts only when you agree. Homebrew and Linux package installs are shown the command to run.
- Drag repository tabs to reorder them; the order is remembered.
- Link a GitHub account (device sign-in, token kept in the system keychain) and pick repositories from a searchable list in **Clone from My Account…**. Tick several repositories to clone them all at once.

### Fixed
- The clone test no longer fails on Windows because of CRLF line endings.

## [0.1.1] - 2026-12-12

### Fixed
- Windows: the C runtime is now linked into `braid.exe`, so a clean PC no longer reports `VCRUNTIME140.dll` missing.

### Added
- Windows installers and zips (x86_64, arm64) are attached to the release.
- **Clone Repository…** (toolbar, File menu, `Mod+Shift+O`): clone from an HTTPS or SSH address into a folder of your choice, then open it in a new tab. The last folder is remembered.
- A notice at startup when `git` is not installed, with the install command for the system.
- Homebrew tap: `brew install --cask Vincent-Shih/braid/braid`.
- `THIRD-PARTY-LICENSES.md` lists the licenses of all bundled libraries and ships with every installer.
- macOS builds are signed with a Developer ID and notarized by Apple when the release secrets are configured.

## [0.1.0] - 2026-12-12

First public release.

### Added
- **Commit graph** with colour-coded lanes, merge curves and ref badges (local branches, remotes,
  tags, `HEAD`); merge commits are dimmed and a local branch and its remote are shown as one badge.
- **Git operations**: fetch, pull, push, checkout, create / delete branches and tags, merge,
  rebase, cherry-pick, revert, reset, stash (push / pop / apply / drop), stage / unstage /
  discard, commit with a multi-line description, amend.
- **In-app merge conflict resolver**: side-by-side *ours* / *theirs*, accept either side, both,
  both reversed or hand-edit each conflict, then *Save & stage*; whole-file take ours / theirs;
  *Continue* and *Abort* for merge, rebase, cherry-pick and revert.
- **Diff viewer** with horizontal scrolling so long lines are never cut off.
- **Multiple repositories** open at once in tabs, local and remote; open tabs are restored on start.
- **SSH remote repositories**: pick a host from `~/.ssh/config`, type to filter, enter a password
  when the server asks for one, then browse remote folders with type-to-filter. Recently opened
  remote repositories are remembered.
- **Collapsible side panels** (`Ctrl/⌘ + B` and `Ctrl/⌘ + Shift + B`) and always-visible scrollbars.
- Native menus, an Input Method Editor (IME) friendly text field, and a dark theme.
- Prebuilt packages for macOS (universal), Linux (x86_64, arm64) and Windows (x86_64, arm64).

[Unreleased]: https://github.com/Vincent-Shih/braid/compare/v0.6.4...HEAD
[0.6.4]: https://github.com/Vincent-Shih/braid/compare/v0.6.3...v0.6.4
[0.6.3]: https://github.com/Vincent-Shih/braid/compare/v0.6.2...v0.6.3
[0.6.2]: https://github.com/Vincent-Shih/braid/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/Vincent-Shih/braid/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/Vincent-Shih/braid/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Vincent-Shih/braid/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/Vincent-Shih/braid/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Vincent-Shih/braid/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Vincent-Shih/braid/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/Vincent-Shih/braid/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/Vincent-Shih/braid/releases/tag/v0.1.0
