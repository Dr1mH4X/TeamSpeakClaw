---
sidebar_position: 4
---

# User Guide

## Starting the Bot

After configuring `settings.toml` (and optionally `acl.toml`), run the program directly:

```bash
./teamspeakclaw
```

If configured correctly, an interactive terminal shows startup phases, connection state, and a bottom status bar. `auto` mode falls back to plain logs for non-interactive output. Use `--ui plain` to disable the dynamic activity area explicitly.

```
INFO Starting TeamSpeakClaw v0.x.x
INFO Bot ready. Listening for TeamSpeak + 1 IM connector(s) events.
```

At this point, the bot should be connected to your TeamSpeak server.

## Command Line Options

- `--log-level <LEVEL>`: Set the console log level (error, warn, info, debug, trace). Default is `info`.
- `--ui <MODE>`: Set the terminal interface mode. `auto` or `plain`.

## Interaction Methods

You can interact with the bot in the following ways:

1.  **Channel Chat**: Send a message in the channel using a trigger prefix.
    -   Default Prefixes: `!tsclaw`, `!bot`, `@TSClaw`
    -   Example: `!bot Play Nocturne by Jay Chou`

2.  **Private Chat**: Double-click the bot to start a private conversation.
    -   Private messages usually do not require a prefix (depending on the `respond_to_private` setting).
    -   Example: `How long has the person named User123 been online on the server`

3.  **Headless Voice Mode**: After enabling Headless service, you can interact with the bot directly via voice.
    -   If a wake word is configured, say the wake word first, then your command; within `window_secs` (default 10&nbsp;s) after waking you can keep talking without waking again; saying the wake word again while the bot is speaking interrupts the current reply and handles that sentence instead, while extra speech without the wake word is dropped during playback
    -   The bot will reply via voice (requires TTS configuration)
    -   Example: (Say) `Hey Claw, play Nocturne by Jay Chou`
    -   **Without STT and omni**: spoken natural-language triggers are unavailable; text chat and direct commands still work

4.  **Voice Replay** (Enabled by default; set `enabled = false` in config to turn it off, **restart** after changes):

    **Prerequisites**
    - Grant `voice_replay` to the needed groups or roles in `acl.toml` (`[admin]` has it automatically; other users are denied by default).
    - Replay **after humans have spoken** in the channel; an empty recording window has nothing useful to play.

    | Direct command | Meaning |
    |---|---|
    | `!replay` | Mix-replay recorded speakers over `window_secs` (default 30&nbsp;s) |
    | `!replay 30` | Explicit 30&nbsp;s (still clamped to `window_secs`) |
    | `!replay 10` | Replay about 10&nbsp;s |
    | `!replay @Alice` | Replay one speaker (exact first, then longest match) |
    | `!replay @Alice Smith 10` | Nickname with spaces + seconds (N before or after the name) |
    | `!replay 10 @Alice` | **Valid**: seconds first + `@Name` |

    - Only **`!replay [N] [@Name]`** is valid; seconds **0–120** or you get an error.
    - Anything else (e.g. `stop` / `status`) errors: `illegal command '…'; use !replay [N] [@Name]`.

    - Nicknames accept TS insert formats: `<@clid|Name>`, `@clid|Name`, `@Name`, or bare nick.
    - Just `!replay` or `!replay @Name`; the `replay` result includes a `speakers` list for the window.
    - Ambiguous or unknown nickname: returns **candidates**; never picks arbitrarily.
    - Empty window: the bot replies `no speakers in the last Ns recording window` (no blank audio is played).
    - Whether music bots are recorded is described under `musicbot_name` in the configuration guide.
    - **ACL**: direct commands and the skill share `voice_replay`; denial text is `voice_replay denied by ACL`.
    - **Privacy**: per-speaker replay is more sensitive than channel mix; tighten via ACL.
    - `buffered_ms` = actual playback duration (not a padded full window when the ring is young).

5.  **Multi-Platform IM Connectors** (Optional): Configure `[[im_connectors]]` (Telegram or Satori bridge) in `settings.toml` to interact via private or group chats on those platforms.

## Available Skills

The bot currently supports the following skills (depending on your permission configuration):

### Voice Replay

Natural-language examples: “What did they just say?”, “Replay that”, “Replay Alice for the last 10 seconds”.

Skill arguments (`action` is required):

| Field | Type | Description |
|---|---|---|
| `action` | string | Must be `replay` |
| `seconds` | integer | Optional; legal **0–120** (error if out of range), then clamped to `window_secs` |
| `speaker` | string | Optional; nickname in the window (exact / longest match) |

### Music Control

TeamSpeakClaw supports three music backends:

Set `musicbot_name` in `settings.toml` (default `TS3AudioBot`).

**Mode 1: ts3audiobot (Example configuration)**

