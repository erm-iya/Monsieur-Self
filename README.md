# Monsieur-Self v2 (Rust)

A fast, single-binary Telegram user-bot and inline helper panel rewritten in **Rust**.

> **Disclaimer:** Running a Telegram user-bot violates Telegram's Terms of Service and may result in temporary or permanent account restrictions. Use at your own risk.

## Highlights vs. Legacy Python v1

- **Single async binary** powered by `tokio` + `grammers-client 0.12` (MTProto).
- **Zero Flask / webhook / root port 80** — the inline helper bot runs via long polling right inside the same process.
- **Pure-Rust analog clock avatar renderer** (`src/clock.rs`) — anti-aliased radial dial or custom dimmed background image, no `matplotlib` or `numpy`.
- **Safe command parser** (`src/parser.rs`) — strict configurable prefix (`.` by default) supporting both English and Persian commands so normal messages never trigger actions by accident.
- **Modern integrations** — Gemini REST API (`x-goog-api-key` header, configurable model), **local PNG QR generation**, and **IANA RDAP WHOIS** lookup (replacing dead `MTproto.in` endpoints).
- **Atomic JSON state store** (`temp file + rename`) with full backwards compatibility for legacy `"on"`/`"off"` flags.
- **Real 4×4 Tic-Tac-Toe** (`src/xo.rs`) with row/column/diagonal win detection, draw detection, turn locking, and rematch support.
- **Safe process restart** via internal `watch` channel (replaces `os.system("kill -9")`).

The original Python scripts are preserved for reference in [`legacy/`](legacy/).

## Architecture

```mermaid
flowchart LR
    TG[Telegram MTProto] <--> UB[userbot.rs]
    UB --> CMD[commands.rs / parser.rs]
    UB --> AUTO[automation.rs / clock.rs]
    CMD --> GM[gemini.rs]
    CMD --> TL[tools.rs: QR / RDAP / sysinfo]
    TGBOT[Telegram Bot API] <--> HB[helper_bot.rs / xo.rs]
    CMD <--> ST[(Atomic StateStore)]
    AUTO <--> ST
    HB <--> ST
```

## Quick Start

### 1. Configure

Copy the templates and fill in your credentials (`config.toml` and `.env` are gitignored):

```bash
cp config.example.toml config.toml
cp .env.example .env
```

