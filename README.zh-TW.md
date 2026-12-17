<div align="center">
  <img src="docs/img/icon.png" alt="Braid" width="120" height="120">
  <h1>Braid</h1>
  <p><b>快速的原生 Git 圖形介面，附彩色提交圖。</b><br>
  以 Rust 與 <a href="https://www.gpui.rs/">GPUI</a> 打造。支援 macOS、Windows、Linux，Intel/AMD 與 ARM 皆可。</p>
  <p>
    <a href="../../releases/latest"><img src="https://img.shields.io/github/v/release/Vincent-Shih/braid?label=version&style=flat-square" alt="Version"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square" alt="License"></a>
    <img src="https://img.shields.io/badge/platforms-macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-lightgrey?style=flat-square" alt="Platforms">
    <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-orange?style=flat-square" alt="Rust and GPUI">
    <a href="../../actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Vincent-Shih/braid/ci.yml?branch=main&style=flat-square&label=ci" alt="CI"></a>
  </p>
  <p><a href="https://vincent-shih.github.io/braid/zh-TW/"><b>官方網站</b></a> · <a href="../../releases/latest"><b>下載</b></a> · <a href="#安裝">安裝</a> · <a href="CHANGELOG.md">更新紀錄</a> · <a href="#從原始碼編譯">從原始碼編譯</a> · <a href="README.md">English</a></p>
</div>

<p align="center">
  <img src="docs/img/hero.png" alt="Braid 顯示含分支、標籤與遠端的提交圖" width="1000">
</p>

## 功能

- **看得懂的提交圖**：彩色分線、流暢的合併曲線，以及玻璃質感的徽章，標示本機分支、遠端、標籤與 `HEAD`。主幹固定在第一條線，合併提交會變淡，分支與它的遠端副本合併成同一個徽章，標題列上還可一鍵切換 **Date（時間排序）／Topo（拓撲分組）** 並自動記住偏好設定。
- **日常 Git 一鍵完成**：fetch、pull、push、checkout（包含遠端分支與單一提交）、建立與刪除分支和標籤（建立標籤可一步勾選 **Create & Push**，也可對圖上有標籤的提交直接右鍵 **Push tag**）、merge、rebase、cherry-pick、revert、reset、stash、stage、unstage、discard，以及可多行說明與 amend 的 commit。
- **在程式內解決合併衝突**：*我方*與*對方*並排顯示。可選用任一邊、兩邊都要、兩邊反序，或手動編輯結果，一鍵加入暫存，再對 merge、rebase、cherry-pick 或 revert 按*繼續*或*中止*。
- **直接綁定 GitHub 與 GitLab 帳號**：可同時綁定 GitHub、`gitlab.com` 與多個自架 GitLab 伺服器，在同一個可搜尋清單中瀏覽所有儲存庫，並一次勾選多個同時 clone。支援透過瀏覽器登入（GitHub 可選擇只授權公開儲存庫），自架 GitLab 則可使用個人存取權杖（Personal Access Token）。權杖存放在系統鑰匙圈、絕不寫入 `.git/config`，之後每次 fetch、pull 與 push 都會自動使用對應的帳號。
- **本機與 SSH 多選瀏覽**：可直接在原生 **Open** 對話框（`Ctrl/⌘ + O`）一次多選多個本機儲存庫，或透過 **Browse Local / SSH…** 瀏覽本機與 SSH 資料夾，直接看到 *git repo* 標示、一鍵 **Select all** 或跨資料夾多選開啟。SSH 主機連過一次就會自動記住主機與上次目錄，並可自訂名稱同步顯示於分頁與工具列。
- **用網址 Clone**：貼上 HTTPS 或 SSH 網址、選擇資料夾，儲存庫就會在新分頁開啟。電腦沒有 Git 時，Braid 會告訴你怎麼安裝。
- **更新由你決定**：有新版時 Braid 會提醒你（不強制）。隨時可從 *Braid > Check for Updates…* 手動檢查；經你同意後才會下載、核對校驗碼與簽章，並在你同意時重新啟動。用 Homebrew 或 Linux 套件安裝的，會顯示對應的更新指令。若要關閉啟動時的自動檢查，在 Braid 的設定資料夾（`~/.config/braid`，Windows 是 `%APPDATA%\braid`）建立一個空檔案 `no_update_check`。
- **多儲存庫、多分頁、新分頁最近清單與多視窗**：本機與遠端儲存庫可用分頁並排開啟，開新分頁時會直接顯示最近開過的本機／SSH 儲存庫（單擊即開，或勾選多個一次開啟）；支援拖曳排序、按 `Ctrl/⌘ + N`（或點分頁列右側 **New Window**）開全新乾淨視窗，以及右鍵搬移分頁至其他視窗，下次啟動會自動還原所有視窗與分頁。
- **差異內容不會被截斷**：過長的行可以橫向捲動，每個可捲動的區域都有捲軸。
- **全畫面搜尋與分支即時篩選**：按 `Ctrl/⌘ + F`（或點提交圖右上角的 `⌕`）可在圖右上角浮出搜尋框，即時比對並高亮度顯示全視窗文字，支援區分大小寫（`Aa`）、符合筆數顯示與快速跳轉；左側欄上方則可直接輸入關鍵字即時篩選本機／遠端分支、標籤與 Stash。
- **可收合的面板**、原生選單、完整支援中日韓輸入法（IME），以及深色主題。
- **小而快**：單一原生執行檔約 12 MB，由 GPU 繪製，一般儲存庫約佔用 120 MB 記憶體。
- **使用你已安裝的 Git**：Braid 直接呼叫你的 `git`，所以 hooks、設定與行為都和終端機一致。

