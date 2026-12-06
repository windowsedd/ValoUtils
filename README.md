<p align="center">
  <img src="assets/readme/hero.webp" alt="ValoUtils: the Live Game page in agent select" width="100%">
</p>

<p align="center">
  <a href="https://github.com/windowsedd/ValoUtils/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/windowsedd/ValoUtils?style=flat-square&color=FF4655&labelColor=0E1419"></a>
  <a href="https://github.com/windowsedd/ValoUtils/actions/workflows/build.yml"><img alt="Build" src="https://img.shields.io/github/actions/workflow/status/windowsedd/ValoUtils/build.yml?style=flat-square&labelColor=0E1419"></a>
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11-0E1419?style=flat-square">
  <img alt="Stack" src="https://img.shields.io/badge/Tauri%202-React%2019-FF4655?style=flat-square&labelColor=0E1419">
</p>

<p align="center">
  <strong>English</strong> · <a href="README.zh-TW.md">繁體中文</a>
</p>

ValoUtils is an unofficial Windows companion app for VALORANT. It shows who you're playing with and against, keeps your match history and chat, runs an in-game chat bot, and saves your game settings as profiles you can restore or share.

It uses the Riot Client that is already signed in on your PC. There is no ValoUtils account, and it never asks for your Riot password.

**[Download the latest version →](https://github.com/windowsedd/ValoUtils/releases/latest)**

> Screenshots use made-up players and data.

## What it does

### Live Game

<img src="assets/readme/live.webp" alt="Live Game during agent select" width="100%">

- Every player in your party, agent select and match: rank, RR, peak rank, level, recent K/D, win rate, ACS and win or loss streaks.
- Parties are detected and coloured, and players you've met in your last 10 matches are marked.
- In agent select, see who instalocked, who is still choosing, and the time left. The **Lock order** tab lists every lock with its timing.
- Open any player for their act ranks, skins and recent matches; each match opens its full scoreboard.

### Matches

<img src="assets/readme/matches.webp" alt="Matches with a scoreboard open" width="100%">

- Your whole match history, 20 at a time, sortable by date, K/D, kills, ACS or result.
- Each match opens a full scoreboard: your stat line, accuracy, every player grouped by team with their party, duels, and a round-by-round kill timeline on the map.
- Optional AI analysis of a match (only anonymous stats are sent, never names).
- Finished matches are saved for 60 days, so they open instantly next time.

### Chat and friends

<img src="assets/readme/chat.webp" alt="Chat with a friend" width="100%">

- Party, Team and All chat plus whispers in one place, with translation and invite/profile buttons.
- Save your match chat (off by default) and read it back later in **History**, next to the match's scoreboard.
- Friends list with live status, map and score. Star a friend to be notified when their match starts or ends, and optionally whisper them or invite them once it's over.
- Chat from your phone on the same network or over Tailscale (off by default).

### In-game bot

<img src="assets/readme/bot.webp" alt="The In-game Bot page with custom commands" width="100%">

- Type commands like `/who`, `/rr`, `/last`, `/met` or `/help` in game chat; ValoUtils answers privately as the "ValoUtils Bot" friend.
- Make your own commands (or add presets such as `.me` for your live stats) and automatic messages for agent select, match start and match end, with live variables (`{{my_rank}}`, `{{enemy_team_kd}}`, …) and optional AI-written text.
- `/rage <player>` answers a tilted teammate or enemy calmly for you.
- Party tools: create or join party codes, leave a party, dodge agent select.

### Settings, updates and the rest

<p>
  <img src="assets/readme/settings.webp" alt="Settings" width="49%">
  <img src="assets/readme/about.webp" alt="About with update switches" width="49%">
</p>

- **Profiles:** save your full VALORANT settings, compare and restore them, and share one with a 10-character code (valid 90 days). Crosshair codes and an AI crosshair generator are in Tools.
- **Career, Store, Battle Pass and Bloomline:** ranks per act, daily shop and Night Market, battle pass progress, agent progression.
- **AI agents (MCP):** let Claude, Cursor and other AI tools read your stats and matches through a local, token-protected server (off by default).
- **Tray, startup and display:** keep running in the tray, open at Windows sign-in, pick the monitor.
- **Updates:** signed automatic updates, with an optional beta channel (About page).
- English, 한국어 and 繁體中文.

## Install

1. Download `ValoUtils_x.x.x_x64-setup.exe` from [Releases](https://github.com/windowsedd/ValoUtils/releases/latest). It installs for your user only; no administrator rights needed.
2. Windows SmartScreen may warn on first launch because the installer isn't Authenticode-signed. Choose **More info → Run anyway**. Updates after that are verified by the app.
3. Open ValoUtils. If the Riot Client isn't running, use **Launch with XMPP relay**; that's what lets the chat, presence and bot features work.

**Requirements:** Windows 10 or 11 (x64) and the Riot Client. Close VALORANT before restoring a settings profile; the Riot Client applies it the next time the game starts.

## Privacy

- Your data stays on your PC under `%APPDATA%\ValoUtils`: settings, profiles, saved chat and the match database (`matches.db`). Logs are in `%LOCALAPPDATA%\com.windowsedd.valoutils\logs`.
- ValoUtils talks to the Riot Client on your PC and Riot's game services, and downloads public game art from valorant-api.com.
- It sends anonymous usage events to Aptabase. Turn this off in **Settings → General → Privacy**.
- Text only leaves your PC for the features you use: a shared profile (pastes.dev), a translation (Google, DeepL or your AI provider) or an AI feature (the provider you set). AI never receives other players' names.

## Links (`valoutils://`)

The installer registers `valoutils://` links. A link opens ValoUtils, or the window already running, on the right page.

| Link | Opens | Copy it from |
| --- | --- | --- |
| `valoutils://crosshair?code=<code>&name=<label>` | Tools → Crosshair generator with that crosshair | **Copy link** in the crosshair generator |
| `valoutils://player?riotId=<Name%23Tag>` or `?puuid=<puuid>` | Tools → Player lookup for that player | **Copy player link** on a looked-up player |
| `valoutils://match?id=<match id>` | That match's scoreboard over the current page | **Copy match link** on a saved match in Chat → History |

Values are URL-encoded (`#` becomes `%23`). Links only work where ValoUtils is installed. If an app such as Discord doesn't make them clickable, paste the link into a browser address bar or the Windows Run box (Win + R). Player and match links need a signed-in Riot Client.

## Building from source

You need [Bun](https://bun.sh), a stable Rust toolchain with the MSVC target, and the [Tauri prerequisites for Windows](https://v2.tauri.app/start/prerequisites/#windows).

```bash
git clone https://github.com/windowsedd/ValoUtils.git
cd ValoUtils
bun install
bun run dev      # Vite + the Tauri app with hot reload
bun run build    # release NSIS installer
```

Checks to run before a pull request:

```bash
bun test
bun run lint
cd src-tauri
cargo clippy --all-targets -- -D warnings
cargo test --lib
```

### Updater signing key

`tauri.conf.json` embeds the updater public key, so `bun run build` stops unless it can also find the matching private key:

```text
A public key has been found, but no private key. Make sure to set `TAURI_SIGNING_PRIVATE_KEY` environment variable.
```

Export the key and its password in the shell that runs the build (a `.env` file only reaches Vite, not the Tauri CLI):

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

The installer and its updater signature land in `src-tauri/target/release/bundle/nsis/`. `src-tauri/valoutils.key` is gitignored. To sign your own builds, run `bun run tauri signer generate -w src-tauri/valoutils.key` and put the printed public key in `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`. Never commit the private key.

### README images

The images in `assets/readme/` are rendered with [Takumi](https://www.npmjs.com/package/takumi-js) from 1280×800 screenshots taken at 2× (one PNG per page: `live`, `matches`, `chat`, `bot`, `settings`, `about`):

```bash
bun run readme:images --shots path/to/screenshots
```

## Architecture

```text
src-tauri/          Rust backend (Tauri 2)
  src/commands/     Tauri commands, one module per feature
  src/riot/         Riot Client lockfile, local API, and pd/glz game API clients
  src/xmpp/         Riot chat client
  src/presence_proxy/  Local XMPP relay used by chat, presence and the bot
  src/match_db.rs   SQLite cache of finished matches
  src/store.rs      JSON settings and profile storage

src/                React 19 frontend in WebView2
  pages/            One page per sidebar entry
  components/       Scoreboards, Live Game, settings and shared UI
  util/             IPC helpers, Riot asset lookups, formatting
```

The frontend calls Rust commands with `invoke()` and listens to backend events through `listenEvent` in `src/util/ipc.ts`. The backend reads the Riot Client lockfile to authenticate, talks to the local client over `127.0.0.1`, and fetches account and game data from Riot's Player Data (`pd`) and Game (`glz`) services. Settings profiles are stored still encoded, so restoring one never drops settings ValoUtils doesn't know about.

## Releases

### Testing a production build

Build the installer as described above. Two files matter:

```text
src-tauri/target/release/valoutils.exe                                    the app
src-tauri/target/release/bundle/nsis/ValoUtils_<version>_x64-setup.exe    what users install
```

Running the bare `.exe` is the quick check; use the installer when shortcuts, the uninstall entry or updating in place matter. A release build differs from `bun run dev` in a few ways:

- **Logs** go to `%LOCALAPPDATA%\com.windowsedd.valoutils\logs\latest.log` (About → Open logs folder); earlier runs are kept as dated files. To get DevTools, turn on Settings → Advanced → Developer tools and restart.
- **Data is shared with your normal install**: everything under `%APPDATA%\ValoUtils` is read and written by any build. Back it up before testing something that writes to it.
- **The updater is live**: it checks on launch and every hour. Turn off Auto-update on the About page while testing so the build doesn't replace itself.
- **Drafts aren't `latest`**: the updater reads `releases/latest/download/latest.json`, and GitHub doesn't count draft releases, so the workflow's draft is safe to inspect. Publishing it ships the update.

Check that the version matches across `package.json`, `Cargo.toml` and `Cargo.lock` before tagging; the release workflow fails on a mismatch:

```bash
bun run version:check 1.0.9
```

### Publishing

Pushing a `v*` tag runs the release workflow: it checks the tag against the project version, builds and signs the installer and updater files, and creates a draft GitHub Release. From a clean `master`:

```bash
bun run version 1.0.8
git push origin HEAD:master --follow-tags
```

A push to the `beta` branch publishes a rolling `beta` pre-release that beta-channel users receive.

## Disclaimer

ValoUtils is an unofficial third-party tool. It is not affiliated with, endorsed by, or connected to Riot Games, and it relies on private Riot APIs that can change or stop working at any time. Restoring a profile overwrites your current VALORANT settings, so save your current setup as a profile first if you may want it back.