- Obtain `api_id` and `api_hash` from [my.telegram.org](https://my.telegram.org).
- *(Optional)* Create a helper bot with [@BotFather](https://t.me/BotFather), enable inline mode via `/setinline`, and set `[bot].token`, `[bot].username`, and `[bot].admin_users`.
- *(Optional)* Get a Gemini API key from [Google AI Studio](https://aistudio.google.com/app/apikey).

### 2. Validate & Run

```bash
# Validate config.toml / env overrides and initialize state
cargo run --release -- --check

# Start the user-bot (and helper bot if token is configured)
cargo run --release
```

On the first run, the CLI prompts interactively for your phone number, Telegram login code, and optional 2FA password. The session is stored at `runtime/monsieur.session` — **never share this file**.

## Command Reference

All commands use the configured prefix (default `.`), except `#<keyword>` note shortcuts.

### Core
| Command | Persian Alias | Description |
| :--- | :--- | :--- |
| `.help` | `.راهنما` | Show status summary and command reference |
| `.robot` | `.ربات` | Confirm the user-bot is online |
| `.ping` | `.پینگ` | Measure message edit RTT and uptime |
| `.stats` | `.آمار` | Show process RAM, system RAM, CPU, and uptime |
| `.panel` | `.پنل` | Open the inline control panel via helper bot |
| `.xo` | `.دوز` | Start a 4×4 Tic-Tac-Toe game via helper bot |
| `.restart` | `.ریستارت` | Gracefully reconnect and reload config |

### AI, AFK & Notes
| Command | Persian Alias | Description |
| :--- | :--- | :--- |
| `.ask <prompt>` | `.بپرس` | Query Google Gemini (`gemini-flash-latest` default) |
| `.afk [reason]` | `.افک` | Enable AFK auto-reply for DMs and mentions |
| `.save <key> [text]` | `.ذخیره` | Save a note from text or replied message |
| `#<key>` | — | Replace outgoing shortcut with saved note |
| `.notes` | `.نوت ها` | List saved note keys |
| `.delnote <key>` | `.حذف نوت` | Delete a saved note |

### Profile Automation & Modes
| Command | Description |
| :--- | :--- |
| `.timename on\|off` | Auto-update last name with stylized clock |
| `.timebio on\|off` | Auto-update bio using `profile.bio_template` |
| `.timeprofile on\|off` | Render & upload analog clock profile photo every minute |
| `.timecrush on\|off` | Ping crush list at `HH:MM` when `H == M` |
| `.comment on\|off` | Auto-reply on forwarded channel posts |
| `.commenttext <text>` | Set the auto-comment text |
| `.<mode> on\|off` | Toggle `hashtag`, `bold`, `italic`, `delete`, `code`, `underline`, `reverse`, `part`, `mention`, `spoiler` |
| `.<action> on\|off` | Toggle `typing`, `game`, `voice`, `video`, `sticker` |

### Lists, Group Moderation & Tools
| Command | Persian Alias | Description |
| :--- | :--- | :--- |
| `.addcrush` / `.delcrush` / `.listcrush` | `.افزودن کراش` / `.حذف کراش` / `.لیست کراش` | Manage crush auto-react & forward list |
| `.addenemy` / `.delenemy` / `.listenemy` | `.افزودن انمی` / `.حذف انمی` / `.لیست انمی` | Manage enemy DM auto-delete list |
| `.tagall` / `.tagadmins` / `.report` | `.تگ` / `.تگ ادمین` / `.گزارش` | Mention group members or admins |
| `.clean <n>` | `.حذف <n>` | Delete up to `limits.max_clean_count` recent messages |
| `.pin` / `.unpin` / `.ban` | `.پین` / `.آن پین` / `.بن` | Pin, unpin, or kick/ban a user |
| `.voicecall <mins> [title]` | `.ویس کال` | Schedule a group voice call via MTProto |
| `.info [id/@user]` | `.اطلاعات` | Inspect user profile details |
| `.status` / `.sessions` | `.وضعیت` / `.نشست` | Dialog totals and active authorizations |
| `.qrcode <text>` | `.کیو آر کد` | Generate a local PNG QR code |
| `.whois <domain>` | `.هویز` | Query public IANA RDAP records |
| `.translate [lang]` | `.مترجم` | Translate replied text (Gemini or MyMemory fallback) |
| `.download` | `.دانلود` | Save replied media to `log_channel_id` or Saved Messages |
| `.findtext <word>` | `.پیدا کردن متن` | Forward matching chat messages to Saved Messages |
| `.sendmessage <mins>` | `.ارسال پیام` | Schedule replied message text |
| `.myphone` / `.screenshot` / `.whisper <text>` | `.شماره من` / `.اسکرین شات` / `.نجوا` | Contact share, screenshot notification, `@whisperbot` |
| `.dice <1-6>` / `.fun <mode>` / `.heart` | `.تاس` / `.فان` / `.قلب` | Fun animations (`love`, `oclock`, `star`, `snow`) |
| `.spam <text> <n>` / `.flood <text> <n>` | `.اسپم` / `.فلود` | Rate-limited repeat/flood (capped by `[limits]`) |

## Removed Legacy Features
- `voicecallplay` (`py-tgcalls`) was intentionally removed in v2.
- Dead `MTproto.in` endpoints (`checker`, `gamee`, `captcha`) and `google_play_scraper` were dropped; `qrcode` and `whois` were replaced with local PNG generation and RDAP.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

## License

MIT
