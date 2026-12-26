---
sidebar_position: 3
---

# Configuration Guide

After downloading the Release, extract the zip file. It contains a `config/` directory. Simply modify the configuration files inside.

Please modify the configuration files according to your needs.

You can also use the [Config Builder](/config) to edit, validate, and export `settings.toml` and `acl.toml` online.

## 1. Main Configuration (settings.toml)

File path: `config/settings.toml`

Contains basic configurations for connecting to the TeamSpeak server, LLM provider settings, and bot behavior.

**View full configuration example**: [settings.toml](https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/examples/config/settings.toml)

### Headless Default Channel

`channel_id` in the `[headless]` section controls the initial channel the bot joins after connecting:

| Field | Type | Default | Description |
|---|---|---|---|
| `channel_id` | string | `""` | Accepts a numeric channel ID, exact channel name, or `Parent/Child` hierarchy path (escape `/` and `\` in segments as `\/` and `\\`, optional leading `/`, with case-insensitive fallback); leave empty to stay in the server default channel |

### LLM Configuration

The `[llm]` section configures an OpenAI-compatible Chat Completions endpoint:

| Field | Type | Default | Description |
|---|---|---|---|
| `api_key` | string | `""` | API key; may be empty for unauthenticated local services |
| `base_url` | string | `https://api.openai.com/v1` | API base URL; only HTTP and HTTPS are supported |
| `model` | string | `gpt-4o` | Model name |
| `omni_model` | bool | `false` | Send speech straight to a multimodal model (audio as `input_audio`, no STT; `model` must accept audio input). Replies are still text; `[headless.tts]` provides spoken replies. Audio turns take up context size and the earliest ones are dropped once the size budget is exceeded |
| `max_context_turns` | integer | `0` | Maximum conversation turns retained per session; `0` disables context |

### Web Search

The `[web_search]` section selects the search service for the `web_search` tool; restart the process after changing it.

| Field | Type | Default | Description |
|---|---|---|---|
| `provider` | string | `exa` | `exa` or `parallel`; other values cause configuration loading to fail |

To use [Parallel Search MCP](https://docs.parallel.ai/integrations/mcp/search-mcp), add or edit this section in `config/settings.toml`. No Parallel account or API key is required:

```toml
[web_search]
provider = "parallel"
```

Anonymous Parallel search uses Fast mode with server-managed search settings, so the tool accepts only `query`; `numResults` and `type` apply only to Exa. The free service has usage limits. Quota and network failures return a tool error to the model without switching providers automatically.

`web_search` is open to all users by default without extra `config/acl.toml` setup; to disable it or restrict it to specific roles, add `"web_search"` to `[default].deny_tools` and grant it selectively in `[[roles]]`. Queries are sent to the selected external search service.

### Web Fetch

`web_fetch` retrieves the body of a specific HTTP(S) URL and converts HTML to Markdown, and is open to all users by default (can be restricted via `[default].deny_tools`). Fetching accepts public destinations only: if any DNS answer is loopback, private, link-local, reserved, or a translation address, the whole fetch fails. Only same-origin redirects are followed automatically, up to five hops.

One fetch reads at most 5&nbsp;MiB of response bytes, decodes at most 100,000 characters, and returns at most 20,000 model-visible characters; truncation adds a notice. Scripts, styles, hidden nodes, and embedded objects are removed before Markdown conversion; HTML that cannot be converted safely becomes a fixed omission marker. Every result begins with a notice identifying the page content as external, untrusted data.

### Multi-Platform IM Connector Configuration

The `[[im_connectors]]` array connects external chat platforms and supports multiple instances with no public webhook domain required. Built-in platforms are `telegram` (Bot API Long Polling) and `satori` ([Satori v1](https://satori.chat/) protocol bridge compatible with QQ, WeChat, Discord, and other external bridges).

| Field | Type | Default | Description |
|---|---|---|---|
| `id` | string | required | Globally unique connector ID (ASCII letters, digits, `-`, `_` only) |
| `platform` | string | required | Platform type: `telegram` or `satori` |
| `enabled` | bool | `false` | Whether to enable this connector instance |
| `writable` | bool | `false` | Allow `send_message` or explicit cross-chat `schedule` outbound delivery to `allowed_chats` (requires non-empty `allowed_chats` when enabled) |
| `allowed_chats` | array | `[]` | Allowed chat ID allowlist (strings) |
| `allowed_users` | array | `[]` | Allowed sender ID allowlist (strings) |
| `trigger_prefixes` | array | `["!claw", "!bot"]` | Group chat trigger prefixes (DM, @bot mentions, and direct replies require no prefix) |
| `trusted_users` | array | `[]` | Trusted sender ID list (non-listed admitted users automatically use `[default]`) |
| `trusted_role` | string | `"admin"` | Role inherited by `trusted_users`: `"admin"` or a defined `[[roles]].name` in `acl.toml` |
| `bot_token` | string | `""` | Telegram Bot Token (required when `telegram` is enabled) |
| `api_base_url` | string | `https://api.telegram.org` | Telegram Bot API base URL (HTTP/HTTPS only) |
| `endpoint` | string | `""` | Satori v1 HTTP base URL, e.g. `http://127.0.0.1:5500/v1` (required when `satori` is enabled; derives `ws(s)://.../events`) |
| `token` | string | `""` | Satori access token (required when `satori` is enabled) |
| `satori_platform` | string | `""` | Optional: filter Satori upstream platform (e.g. `qq`); empty uses first `READY` login |
| `satori_self_id` | string | `""` | Optional: filter Satori bot account ID; empty uses first `READY` login |

**Security Notes**:

- Inbound admission is fail-closed: when both `allowed_chats` and `allowed_users` are empty, all external inbound messages are denied; when both are non-empty, both must match
- Proactive cross-platform sending is off by default (`writable = false`); when enabled, outbound messages are restricted to `allowed_chats` to prevent prompt injection from messaging unauthorized chats
- Decoupled role permissions: admitted users automatically use `[default]` in `acl.toml`, while `trusted_users` inherit `trusted_role` (defaults to `"admin"`, validated at startup with legacy permission fields rejected)
- Disconnection or retry of one or all IM connectors is reflected in the terminal status bar (`IM 2/2` / `IM degraded` / `IM off`) and never interrupts or restarts the TeamSpeak session

### External MCP Server Configuration

The `[[mcp_servers]]` array connects external MCP (Model Context Protocol) servers and supports multiple instances, discovering and loading external tools on demand within each conversation turn. Presence in the config enables an entry automatically; transport is inferred from `command` (local `stdio`) vs `url` (cloud `streamable-http`), with built-in 15&nbsp;s startup handshake timeout, 30&nbsp;s per-call timeout, and fault-isolated background reconnection.

**Local MCP (`stdio`) Fields**:

| Field | Type | Description |
|---|---|---|
| `name` | string | Required; globally unique server name (1–32 ASCII letters, digits, `-`, `_`) |
| `description` | string | Optional; concise server summary surfaced in `mcp_tools` `list` output |
| `command` | string | Required; single launch command parsed with POSIX shell rules, supporting leading `KEY=VAL` environment variable prefixes and quotes/escapes |

**Cloud MCP (`streamable-http`) Fields**:

| Field | Type | Description |
|---|---|---|
| `url` | string | Required; HTTP(S) endpoint URL (bare host/path auto-defaults to `https://`; server name is derived from hostname, e.g. `mcp.example.com` -> `mcp_example_com`) |
| `client_id` | string | Optional; OAuth 2.0 `client_credentials` client ID (must be paired with `client_secret`; leave both empty for unauthenticated access) |
| `client_secret` | string | Optional; OAuth 2.0 `client_credentials` client secret (must be paired with `client_id`) |

Example configuration (showing both local and cloud MCP):

```toml
[[mcp_servers]]
name = "filesystem"
description = "Read local files under a specified directory"
command = "npx -y @modelcontextprotocol/server-filesystem /tmp"

[[mcp_servers]]
url = "https://mcp.example.com/mcp"
client_id = ""
client_secret = ""
```

**Security and Authentication Notes**:

- Each entry must specify either `command` (local) or `url` (cloud), never both, and all resolved server names must be globally unique
- When `client_id` and `client_secret` are set on a cloud MCP entry, headless OAuth 2.0 `client_credentials` runs automatically (RFC 9728 Protected Resource Metadata -> RFC 8414 / OIDC Authorization Server discovery), caching Bearer tokens and refreshing automatically on expiry or HTTP 401; `client_secret`, dynamic `access_token`, and sensitive local command environment variables are redacted from logs and errors
- Cloud MCP allows public, loopback (`127.0.0.0/8`, `::1`), and private network addresses (RFC1918, IPv6 ULA) with fail-closed per-request DNS pinning and disabled redirects, while blocking unspecified (`0.0.0.0`, `::`), multicast, broadcast, and link-local addresses (including cloud metadata `169.254.169.254` and `fe80::/10`)
- External MCP tool outputs are wrapped as untrusted external data within the unified character cap, with image, audio, and embedded resource blocks replaced by short placeholders instead of base64 payloads
- Startup failure, disconnection, or call timeout on one MCP server triggers background exponential-backoff reconnection for that server only and never disrupts the TeamSpeak session, IM connectors, or other MCP servers

### Music Backend Configuration

The `[music_backend]` section controls which backend is used for music functionality:

| Value | Description |
|---|---|
| `ts3audiobot` | (Example configuration) Controls TS3AudioBot via TS private messages. Ensure the music bot's nickname is `TS3AudioBot`. |
| `tsmusicbot` | Controls [TSMusicBot](https://github.com/ZHANGTIANYAO1/teamspeak-music-bot) via TS private messages. |
| `tsbot_backend` | Controls [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot) via HTTP API. Requires setting `base_url`. |

`musicbot_name`: the music bot’s TeamSpeak nickname (substring match). That bot’s voice is **not** used for STT and is **not recorded** for voice replay; targeting it with `!replay` returns an explicit not-recorded message.

Example configuration for connecting to [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot) (v1.4+ recommended) via `tsbot_backend`:

```toml
[music_backend]
backend = "tsbot_backend"
base_url = "http://127.0.0.1:8009"
musicbot_name = "TSBot"
```

Set `base_url` to the NeteaseTSBot backend HTTP endpoint (or the reverse-proxied `/api` prefix). Multi-source search/enqueue (NetEase, QQ Music, Kugou, Bilibili, Jellyfin, yt-dlp, direct URLs, local files), share/Spotify link resolution, and saved queues follow the feature toggles enabled in NeteaseTSBot Web settings; when `audio_fx_admin_only` is enabled on NeteaseTSBot, reading `fx` still works while modifying `fx` returns 401. See [usage.md](usage.md) for the full list of supported actions.

### Reply Mode

`default_reply_mode` only takes effect when the trigger message comes from a channel or server broadcast:

- `"private"` — Reply via private message to the triggerer (default)
- `"channel"` — Reply in the current channel
- `"server"` — Server broadcast

Messages triggered via private message are always replied to via private message.
Replies triggered from voice STT follow this mode as well.

### Voice Replay

The `[voice_replay]` config section controls TeamSpeak recording-window replay. The feature toggle is enabled by default while access is restricted by default (`[admin]` has it automatically; other users require an explicit `voice_replay` grant in `acl.toml`); **restart the process** after changing config (no hot reload).

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `true` | Enable recording replay, skill, and direct commands |
| `window_secs` | integer | `30` | Recording window in seconds; valid range **1–120**; `seconds` above the window is clamped |
| `direct_commands` | array | `["!replay", "!回放"]` | Channel direct-command prefixes |

- The voice replay skill and direct commands (`!replay [N] [@Name]`) share the **same ACL**.
- **Default** `!replay`: mix-replay speakers **already recorded** over `window_secs` (default 30&nbsp;s); the bot itself is excluded. Music bots: see `musicbot_name` above.
- **Empty window**: if nobody is available to replay, the bot says so and does not play blank audio.
- Nicknames accept `<@clid|Name>` / `@clid|Name` / `@Name` / bare nick.
- Per-speaker replay is more sensitive than channel mix and is limited to `[admin]` by default; grant `voice_replay` by group or role in `acl.toml` only when needed.
- Replay works with only this switch on (listen-only); voice NL trigger still needs STT.
- Syntax and usage: [usage.md](usage.md).

### Persistent Memory

The `[memory]` section controls persistent memory and cross-platform identity mapping; disabled by default, restart after changes.

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Enable persistent memory storage and the `memory` tool |

```toml
[memory]
enabled = true
```

When enabled, memory files live under `data/` next to the executable: `data/identities.json` (cross-platform identity bindings), `data/memory/channel.md` (channel memory, up to 500 chars), `data/memory/people/<person_id>.md` (per-person profile, up to 600 chars), and `data/memory/notes/YYYY-MM-DD.md` (daily notes by local date, up to 200 chars per line, pruned automatically after 90 days). Markdown files can be edited manually and reload automatically on file changes without restart. Each turn injects only bounded channel memory and the current speaker's profile as untrusted reference facts.

### Scheduled Reminders

The `[schedule]` section controls deterministic timed reminders; disabled by default, restart after changes.

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Enable schedule storage, the background runner, and the `schedule` tool |

```toml
[schedule]
enabled = true
```

When enabled, tasks are stored in `data/schedules.json` next to the executable (up to 64 active tasks, supporting `once`, `daily`, and `weekly`). Due reminders are delivered directly as text by the background runner without triggering an LLM turn. Delivery defaults to the origin chat (TeamSpeak channel/private message or the originating IM chat), while explicit cross-chat IM delivery requires `writable = true` and a chat ID in `allowed_chats`; TeamSpeak channel reminders may optionally speak via TTS (requires `[headless.tts]` enabled and `schedule:tts` or `[admin]` permission; private reminders disallow TTS to avoid broadcasting aloud in the voice channel). One-shot tasks overdue past the 10-minute grace window expire without sending, and recurring tasks advance to the next future occurrence without replaying missed bursts.

### System Prompt

The system prompt and TTS style prompt are built into the program and are not exposed as configuration.

## 2. Permission Configuration (acl.toml)

File path: `config/acl.toml` (**optional**)

When omitted, the program applies safe built-in defaults: regular tools are open to everyone, `[admin]` matches the TeamSpeak server group `"Server Admin"`, and no external MCP permissions are granted. If the file exists with syntax errors, unknown fields, a legacy format, unknown tool names, or invalid patterns, startup fails fast with migration guidance instead of falling back silently.

**View full configuration example**: [acl.toml](https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/examples/config/acl.toml)

### Three-Section Structure & Precedence

```toml
[default]
deny_tools = []
extra_tools = []

[admin]
server_groups = ["Server Admin"]
channel_groups = []
uids = []
extra_tools = []

[[roles]]
name = "channel_mod"
server_groups = []
channel_groups = ["@default_channel_admin"]
uids = []
allow_tools = ["poke_client", "kick_client", "move_client", "voice_replay"]
can_target_admins = false
```

- `[default]`: `deny_tools` subtracts only from the built-in regular tool layer and **never** blocks permissions granted by `[admin]` or `[[roles]]`; `extra_tools` grants additional restricted tools or MCP patterns to everyone.
- `[admin]`: automatically grants all built-in tools and sub-permissions (`memory:bind`, `schedule:tts`), admin override (cancelling others' reminders and cross-session/cross-platform `send_message`), and target protection (non-admins cannot kick, ban, or move `[admin]` members); does **not** include `mcp:*` by default—external MCP must be granted explicitly.
- `[[roles]]`: custom roles identified by a unique ASCII `name` (letters, digits, `-`, `_`; cannot be `admin` or `default`) that combine `server_groups`, `channel_groups`, and `uids` to grant `allow_tools`; `can_target_admins` defaults to `false` and must be `true` to moderate `[admin]` members.
- Precedence formula: `(default regular tools - [default].deny_tools) ∪ [default].extra_tools ∪ matched [admin] / [[roles]]`.
- Matcher semantics: in `[admin]` or `[[roles]]`, leaving `uids`, `server_groups`, and `channel_groups` all empty matches nobody; matching `uids` grants the rule directly regardless of groups; otherwise every non-empty group list must match (empty lists impose no constraint).

### Group Resolution & Auto-Detection

- `server_groups` and `channel_groups` accept TeamSpeak **Regular group names** (case-insensitive, e.g. `"Server Admin"`) or **positive integer IDs** (e.g. `12` or `"12"`), ignoring Template and Query groups.
- `channel_groups` supports the built-in alias `@default_channel_admin`, resolved automatically from the server's default channel admin group on connect (rejected in `server_groups`; unknown `@...` aliases fail at startup).
- Duplicate Regular group names fail closed and emit an `error` log advising numeric IDs; unmatched group names emit a `warn` log listing all available Regular groups and IDs.
- Before connecting to TeamSpeak and syncing the group catalog, all group-based rules fail closed and only `uids` rules can match.

### Available Skill Names

Regular tools are open to everyone by default (still gated by their feature switches in `settings.toml`), while moderation, high-impact sub-permissions, and external MCP are denied by default. Startup static validation rejects typos, unknown tool names, bare `*`, bare `mcp_tools`, and malformed `mcp:` patterns.

| Skill / Permission | Default | Description |
|---|---|---|
| `get_client_info` | Open by default | Get online user details and list |
| `music_control` | Open by default | Music control (requires `[music_backend]`) |
| `web_search` | Open by default | Search the web for current information |
| `web_fetch` | Open by default | Fetch a public HTTP(S) URL body as Markdown |
| `send_message` | Open (scoped) | Non-admins are limited to current-session replies; `[admin]` can send cross-session or via `writable` IM connectors |
| `memory` | Open (personal) | Read and write persistent memory (requires `[memory]`; cross-platform binding and editing others' profiles require `memory:bind`) |
| `schedule` | Open (personal text) | Add, list, and cancel own text reminders (requires `[schedule]`; TTS requires `schedule:tts`, listing or cancelling others' requires `[admin]`) |
| `poke_client` | Denied by default | Poke a user |
| `kick_client` | Denied by default | Kick a user (subject to `[admin]` target protection) |
| `ban_client` | Denied by default | Ban a user (subject to `[admin]` target protection) |
| `move_client` | Denied by default | Move a user to a specified channel (subject to `[admin]` target protection) |
| `voice_replay` | Denied by default | Voice window replay (shared by `!replay [N] [@Name]` and the tool); per-speaker replay is sensitive |
| `memory:bind` | Denied by default | Includes `memory` plus cross-platform identity binding (`bind_identity`) and editing others' profiles (automatic for `[admin]`) |
| `schedule:tts` | Denied by default | Includes `schedule` plus TeamSpeak channel voice TTS delivery when `[headless.tts]` is enabled (automatic for `[admin]`) |
| `mcp_tools` | Denied (via `mcp:` patterns only) | External MCP catalog and on-demand loader (bare `mcp_tools` is invalid in ACL; exposed automatically when granted `mcp:*`, `mcp:<server>:*`, or `mcp:<server>:<raw_tool>`, **not** included in `[admin]`) |

### IM Connector Permissions & Cross-Platform Behavior

- When no `[[im_connectors]]` instances are enabled, the program runs TeamSpeak routing only and displays `IM off`; TeamSpeak-only tools (`kick_client`, `ban_client`, `move_client`, `voice_replay`) explicitly return an unsupported error in external IM contexts.
- Admitted external IM users automatically evaluate under `[default]` without any TeamSpeak group mapping; senders matching `trusted_users` inherit `trusted_role` (defaults to `"admin"`, or any defined `[[roles]].name` in `acl.toml`, validated at startup).

### External MCP Permission Isolation

External MCP tools are denied to everyone by default (including `[admin]`); grant access explicitly in `[admin].extra_tools`, `[[roles]].allow_tools`, or `[default].extra_tools` using three patterns:

- `mcp:*`: allow all tools from all configured MCP servers
- `mcp:<server>:*`: allow all tools from the specified MCP server (`<server>` is `name` for local MCP such as `mcp:filesystem:*`, or the hostname-derived name for cloud MCP such as `mcp:mcp_example_com:*` for `mcp.example.com`)
- `mcp:<server>:<raw_tool>`: allow only a single tool from the specified MCP server (`<raw_tool>` is the server's original tool name)

For high-privilege MCP servers, prefer binding a dedicated `[[roles]]` entry with explicit `uids` rather than broad server groups. Whenever a caller matches any pattern above, the resident `mcp_tools` entry is exposed automatically; within a turn, the model lists and loads authorized tools on demand before invoking them, with ACL re-checked at every stage.