The bot controls [TS3AudioBot](https://github.com/Splamy/TS3AudioBot) via TS private messages.

| Supported actions | Description |
|---|---|
| `ts_play` / `play` | Play a song (search by name) |
| `ts_add` | Add song to next |
| `ts_gedan` / `ts_gedanid` | Playlist by name / ID |
| `ts_playid` / `ts_addid` | Play / add by ID |
| `next` | Next track |
| `stop` | Stop / pause |
| `ts_mode` | Playback mode (0=seq, 1=seq loop, 2=shuffle, 3=shuffle loop) |
| `ts_login` | Login for VIP music (scan QR code) |

**Mode 2: tsmusicbot**

The bot controls [TSMusicBot](https://github.com/ZHANGTIANYAO1/teamspeak-music-bot) via TS private messages.

| Supported actions | Description |
|---|---|
| `play` | Play a song |
| `add` | Add to queue |
| `search` | Search and play |
| `playlist` | Load playlist |
| `pause` / `resume` | Pause / resume |
| `next` / `skip` | Next track |
| `previous` / `prev` | Previous track |
| `stop` | Stop |
| `vol` / `volume` | Volume (0–100) |
| `mode` | Playback mode (seq/loop/random/rloop) |
| `queue` | View queue |
| `now` | Current track info |
| `fm` | Radio mode |

**Mode 3: tsbot_backend**

Controls [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot) via HTTP API. Requires `backend = "tsbot_backend"` and `base_url` in `settings.toml`.

| Supported actions | Description |
|---|---|
| `status` / `features` | Inspect current playback state and enabled sources/features |
| `play` / `pause` / `stop` / `next` / `previous` / `skip` | Playback control |
| `seek` | Seek to time (seconds) |
| `search` | Multi-source search (`netease`/`qqmusic`/`bilibili`/`kugou`/`jellyfin`/`ytdlp`/`local`) |
| `queue_netease` / `queue_qqmusic` | Enqueue from NetEase Music (all quality levels) and QQ Music (`m4a`/`128`/`320`) |
| `queue_bilibili` / `queue_bilibili_collection` | Enqueue Bilibili videos (including all multi-P parts) and collections/favorites |
| `queue_kugou` / `queue_jellyfin` | Enqueue from Kugou Music and Jellyfin libraries |
| `queue_ytdlp` / `queue_url` / `queue_local` | Enqueue via `yt-dlp` URLs/playlists, direct audio/radio URLs, and local files |
| `resolve_share` | Resolve and optionally enqueue platform share/short links, playlists, and Spotify links |
| `queue_list` / `queue_play` / `queue_remove` / `queue_clear` | List, jump to, remove from, or clear the playback queue |
| `queue_deduplicate` / `queue_shuffle_order` | Deduplicate or shuffle the current queue order |
| `saved_queues` / `save_queue` / `load_saved_queue` / `delete_saved_queue` | List, save, load, and delete saved queue snapshots |
| `history` / `history_stats` / `replay_history` / `lyrics` | Playback history, listening stats, history replay, and lyrics lookup |
| `repeat` / `shuffle` | Repeat mode (`none`/`once`/`all`/`one`) and shuffle toggle |
| `volume` | Volume percentage (0–200) |
| `fx` | Inspect or set audio effects (`pan`/`width`/`swap`/`bass`/`reverb` and `fx_preset`) |
| `sleep_timer` | Inspect, set, or cancel the sleep timer (`off`/`after_track`/`minutes`) |

### Administration

- **Kick Client**: "Kick UserA from the server"
- **Ban Client**: "Ban UserB for 10 minutes"
- **Move Client**: "Move UserA to channel 12"

### Communication

- **Poke Client**: "Poke UserA"
- **Send Message**: "Send a private message to UserA saying hello" (non-admins are limited to current-session replies; proactive cross-session or cross-platform sending requires `[admin]`)

### Information Query

- **Client Info**: "Show detailed info for UserA"
- **Web Search**: "Search for today's latest news"

### Persistent Memory

Available to everyone by default after enabling `[memory]` in `settings.toml` (unless restricted via `[default].deny_tools`):

- **Save preferences or facts**: "Remember that I raid every Friday at 9 PM", "Save channel note: check mic before gaming"
- **Search history**: "Search notes from the last server migration"
- **Bind cross-platform identities** (requires `memory:bind` or `[admin]`): "Link my TeamSpeak account and Telegram account as the same person"

### Scheduled Reminders

Available to everyone by default after enabling `[schedule]` in `settings.toml` (unless restricted via `[default].deny_tools`):

- **One-shot or recurring reminders**: "Remind everyone about the meeting in 10 minutes", "Remind the channel about the raid every day at 9 PM"
- **List and cancel**: "List active reminders", "Cancel that reminder"
- **Voice TTS reminders** (TeamSpeak channel reminders only; requires `[headless.tts]` enabled and `schedule:tts` or `[admin]`): "Announce by voice to drink water in 30 minutes"

## FAQ

- **The bot is not responding?**
    - Check if you are using the correct prefix.
    - Check the background logs for any error messages.
    - Verify that your LLM API Key is correct and has sufficient balance.

- **Message: "Permission Denied"?**
    - Check `config/acl.toml` (or built-in defaults) to ensure the tool is not listed in `[default].deny_tools` and that your TeamSpeak group name/ID or UID matches `[admin]` or a `[[roles]]` entry (for external IM, check `trusted_users` and `trusted_role`). If logs report duplicate or unmatched group names, switch to the numeric group ID listed in the log.

- **Music features aren't working?**
-   ts3audiobot mode: Ensure TS3AudioBot is online and its nickname contains the `musicbot_name` value from `settings.toml` (default `TS3AudioBot`).
-   tsmusicbot mode: Ensure TSMusicBot is online and its nickname contains the `musicbot_name` config value.
-   tsbot_backend mode: Ensure the NeteaseTSBot backend service is running and `base_url` is correct; if a specific source, Spotify bridge, or saved queues return 403/disabled, enable the corresponding toggle in NeteaseTSBot Web settings.
