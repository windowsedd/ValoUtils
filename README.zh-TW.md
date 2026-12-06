<p align="center">
  <img src="assets/readme/hero.webp" alt="ValoUtils：選角階段的即時對戰頁面" width="100%">
</p>

<p align="center">
  <a href="https://github.com/windowsedd/ValoUtils/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/windowsedd/ValoUtils?style=flat-square&color=FF4655&labelColor=0E1419"></a>
  <a href="https://github.com/windowsedd/ValoUtils/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/windowsedd/ValoUtils/build.yml?style=flat-square&labelColor=0E1419"></a>
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11-0E1419?style=flat-square">
  <img alt="Stack" src="https://img.shields.io/badge/Tauri%202-React%2019-FF4655?style=flat-square&labelColor=0E1419">
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>繁體中文</strong>
</p>

ValoUtils 是一款非官方的 Windows 版 VALORANT 輔助程式。它會顯示你的隊友與對手、保存對戰紀錄與聊天內容、在遊戲聊天中執行機器人指令，還能把遊戲設定存成設定檔，隨時還原或分享。

它直接使用電腦上已登入的 Riot Client，不需要 ValoUtils 帳號，也絕不會要求你的 Riot 密碼。

**[下載最新版本 →](https://github.com/windowsedd/ValoUtils/releases/latest)**

> 截圖中的玩家與資料皆為虛構。

## 功能

### 即時對戰

<img src="assets/readme/live.webp" alt="選角階段的即時對戰" width="100%">

- 隊伍、選角與對戰中每位玩家的牌位、積分、最高牌位、等級、近期 K/D、勝率、ACS 與連勝或連敗。
- 自動偵測並標色組隊玩家，最近 10 場對戰遇過的玩家也會標示出來。
- 選角時可看到誰秒選、誰還在選，以及剩餘時間；**鎖定順序**分頁會列出每次鎖定與花費的時間。
- 點開任一玩家可查看各賽季牌位、造型與近期對戰，每場對戰都能展開完整計分板。

### 對戰紀錄

<img src="assets/readme/matches.webp" alt="展開計分板的對戰紀錄" width="100%">

- 完整的對戰紀錄，每頁 20 場，可依日期、K/D、擊殺、ACS 或勝負排序。
- 每場對戰都有完整計分板：你的數據、命中部位、依隊伍分組並標示組隊的所有玩家、對槍紀錄，以及在地圖上逐回合重播的擊殺時間軸。
- 可選用 AI 分析對戰（只會送出匿名數據，絕不包含玩家名稱）。
- 已結束的對戰會保存 60 天，下次開啟不必重新下載。

### 聊天與好友

<img src="assets/readme/chat.webp" alt="與好友聊天" width="100%">

- 隊伍、隊伍內、全體聊天與私訊集中在同一處，支援翻譯，並可直接邀請或查看玩家資料。
- 可保存對戰聊天（預設關閉），之後在**紀錄**中搭配該場計分板回顧。
- 好友清單會顯示即時狀態、地圖與比分。為好友加上星號後，對方的對戰開始或結束時會通知你，也可選擇在結束後私訊或邀請對方。
- 可在同一網路或透過 Tailscale 用手機聊天（預設關閉）。

### 遊戲內機器人

<img src="assets/readme/bot.webp" alt="設有自訂指令的遊戲內機器人頁面" width="100%">

- 在遊戲聊天輸入 `/who`、`/rr`、`/last`、`/met` 或 `/help`，ValoUtils 會以「ValoUtils Bot」好友的身分私下回覆你。
- 自訂指令（或加入 `.me` 這類預設指令來查看自己的即時數據），以及在選角、對戰開始與結束時自動送出的訊息；可使用即時變數（`{{my_rank}}`、`{{enemy_team_kd}}` 等）與 AI 產生的文字。
- `/rage <玩家>` 會替你冷靜地回應情緒失控的隊友或對手。
- 隊伍工具：建立或加入隊伍代碼、離開隊伍、退出選角。

### 設定、更新與其他

<p>
  <img src="assets/readme/settings.webp" alt="設定" width="49%">
  <img src="assets/readme/about.webp" alt="含更新開關的關於頁面" width="49%">
</p>

- **設定檔：**儲存完整的 VALORANT 設定、比較並還原，也能用 10 字元代碼分享（有效 90 天）。準星代碼與 AI 準星產生器在「工具」中。
- **戰績、商店、戰令與 Bloomline：**各賽季牌位、每日商店與夜市、戰令進度、特務成長。
- **AI 代理程式（MCP）：**讓 Claude、Cursor 等 AI 工具透過本機、受權杖保護的伺服器讀取你的數據與對戰（預設關閉）。
- **系統匣、開機啟動與螢幕：**關閉視窗後在系統匣繼續執行、登入 Windows 時自動開啟、選擇開啟的螢幕。
- **更新：**經簽章驗證的自動更新，可選擇加入 Beta 頻道（在「關於」頁面）。
- 支援 English、한국어 與繁體中文。

## 安裝

1. 從 [Releases](https://github.com/windowsedd/ValoUtils/releases/latest) 下載 `ValoUtils_x.x.x_x64-setup.exe`。只會安裝給目前使用者，不需要系統管理員權限。
2. 安裝程式沒有 Authenticode 簽章，第一次執行時 Windows SmartScreen 可能會警告。請選擇**其他資訊 → 仍要執行**。之後的更新會由程式自行驗證。
3. 開啟 ValoUtils。如果 Riot Client 還沒開，請使用**使用 XMPP 轉送啟動**，聊天、上線狀態與機器人功能都需要它。

**需求：**Windows 10 或 11（x64）以及 Riot Client。還原設定檔前請先關閉 VALORANT，Riot Client 會在下次啟動遊戲時套用設定。

## 隱私

- 你的資料都保存在電腦上的 `%APPDATA%\ValoUtils`：設定、設定檔、保存的聊天與對戰資料庫（`matches.db`）。記錄檔位於 `%LOCALAPPDATA%\com.windowsedd.valoutils\logs`。
- ValoUtils 只會與你電腦上的 Riot Client、Riot 遊戲服務溝通，並從 valorant-api.com 下載公開的遊戲圖片。
- 程式會傳送匿名使用事件到 Aptabase，可在**設定 → 一般 → 隱私**關閉。
- 只有在你使用相關功能時，文字才會離開電腦：分享設定檔（pastes.dev）、翻譯（Google、DeepL 或你的 AI 提供者），或 AI 功能（你設定的提供者）。AI 絕不會收到其他玩家的名稱。

## 連結（`valoutils://`）

安裝程式會註冊 `valoutils://` 連結。開啟連結時會啟動 ValoUtils（或切換到已開啟的視窗）並跳到對應頁面。

| 連結 | 開啟 | 從哪裡複製 |
| --- | --- | --- |
| `valoutils://crosshair?code=<代碼>&name=<名稱>` | 工具 → 準星產生器，顯示該準星 | 準星產生器的**複製連結** |
| `valoutils://player?riotId=<Name%23Tag>` 或 `?puuid=<puuid>` | 工具 → 玩家查詢，查詢該玩家 | 查詢結果的**複製玩家連結** |
| `valoutils://match?id=<對戰 ID>` | 在目前頁面上開啟該場計分板 | 聊天 → 紀錄中已保存對戰的**複製對戰連結** |

連結中的值需經過 URL 編碼（`#` 寫成 `%23`）。只有安裝了 ValoUtils 的電腦才能開啟。若 Discord 等程式無法點擊連結，可貼到瀏覽器網址列或 Windows「執行」視窗（Win + R）。玩家與對戰連結需要已登入的 Riot Client。

## 從原始碼建置

需要 [Bun](https://bun.sh)、使用 MSVC 目標的穩定版 Rust 工具鏈，以及 [Windows 版 Tauri 必要元件](https://v2.tauri.app/start/prerequisites/#windows)。

```bash
git clone https://github.com/windowsedd/ValoUtils.git
cd ValoUtils
bun install
bun run dev      # Vite 加上可熱重載的 Tauri 程式
bun run build    # 正式版 NSIS 安裝程式
```

送出 pull request 前請執行：

```bash
bun test
bun run lint
cd src-tauri
cargo clippy --all-targets -- -D warnings
cargo test --lib
```

### 更新程式簽章金鑰

`tauri.conf.json` 內含更新程式的公開金鑰，所以 `bun run build` 必須找到對應的私密金鑰才會繼續：

```text
A public key has been found, but no private key. Make sure to set `TAURI_SIGNING_PRIVATE_KEY` environment variable.
```

請在執行建置的 shell 中匯出金鑰與密碼（`.env` 只會傳給 Vite，不會傳給 Tauri CLI）：

```bash
export TAURI_SIGNING_PRIVATE_KEY="$(cat src-tauri/valoutils.key)"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
bun run build
```

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content src-tauri\valoutils.key -Raw
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
bun run build
```

安裝程式與更新簽章會輸出到 `src-tauri/target/release/bundle/nsis/`。`src-tauri/valoutils.key` 已列入 gitignore。若要用自己的金鑰簽章，請執行 `bun run tauri signer generate -w src-tauri/valoutils.key`，再把輸出的公開金鑰填入 `src-tauri/tauri.conf.json` 的 `plugins.updater.pubkey`。請勿提交私密金鑰。

### README 圖片

`assets/readme/` 中的圖片是用 [Takumi](https://www.npmjs.com/package/takumi-js) 從 2 倍解析度的 1280×800 截圖產生（每頁一張 PNG：`live`、`matches`、`chat`、`bot`、`settings`、`about`）：

```bash
bun run readme:images --shots path/to/screenshots
```

## 架構

```text
src-tauri/          Rust 後端（Tauri 2）
  src/commands/     Tauri 指令，每個功能一個模組
  src/riot/         Riot Client lockfile、本機 API 與 pd/glz 遊戲 API 用戶端
  src/xmpp/         Riot 聊天用戶端
  src/presence_proxy/  聊天、上線狀態與機器人使用的本機 XMPP 轉送
  src/match_db.rs   已結束對戰的 SQLite 快取
  src/store.rs      JSON 設定與設定檔儲存

src/                在 WebView2 中執行的 React 19 前端
  pages/            每個側邊欄項目一個頁面
  components/       計分板、即時對戰、設定與共用介面
  util/             IPC 工具、Riot 素材查詢、格式化
```

前端以 `invoke()` 呼叫 Rust 指令，並透過 `src/util/ipc.ts` 的 `listenEvent` 接收後端事件。後端讀取 Riot Client lockfile 進行驗證，經由 `127.0.0.1` 與本機用戶端溝通，再從 Riot 的 Player Data（`pd`）與 Game（`glz`）服務取得帳號與遊戲資料。設定檔會以原本的編碼格式保存，因此還原時不會遺失 ValoUtils 不認得的設定。

## 發布

### 測試正式版

依上方說明建置安裝程式。需要注意兩個檔案：

```text
src-tauri/target/release/valoutils.exe                                    程式本體
src-tauri/target/release/bundle/nsis/ValoUtils_<version>_x64-setup.exe    使用者安裝的檔案
```

直接執行 `.exe` 是最快的檢查方式；若改動涉及捷徑、解除安裝項目或原地更新，請用安裝程式測試。正式版與 `bun run dev` 有幾點不同：

- **記錄檔**會寫入 `%LOCALAPPDATA%\com.windowsedd.valoutils\logs\latest.log`（關於 → 開啟記錄檔資料夾），之前的執行會保存為帶日期的檔案。若要使用 DevTools，請開啟設定 → 進階 → 開發人員工具並重新啟動。
- **資料與平常的安裝共用**：任何版本都會讀寫 `%APPDATA%\ValoUtils` 下的檔案。測試會寫入資料的功能前，請先備份。
- **更新程式會實際運作**：啟動時與每小時檢查一次。測試時請在「關於」頁面關閉自動更新，以免被正式版取代。
- **草稿不是 `latest`**：更新程式讀取 `releases/latest/download/latest.json`，而 GitHub 不把草稿版本算作最新版本，所以檢查工作流程產生的草稿是安全的。發布後才會推送更新。

建立標籤前，請確認 `package.json`、`Cargo.toml` 與 `Cargo.lock` 的版本一致，否則發布工作流程會失敗：

```bash
bun run version:check 1.0.9
```

### 發布版本

推送 `v*` 標籤會執行發布工作流程：比對標籤與專案版本、建置並簽署安裝程式與更新檔案，然後建立 GitHub Release 草稿。在乾淨的 `master` 上執行：

```bash
bun run version 1.0.8
git push origin HEAD:master --follow-tags
```

推送到 `beta` 分支會發布持續更新的 `beta` 預覽版，Beta 頻道的使用者會收到這個版本。

## 免責聲明

ValoUtils 是非官方的第三方工具，與 Riot Games 沒有任何關聯，也未獲其認可。它使用 Riot 的非公開 API，這些 API 隨時可能變更或停止運作。還原設定檔會覆蓋目前的 VALORANT 設定，若之後可能想恢復，請先把目前的設定存成設定檔。