## 安裝

到[最新版本](../../releases/latest)下載你的系統適用的檔案，或使用下面的指令。每個版本都附有 `SHA256SUMS` 校驗檔。

| 平台 | 架構 | 下載檔案 |
| --- | --- | --- |
| macOS 11 以上 | Apple Silicon 與 Intel（通用版） | `Braid-<版本>-macos-universal.dmg` |
| Windows 10 / 11 | x86-64、ARM64 | `Braid-<版本>-windows-<架構>-setup.exe`，或免安裝的 `.zip` |
| Linux（glibc 2.35 以上） | x86-64、ARM64 | `braid_<版本>_<架構>.deb` 或 `braid-<版本>-linux-<架構>.tar.gz` |

> Windows 安裝檔（x86_64、arm64）從 v0.1.1 開始提供。因為尚未做程式碼簽章，第一次執行時 SmartScreen 可能會警告，請選「**其他資訊 → 仍要執行**」。

你還需要在 `PATH` 中有 `git`。使用遠端儲存庫時另外需要 OpenSSH 用戶端（`ssh`）。

### macOS

用 [Homebrew](https://brew.sh) 安裝：

```bash
brew install --cask Vincent-Shih/braid/braid
```

或打開 `.dmg`，把 **Braid** 拖進「應用程式」，也可以執行：

```bash
curl -fsSL https://raw.githubusercontent.com/Vincent-Shih/braid/main/install.sh | sh
```

Braid 已用 Apple Developer ID 簽章並經 Apple 公證，可以直接開啟，不需要額外步驟。

### Windows

執行 `Braid-<版本>-windows-<架構>-setup.exe`，或解壓縮免安裝的 `.zip` 後執行 `braid.exe`。Intel/AMD 電腦選 *x86_64*，ARM 電腦選 *arm64*。若 SmartScreen 警告「未知的發行者」，請按**其他資訊 → 仍要執行**。

### Linux

<details open>
<summary><strong>Debian、Ubuntu 與衍生版</strong></summary>

```bash
sudo apt install ./braid_<版本>_amd64.deb      # ARM 請用 _arm64.deb
```

`apt` 會自動安裝 Braid 需要的函式庫。可從應用程式選單啟動，或在終端機執行 `braid`。移除用 `sudo apt remove braid`。

</details>

<details>
<summary><strong>任何發行版：安裝指令</strong></summary>

安裝到 `~/.local`（不需要 root），並加入選單項目與圖示：

```bash
curl -fsSL https://raw.githubusercontent.com/Vincent-Shih/braid/main/install.sh | sh
```

加上 `--prefix /usr/local`（搭配 `sudo`）可安裝到系統目錄，`--version 0.1.0` 指定版本，`--uninstall` 解除安裝。請確認 `~/.local/bin` 在你的 `PATH` 中。

</details>

<details>
<summary><strong>任何發行版：tarball</strong></summary>

```bash
tar xzf braid-<版本>-linux-x86_64.tar.gz       # 或 ...-aarch64.tar.gz
cd braid-<版本>-linux-x86_64
./install.sh                                    # 安裝到 ~/.local；或：sudo ./install.sh --prefix /usr/local
```

也可以直接執行解壓縮後資料夾裡的 `bin/braid`。

</details>

<details>
<summary><strong>執行需求與疑難排解</strong></summary>

Braid 透過 Vulkan 用 GPU 繪圖，可在 X11 或 Wayland 上執行，所以需要你的顯示卡有 Vulkan 驅動程式，以及下列函式庫（`.deb` 會自動安裝）：

| 發行版 | 套件 |
| --- | --- |
| Debian / Ubuntu | `git libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libx11-xcb1 libxcb1 libfontconfig1 libvulkan1 mesa-vulkan-drivers` |
| Fedora | `git libxkbcommon libxkbcommon-x11 libwayland-client libxcb fontconfig vulkan-loader mesa-vulkan-drivers` |
| Arch | `git libxkbcommon libxkbcommon-x11 wayland libxcb fontconfig vulkan-icd-loader`，再加上你顯示卡的 Vulkan 驅動（`vulkan-intel`、`vulkan-radeon` 或 `nvidia-utils`） |

- **沒有出現視窗或立刻結束**：在終端機執行 `braid` 看錯誤訊息，並用 `vulkaninfo --summary`（套件 `vulkan-tools`）確認列得出你的顯示卡。在虛擬機器裡請開啟 3D 加速，或安裝 Mesa 的軟體驅動（`mesa-vulkan-drivers`，內含 *lavapipe*）。
- **Wayland 有問題**：用 `WAYLAND_DISPLAY= braid` 強制使用 X11。
- **文字消失或變成方框**：安裝字型套件，例如中日韓文字可裝 `fonts-dejavu` 與 `fonts-noto-cjk`。
- **選單裡找不到 Braid**：執行 `update-desktop-database ~/.local/share/applications`，或登出再登入。

</details>

## 快速上手

1. 啟動 Braid，按 **Open Repositories…**（或按 `Ctrl/⌘ + O`）一次選取一個或多個本機儲存庫資料夾、按 **Browse Local / SSH…** 瀏覽本機或 SSH 目錄並勾選多個儲存庫、直接從新分頁的 **Recent Repositories** 點擊或勾選開啟、按 **Clone…**（`Ctrl/⌘ + Shift + O`），或從選單選擇 **File > Clone from My Account…** 挑選 GitHub 與 GitLab 儲存庫。也可以在命令列一次開多個，每個資料夾一個分頁：`braid ~/code/app ~/code/lib`。
2. 點一個提交可查看詳細資料與變更的檔案，點檔案可看差異。對分支、標籤、stash 或提交按右鍵有更多操作；對分支連點兩下可 checkout。
3. 用圖最上方的 **WIP** 列來 stage 變更、寫訊息並 commit，`Ctrl/⌘ + Enter` 送出提交。

### 綁定 GitHub 與 GitLab 帳號

從選單開啟 **File > Clone from My Account…**（或在 **Clone…** 對話框中按 **Choose from my accounts…**）。

1. **綁定帳號**：透過瀏覽器輸入一次性驗證碼登入 **GitHub**（可選公開與私人，或僅限公開儲存庫）或 **GitLab**（`gitlab.com`）；自架 GitLab 伺服器則可輸入主機網址並使用個人存取權杖（需具備 `read_api`、`read_repository`、`write_repository` 權限）。可同時綁定多個帳號與伺服器。
2. **搜尋並批次 Clone**：所有帳號底下有權限的儲存庫都會彙整在同一份清單中。直接輸入即可即時過濾，按 `Enter` 勾選一個或多個儲存庫，再按 `Ctrl/⌘ + Enter` 一次 clone 到指定資料夾，完成後各自開啟分頁。在清單中輸入 `sign out` 即可登出並解除綁定。

權杖保存在系統鑰匙圈中（macOS 鑰匙圈、Windows 認證管理員，或 Linux Secret Service／`libsecret-tools`），絕不寫入 `.git/config`，且只會傳送到該帳號所屬的伺服器。日後 fetch、pull 與 push 都會自動使用當初 clone 該儲存庫的帳號。

### 瀏覽本機與 SSH 遠端儲存庫

按 **Browse Local / SSH…**（或工具列上的 **Path / SSH…**）。

1. **選擇本機或 SSH 主機**：清單依序顯示 **This computer**（記住上次瀏覽的本機目錄）、已儲存的 SSH 主機（首次連線後自動記住，可自訂名稱）、`~/.ssh/config` 裡的主機與最近開啟過的儲存庫；可用自訂名稱、IP／位址或路徑即時過濾，或直接輸入 `user@host`、`user@host:/path/to/repo` 或本機資料夾路徑。點 SSH 主機旁的 **Rename**（或在瀏覽畫面按 **Name host**）即可自訂顯示名稱並同步顯示於分頁與工具列標籤，按 `×` 則可移除已儲存的主機。
2. **登入（SSH）**：自動使用金鑰與 ssh-agent。伺服器要求密碼（或金鑰密語）時，Braid 會詢問；密碼只留在記憶體，結束程式即消失。
3. **挑選一個或多個儲存庫**：會自動回到上次開啟儲存庫的目錄（或家目錄）。瀏覽資料夾並輸入過濾（例如輸入 `p` 找到 `project`），點一下或按 `Enter` 可勾選／取消勾選標示為 *git repo* 的資料夾（資料夾內有 2 個以上 repo 時也提供 **Select all** 一鍵全選，且可跨資料夾或混選本機與 SSH），最後按右下角 **Open N repos** 或 `Ctrl/⌘ + Enter` 一次以多分頁開啟；雙擊單一儲存庫則會立刻開啟。

Braid 第一次連線時會信任該主機（`StrictHostKeyChecking=accept-new`），之後若主機金鑰改變會拒絕連線。密碼登入需要 OpenSSH 8.4 以上。

### 快捷鍵

`Mod` 在 macOS 是 `⌘`，在 Windows 與 Linux 是 `Ctrl`。

| 快捷鍵 | 功能 |
| --- | --- |
| `Mod + O` | 開啟儲存庫 |
| `Mod + Shift + O` | Clone 儲存庫 |
| `Mod + N` / `Mod + Shift + W` | 開啟新視窗 / 關閉視窗 |
| `Mod + T` / `Mod + W` | 新增分頁 / 關閉分頁 |
| `Ctrl + Tab` / `Ctrl + Shift + Tab` | 下一個 / 上一個分頁 |
| `Mod + R` | 重新整理 |
| `Mod + F` | 搜尋畫面上的文字 |
| `Mod + G` / `Mod + Shift + G`（或 `F3` / `Shift + F3`） | 下一筆 / 上一筆搜尋結果 |
| `Mod + B` | 顯示或隱藏左側面板 |
| `Mod + Shift + B` | 顯示或隱藏右側詳細資料面板 |
| `Mod + Enter` | 提交（在 SSH 瀏覽器中開啟已勾選的儲存庫或目前資料夾，或在帳號清單中 clone 已勾選的儲存庫） |
| `Enter` / `Esc` | 確認 / 關閉對話框 |
| `Mod + Q` | 結束 |

### 資料存放位置

設定放在 `~/.config/braid/`（Windows 是 `%APPDATA%\braid`），內容是要還原的分頁、已儲存的 SSH 主機與自訂名稱、最近開啟的本機與遠端儲存庫、上次瀏覽的本機目錄、提交圖排序偏好與已綁定的帳號清單。刪除這個資料夾即可重置。Braid 不會儲存 SSH 密碼；GitHub 與 GitLab 權杖存放在系統鑰匙圈中，不會寫入 `.git/config`。

## 從原始碼編譯

需要較新的穩定版 [Rust](https://rustup.rs/)（專案跟隨 `stable`）與 `git`。

```bash
git clone https://github.com/Vincent-Shih/braid.git
cd braid
cargo run --release                 # 編譯並啟動
cargo run --release -- ~/code/app   # 啟動並直接開啟儲存庫
cargo test                          # 執行測試
```

各平台注意事項：

- **macOS**：需要 Xcode 與命令列工具，包含 Metal 工具鏈（`xcodebuild -downloadComponent MetalToolchain`）。
- **Linux**：需要 C 工具鏈與下列開發套件。
  ```bash
  sudo apt install build-essential pkg-config cmake clang libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
    libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libfontconfig-dev libvulkan-dev libasound2-dev libssl-dev
  ```
- **Windows**：需要 Visual Studio Build Tools，並安裝「使用 C++ 的桌面開發」工作負載。

### 打包

這些腳本以 release 模式編譯，並把安裝檔放到 `dist/`。

| 腳本 | 產出 |
| --- | --- |
| `scripts/package-macos.sh` | 通用版 `.dmg` 與 `.zip`（加參數 `native` 則只編這台機器的架構） |
| `scripts/package-linux.sh` | 這台機器架構的 `.tar.gz` 與 `.deb` |
| `scripts/package-windows.ps1` | `.zip`；若已安裝 [Inno Setup](https://jrsoftware.org/isinfo.php)，還會產生安裝程式 `.exe` |
| `scripts/make-icons.sh` | 由 `packaging/icon/braid.svg` 重新產生圖示 |
| `scripts/third-party-licenses.sh` | 重新產生 `THIRD-PARTY-LICENSES.md` |

### 發佈新版本

1. 更新 `Cargo.toml` 的 `version`，並把 [`CHANGELOG.md`](CHANGELOG.md) 的 *Unreleased* 內容移到新版本之下。
2. 在對應的機器上打包：`scripts/package-macos.sh`（設定 `SIGN_IDENTITY` 與 `NOTARY_PROFILE` 以簽章並公證）、`scripts/package-linux.sh`，Windows 則使用 *windows-build* 工作流程。
3. 為 `dist/` 裡的檔案產生 `SHA256SUMS`，替 commit 打上 tag，並建立附上這些檔案的 GitHub Release。
4. 執行 `scripts/update-tap.sh`，讓 Homebrew tap 指向新版本。

在 Actions 頁面手動啟動 *release* 工作流程，也可以在雲端完成這些步驟。[`docs/`](docs/index.html) 裡的下載頁由 GitHub Pages 提供，永遠連到最新版本。

## 參與貢獻

歡迎回報問題、提出想法與送出 Pull Request。較大的變更請先開 [issue](../../issues) 討論，送出前請先執行 `cargo test`，並在更新紀錄的 *Unreleased* 區段加一行說明。

## 授權

[MIT](LICENSE)，© 2026 Vincent Shih。

Braid 以 [GPUI](https://www.gpui.rs/) 打造，這是 [Zed](https://zed.dev) 編輯器團隊開發的 Rust UI 框架（Braid 是獨立專案，與 Zed 沒有隸屬關係）。專案也使用許多其他開源函式庫，它們的授權列在 [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md)，每個下載檔都會附上。
