mod chat;
pub mod ts3audiobot;
pub mod tsbot_http;
pub mod tsmusicbot;

use crate::config::music_backend::VALID_BACKENDS;
use crate::config::MusicBackendConfig;
use crate::tools::{Platform, Tool, UnifiedExecutionContext};
use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::info;

pub(crate) const LOAD_MODULES_ACTION: &str = "load_modules";

/// 常驻 `music_control` 承担的高频核心动作（对应 `tsbot_http::execute` 的 16 个高频动作）。
pub(crate) const CORE_ACTIONS: &[&str] = &[
    "status",
    "features",
    "play",
    "pause",
    "stop",
    "next",
    "previous",
    "skip",
    "seek",
    "search",
    "queue_netease",
    "queue_qqmusic",
    "resolve_share",
    "repeat",
    "shuffle",
    "volume",
];

fn core_schema_actions() -> Vec<&'static str> {
    let mut actions = Vec::with_capacity(CORE_ACTIONS.len() + 1);
    actions.extend_from_slice(CORE_ACTIONS);
    actions.push(LOAD_MODULES_ACTION);
    actions
}

const SOURCES_ACTIONS: &[&str] = &[
    "queue_bilibili",
    "queue_bilibili_collection",
    "queue_kugou",
    "queue_jellyfin",
    "queue_ytdlp",
    "queue_url",
    "queue_local",
];

const QUEUE_ACTIONS: &[&str] = &[
    "queue_list",
    "queue_play",
    "queue_remove",
    "queue_clear",
    "queue_deduplicate",
    "queue_shuffle_order",
];

const SAVED_QUEUES_ACTIONS: &[&str] = &[
    "saved_queues",
    "save_queue",
    "load_saved_queue",
    "delete_saved_queue",
];

const EXTRAS_ACTIONS: &[&str] = &[
    "history",
    "history_stats",
    "replay_history",
    "lyrics",
    "fx",
    "sleep_timer",
];

/// `tsbot_backend` 的按需进阶子工具分组，受 `music_control` ACL 统一门控。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub(crate) enum MusicModule {
    #[serde(rename = "music_sources")]
    Sources,
    #[serde(rename = "music_queue")]
    Queue,
    #[serde(rename = "music_saved_queues")]
    SavedQueues,
    #[serde(rename = "music_extras")]
    Extras,
}

impl MusicModule {
    pub(crate) const ALL: [Self; 4] = [Self::Sources, Self::Queue, Self::SavedQueues, Self::Extras];

    pub(crate) const NAMES: &'static [&'static str] = &[
        "music_sources",
        "music_queue",
        "music_saved_queues",
        "music_extras",
    ];

    pub(crate) fn tool_name(self) -> &'static str {
        match self {
            Self::Sources => "music_sources",
            Self::Queue => "music_queue",
            Self::SavedQueues => "music_saved_queues",
            Self::Extras => "music_extras",
        }
    }

    pub(crate) fn from_tool_name(name: &str) -> Option<Self> {
        match name {
            "music_sources" => Some(Self::Sources),
            "music_queue" => Some(Self::Queue),
            "music_saved_queues" => Some(Self::SavedQueues),
            "music_extras" => Some(Self::Extras),
            _ => None,
        }
    }

    pub(crate) fn actions(self) -> &'static [&'static str] {
        match self {
            Self::Sources => SOURCES_ACTIONS,
            Self::Queue => QUEUE_ACTIONS,
            Self::SavedQueues => SAVED_QUEUES_ACTIONS,
            Self::Extras => EXTRAS_ACTIONS,
        }
    }

    pub(crate) fn owner_of_action(action: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|module| module.actions().contains(&action))
    }

    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Sources => {
                "Enqueue tracks from Bilibili (videos/collections), Kugou, Jellyfin, yt-dlp URLs, direct audio URLs, or local files on NeteaseTSBot."
            }
            Self::Queue => {
                "Inspect and manage the NeteaseTSBot playback queue (list, jump, remove, clear, deduplicate, shuffle order). Destructive: 'queue_clear' empties the entire playback queue; only call it when the user explicitly requests clearing the queue."
            }
            Self::SavedQueues => {
                "List, save, load, and delete NeteaseTSBot saved queues. Destructive: 'delete_saved_queue' irreversibly deletes a saved queue, and 'save_queue' with overwrite=true replaces an existing saved queue with the same name (defaults to false); only delete or overwrite when the user explicitly requests it."
            }
            Self::Extras => {
                "Access NeteaseTSBot play history, listening stats, history replay, lyrics, audio FX presets, and the sleep timer."
            }
        }
    }

    pub(crate) fn parameters(self) -> Value {
        match self {
            Self::Sources => tsbot_sources_schema(),
            Self::Queue => tsbot_queue_schema(),
            Self::SavedQueues => tsbot_saved_queues_schema(),
            Self::Extras => tsbot_extras_schema(),
        }
    }

    pub(crate) fn schema(self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": self.tool_name(),
                "description": self.description(),
                "parameters": self.parameters(),
            }
        })
    }

    pub(crate) async fn execute(self, args: Value, ctx: &UnifiedExecutionContext) -> Result<Value> {
        let action = args["action"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing action"))?;
        if !self.actions().contains(&action) {
            if CORE_ACTIONS.contains(&action) || action == LOAD_MODULES_ACTION {
                anyhow::bail!(
                    "Action '{}' belongs to 'music_control', not '{}'. Call 'music_control' directly.",
                    action,
                    self.tool_name()
                );
            }
            if let Some(owner) = Self::owner_of_action(action) {
                anyhow::bail!(
                    "Action '{}' belongs to '{}' (not '{}'). Load it via music_control with {{\"action\":\"load_modules\",\"modules\":[\"{}\"]}} if needed, then call '{}'.",
                    action,
                    owner.tool_name(),
                    self.tool_name(),
                    owner.tool_name(),
                    owner.tool_name()
                );
            }
            anyhow::bail!(
                "Unknown action '{}' for '{}'. Expected one of: {}",
                action,
                self.tool_name(),
                self.actions().join(", ")
            );
        }

        let cfg = ctx
            .config
            .music_backend
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Music module called but music_backend is None"))?;
        if cfg.backend != "tsbot_backend" {
            anyhow::bail!(
                "Tool '{}' is only supported by tsbot_backend",
                self.tool_name()
            );
        }
        tsbot_http::execute(action, &args, &cfg.base_url).await
    }
}

#[derive(Debug, Deserialize)]
struct LoadModulesArgs {
    modules: Vec<MusicModule>,
}

pub(crate) fn is_tsbot_backend(cfg: Option<&MusicBackendConfig>) -> bool {
    cfg.is_some_and(|c| c.backend == "tsbot_backend")
}

/// 强类型解析 `load_modules` 参数，并按固定声明顺序去重排序。
pub(crate) fn parse_load_modules_args(args: &Value) -> Result<Vec<MusicModule>> {
    let parsed: LoadModulesArgs = serde_json::from_value(args.clone()).map_err(|err| {
        anyhow::anyhow!(
            "Invalid arguments for 'load_modules': {}. Expected non-empty 'modules' array from: {}",
            err,
            MusicModule::NAMES.join(", ")
        )
    })?;
    if parsed.modules.is_empty() {
        anyhow::bail!(
            "Parameter 'modules' must contain at least one module from: {}",
            MusicModule::NAMES.join(", ")
        );
    }
    let mut canonical = Vec::new();
    for module in MusicModule::ALL {
        if parsed.modules.contains(&module) {
            canonical.push(module);
        }
    }
    Ok(canonical)
}

pub struct MusicControl {
    backend: String,
}

impl MusicControl {
    pub fn new(cfg: Option<&MusicBackendConfig>) -> Self {
        let backend = cfg.map(|c| c.backend.as_str()).unwrap_or("");
        Self {
            backend: backend.to_string(),
        }
    }
}

#[async_trait]
impl Tool for MusicControl {
    fn name(&self) -> &'static str {
        "music_control"
    }

    fn should_register(&self) -> bool {
        VALID_BACKENDS.contains(&self.backend.as_str())
    }

    fn description(&self) -> &'static str {
        match self.backend.as_str() {
            "ts3audiobot" => "Control TS3AudioBot via chat: play, playlists, modes.",
            "tsmusicbot" => "Control TSMusicBot via chat commands.",
            "tsbot_backend" => {
                "Control music playback/search/NetEase/QQ/shares. \
                                Load via 'load_modules': \
                                music_sources (Bilibili/Kugou/Jellyfin/yt-dlp/URL/local), \
                                music_queue (queue), \
                                music_saved_queues (playlists), \
                                music_extras (history/lyrics/FX/timer)."
            }
            _ => "",
        }
    }

    fn parameters(&self) -> Value {
        match self.backend.as_str() {
            "ts3audiobot" => ts3audiobot_schema(),
            "tsmusicbot" => tsmusicbot_schema(),
            "tsbot_backend" => tsbot_core_schema(),
            _ => json!({"type": "object"}),
        }
    }

    async fn execute(&self, args: Value, ctx: &UnifiedExecutionContext) -> Result<Value> {
        let action = args["action"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing action"))?;

        let cfg =
            ctx.config.music_backend.as_ref().ok_or_else(|| {
                anyhow::anyhow!("MusicControl registered but music_backend is None")
            })?;

        match cfg.backend.as_str() {
            "tsbot_backend" => {
                if action == LOAD_MODULES_ACTION {
                    anyhow::bail!(
                        "Action 'load_modules' requires a turn tool session and cannot execute standalone"
                    );
                }
                if let Some(module) = MusicModule::owner_of_action(action) {
                    anyhow::bail!(
                        "Action '{}' belongs to the '{}' module. Call music_control with {{\"action\":\"load_modules\",\"modules\":[\"{}\"]}} first, then call '{}'.",
                        action,
                        module.tool_name(),
                        module.tool_name(),
                        module.tool_name()
                    );
                }
                if !CORE_ACTIONS.contains(&action) {
                    anyhow::bail!(
                        "Unknown action '{}' for music_control. Core actions: {}; or call action='load_modules' for advanced modules ({}).",
                        action,
                        CORE_ACTIONS.join(", "),
                        MusicModule::NAMES.join(", ")
                    );
                }
                tsbot_http::execute(action, &args, &cfg.base_url).await
            }
            "ts3audiobot" => {
                if matches!(ctx.platform, Platform::Im(_)) {
                    info!("MusicControl: IM request forwarded to TS");
                }
                ts3audiobot::execute(action, &args, ctx).await
            }
            "tsmusicbot" => {
                if matches!(ctx.platform, Platform::Im(_)) {
                    info!("MusicControl: IM request forwarded to TS");
                }
                tsmusicbot::execute(action, &args, ctx).await
            }
            other => Err(anyhow::anyhow!(
                "Unknown music backend '{}', expected one of: ts3audiobot, tsmusicbot, tsbot_backend",
                other
            )),
        }
    }
}

// ── Schema 生成器 ──────────────────────────────────────────

fn ts3audiobot_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": [
                    "play", "add", "gedan", "gedanid",
                    "playid", "addid", "mode", "login",
                    "next", "stop"
                ]
            },
            "value": {
                "type": "string",
                "description": "Song/playlist name or ID, mode (0=seq, 1=loop, 2=random, 3=rloop)."
            }
        },
        "required": ["action"]
    })
}

fn tsmusicbot_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": [
                    "play", "add", "search", "playlist",
                    "pause", "resume", "next", "skip", "previous", "prev", "stop",
                    "vol", "volume", "mode", "queue", "now", "fm"
                ]
            },
            "value": {
                "type": "string",
                "description": "Song/playlist, volume 0-100, mode (seq/loop/random/rloop)."
            },
            "keywords": {
                "type": "string",
                "description": "Search keywords (alt to value for search/play)."
            }
        },
        "required": ["action"]
    })
}

fn build_action_schema(entries: &[(&str, Value)]) -> Value {
    let mut properties = serde_json::Map::new();
    for (key, schema) in entries {
        properties.insert((*key).to_string(), schema.clone());
    }
    json!({
        "type": "object",
        "properties": Value::Object(properties),
        "required": ["action"]
    })
}

fn tsbot_core_schema() -> Value {
    build_action_schema(&[
        (
            "action",
            json!({
                "type": "string",
                "enum": core_schema_actions()
            }),
        ),
        (
            "modules",
            json!({
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "string",
                    "enum": MusicModule::NAMES
                }
            }),
        ),
        (
            "source",
            json!({
                "type": "string",
                "description": "default netease",
                "enum": tsbot_http::SEARCH_SOURCES
            }),
        ),
        (
            "keywords",
            json!({
                "type": "string",
                "description": "opt for local"
            }),
        ),
        (
            "page",
            json!({
                "type": "integer",
                "description": "default 1, not ytdlp",
                "minimum": 1
            }),
        ),
        (
            "limit",
            json!({
                "type": "integer",
                "description": "default 20",
                "minimum": 1,
                "maximum": 50
            }),
        ),
        (
            "path",
            json!({
                "type": "string",
                "description": "local subdir"
            }),
        ),
        (
            "song_id",
            json!({
                "type": "string",
                "description": "NetEase ID"
            }),
        ),
        (
            "song_mid",
            json!({
                "type": "string",
                "description": "QQ mid"
            }),
        ),
        ("album_mid", json!({"type": "string"})),
        (
            "title",
            json!({
                "type": "string",
                "description": "req for queue_*"
            }),
        ),
        ("artist", json!({"type": "string"})),
        ("album", json!({"type": "string"})),
        ("duration_ms", json!({"type": "integer"})),
        ("cover_url", json!({"type": "string"})),
        (
            "level",
            json!({
                "type": "string",
                "description": "NetEase, default auto",
                "enum": tsbot_http::NETEASE_LEVELS
            }),
        ),
        (
            "quality",
            json!({
                "type": "string",
                "description": "QQ, default 320",
                "enum": tsbot_http::QQMUSIC_QUALITIES
            }),
        ),
        ("play_now", json!({"type": "boolean"})),
        (
            "text",
            json!({
                "type": "string",
                "description": "share text/link"
            }),
        ),
        ("enqueue", json!({"type": "boolean"})),
        (
            "seek_time",
            json!({
                "type": "number",
                "description": "seconds",
                "minimum": 0
            }),
        ),
        (
            "repeat_mode",
            json!({
                "type": "string",
                "enum": tsbot_http::REPEAT_MODES
            }),
        ),
        ("shuffle_enabled", json!({"type": "boolean"})),
        (
            "volume_percent",
            json!({
                "type": "integer",
                "minimum": 0,
                "maximum": 200
            }),
        ),
    ])
}

fn tsbot_sources_schema() -> Value {
    build_action_schema(&[
        (
            "action",
            json!({
                "type": "string",
                "description": "Source enqueue action.",
                "enum": SOURCES_ACTIONS
            }),
        ),
        (
            "video_id",
            json!({
                "type": "string",
                "description": "Bilibili BV/AV ID (optionally with '?p=N') for 'queue_bilibili'."
            }),
        ),
        (
            "include_all_pages",
            json!({
                "type": "boolean",
                "description": "If true, enqueue all parts of a multi-P Bilibili video in 'queue_bilibili'."
            }),
        ),
        (
            "song_id",
            json!({
                "type": "string",
                "description": "Kugou song ID for 'queue_kugou'."
            }),
        ),
        (
            "jellyfin_item_id",
            json!({
                "type": "string",
                "description": "Jellyfin item ID for 'queue_jellyfin'."
            }),
        ),
        (
            "url",
            json!({
                "type": "string",
                "description": "HTTP(S) URL for 'queue_ytdlp', 'queue_url', or 'queue_bilibili_collection'."
            }),
        ),
        (
            "allow_playlist",
            json!({
                "type": "boolean",
                "description": "If true, expand playlist URLs in 'queue_ytdlp'."
            }),
        ),
        (
            "path",
            json!({
                "type": "string",
                "description": "Relative file or directory path inside the local library for 'queue_local'."
            }),
        ),
        (
            "recursive",
            json!({
                "type": "boolean",
                "description": "If true, enqueue subdirectories recursively in 'queue_local'."
            }),
        ),
        (
            "max_items",
            json!({
                "type": "integer",
                "description": "Maximum items (1-200) for 'queue_bilibili_collection', 'queue_ytdlp', or 'queue_local'.",
                "minimum": 1,
                "maximum": 200
            }),
        ),
        (
            "title",
            json!({
                "type": "string",
                "description": "Track or video title (required for 'queue_bilibili'; optional for other source actions)."
            }),
        ),
        (
            "artist",
            json!({
                "type": "string",
                "description": "Artist or uploader name."
            }),
        ),
        (
            "album",
            json!({
                "type": "string",
                "description": "Album name."
            }),
        ),
        (
            "duration_ms",
            json!({
                "type": "integer",
                "description": "Track duration in milliseconds."
            }),
        ),
        (
            "cover_url",
            json!({
                "type": "string",
                "description": "Cover image URL."
            }),
        ),
        (
            "play_now",
            json!({
                "type": "boolean",
                "description": "If true, play immediately instead of appending (all except 'queue_bilibili_collection')."
            }),
        ),
    ])
}

fn tsbot_queue_schema() -> Value {
    build_action_schema(&[
        (
            "action",
            json!({
                "type": "string",
                "description": "Queue action. Destructive: 'queue_clear' empties the entire playback queue; only call when the user explicitly requests it.",
                "enum": QUEUE_ACTIONS
            }),
        ),
        (
            "queue_item_id",
            json!({
                "type": "integer",
                "description": "Queue item ID for 'queue_play' or 'queue_remove'.",
                "minimum": 1
            }),
        ),
        (
            "max_items",
            json!({
                "type": "integer",
                "description": "Maximum items returned by 'queue_list' (1-200, default 50).",
                "minimum": 1,
                "maximum": 200
            }),
        ),
    ])
}

fn tsbot_saved_queues_schema() -> Value {
    build_action_schema(&[
        (
            "action",
            json!({
                "type": "string",
                "description": "Saved-queue action. Destructive: 'delete_saved_queue' irreversibly deletes a saved queue; 'save_queue' defaults overwrite=false and overwrites same-name queues only when overwrite=true. Only delete or overwrite when explicitly requested.",
                "enum": SAVED_QUEUES_ACTIONS
            }),
        ),
        (
            "saved_queue_id",
            json!({
                "type": "integer",
                "description": "Saved queue ID for 'load_saved_queue' or 'delete_saved_queue'.",
                "minimum": 1
            }),
        ),
        (
            "name",
            json!({
                "type": "string",
                "description": "Saved queue name for 'save_queue'."
            }),
        ),
        (
            "description",
            json!({
                "type": "string",
                "description": "Optional description for 'save_queue'."
            }),
        ),
        (
            "overwrite",
            json!({
                "type": "boolean",
                "description": "For 'save_queue': defaults to false. Set true only when the user explicitly asks to overwrite an existing saved queue with the same name."
            }),
        ),
        (
            "load_mode",
            json!({
                "type": "string",
                "description": "How to load a saved queue in 'load_saved_queue': 'replace' (default, replaces current queue) or 'append'.",
                "enum": tsbot_http::SAVED_QUEUE_LOAD_MODES
            }),
        ),
        (
            "auto_play",
            json!({
                "type": "boolean",
                "description": "Whether to start playback after 'load_saved_queue' (default true)."
            }),
        ),
    ])
}

fn tsbot_extras_schema() -> Value {
    build_action_schema(&[
        (
            "action",
            json!({
                "type": "string",
                "description": "History, lyrics, audio FX, or sleep timer action.",
                "enum": EXTRAS_ACTIONS
            }),
        ),
        (
            "max_items",
            json!({
                "type": "integer",
                "description": "Maximum items returned by 'history' (1-200, default 20).",
                "minimum": 1,
                "maximum": 200
            }),
        ),
        (
            "days",
            json!({
                "type": "integer",
                "description": "Lookback window in days for 'history_stats' (0 for all time, default 30).",
                "minimum": 0,
                "maximum": 3650
            }),
        ),
        (
            "history_id",
            json!({
                "type": "integer",
                "description": "History entry ID for 'replay_history'.",
                "minimum": 1
            }),
        ),
        (
            "play_now",
            json!({
                "type": "boolean",
                "description": "If true, play immediately in 'replay_history'."
            }),
        ),
        (
            "level",
            json!({
                "type": "string",
                "description": "Audio quality level for NetEase in 'replay_history' (default 'auto').",
                "enum": tsbot_http::NETEASE_LEVELS
            }),
        ),
        (
            "quality",
            json!({
                "type": "string",
                "description": "Audio quality for QQ Music in 'replay_history' (default '320').",
                "enum": tsbot_http::QQMUSIC_QUALITIES
            }),
        ),
        (
            "queue_item_id",
            json!({
                "type": "integer",
                "description": "Queue item ID for 'lyrics'.",
                "minimum": 1
            }),
        ),
        (
            "fx_pan",
            json!({
                "type": "number",
                "description": "Pan value (-1 to 1) for 'fx'."
            }),
        ),
        (
            "fx_width",
            json!({
                "type": "number",
                "description": "Stereo width for 'fx'."
            }),
        ),
        (
            "fx_swap_lr",
            json!({
                "type": "boolean",
                "description": "Swap left/right channels for 'fx'."
            }),
        ),
        (
            "fx_bass_db",
            json!({
                "type": "number",
                "description": "Bass gain in dB for 'fx'."
            }),
        ),
        (
            "fx_reverb_mix",
            json!({
                "type": "number",
                "description": "Reverb mix for 'fx'."
            }),
        ),
        (
            "fx_preset",
            json!({
                "type": "string",
                "description": "One-click audio FX preset for 'fx'. Omit all fx_* fields to read current FX.",
                "enum": tsbot_http::FX_PRESETS
            }),
        ),
        (
            "sleep_timer_mode",
            json!({
                "type": "string",
                "description": "Sleep timer mode for 'sleep_timer'. Omit to query the current sleep timer.",
                "enum": tsbot_http::SLEEP_TIMER_MODES
            }),
        ),
        (
            "sleep_timer_minutes",
            json!({
                "type": "integer",
                "description": "Duration in minutes (1-720) when sleep_timer_mode='minutes'.",
                "minimum": 1,
                "maximum": 720
            }),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AclConfig, AppConfig};
    use crate::permission::PermissionGate;
    use std::collections::BTreeSet;
    use std::sync::Arc;

    fn enum_values<'a>(schema: &'a Value, prop: &str) -> Vec<&'a str> {
        schema["properties"][prop]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect()
    }

    fn tsbot_config() -> MusicBackendConfig {
        MusicBackendConfig {
            backend: "tsbot_backend".to_string(),
            base_url: "http://127.0.0.1:8009".to_string(),
            musicbot_name: "TSBot".to_string(),
        }
    }

    fn context_with_backend(backend: Option<MusicBackendConfig>) -> UnifiedExecutionContext {
        UnifiedExecutionContext {
            platform: Platform::TeamSpeak,
            ts_adapter: None,
            connectors: None,
            caller_id: 1,
            caller_uid: String::new(),
            caller_name: "tester".to_string(),
            caller_groups: vec![],
            caller_channel_group_id: 0,
            caller_im_role: None,
            reply_target_mode: 2,
            im_origin: None,
            gate: Arc::new(PermissionGate::new(AclConfig::default())),
            config: Arc::new(AppConfig {
                music_backend: backend,
                ..AppConfig::default()
            }),
        }
    }

    #[test]
    fn tsbot_core_and_module_schemas_stay_in_sync_with_http_backend() {
        let cfg = tsbot_config();
        let tool = MusicControl::new(Some(&cfg));
        assert!(tool.should_register());
        let desc = tool.description();
        assert!(!desc.is_empty());
        for module_name in MusicModule::NAMES {
            assert!(
                desc.contains(module_name),
                "music_control description must list module '{module_name}'"
            );
        }

        let core_schema = tool.parameters();
        assert_eq!(enum_values(&core_schema, "action"), core_schema_actions());
        assert_eq!(core_schema["properties"]["modules"]["minItems"], 1);
        assert_eq!(
            core_schema["properties"]["modules"]["items"]["enum"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>(),
            MusicModule::NAMES
        );
        assert_eq!(
            enum_values(&core_schema, "source"),
            tsbot_http::SEARCH_SOURCES
        );
        assert_eq!(
            enum_values(&core_schema, "repeat_mode"),
            tsbot_http::REPEAT_MODES
        );
        assert_eq!(
            enum_values(&core_schema, "level"),
            tsbot_http::NETEASE_LEVELS
        );
        assert_eq!(
            enum_values(&core_schema, "quality"),
            tsbot_http::QQMUSIC_QUALITIES
        );

        let sources_schema = MusicModule::Sources.parameters();
        assert_eq!(enum_values(&sources_schema, "action"), SOURCES_ACTIONS);

        let queue_schema = MusicModule::Queue.parameters();
        assert_eq!(enum_values(&queue_schema, "action"), QUEUE_ACTIONS);

        let saved_schema = MusicModule::SavedQueues.parameters();
        assert_eq!(enum_values(&saved_schema, "action"), SAVED_QUEUES_ACTIONS);
        assert_eq!(
            enum_values(&saved_schema, "load_mode"),
            tsbot_http::SAVED_QUEUE_LOAD_MODES
        );

        let extras_schema = MusicModule::Extras.parameters();
        assert_eq!(enum_values(&extras_schema, "action"), EXTRAS_ACTIONS);
        assert_eq!(
            enum_values(&extras_schema, "level"),
            tsbot_http::NETEASE_LEVELS
        );
        assert_eq!(
            enum_values(&extras_schema, "quality"),
            tsbot_http::QQMUSIC_QUALITIES
        );
        assert_eq!(
            enum_values(&extras_schema, "fx_preset"),
            tsbot_http::FX_PRESETS
        );
        assert_eq!(
            enum_values(&extras_schema, "sleep_timer_mode"),
            tsbot_http::SLEEP_TIMER_MODES
        );

        // 核对常驻核心 + 4 个按需模块精确覆盖全部 39 个 tsbot_http 动作，无遗漏无重复
        let mut partitioned = Vec::new();
        partitioned.extend_from_slice(CORE_ACTIONS);
        for module in MusicModule::ALL {
            partitioned.extend_from_slice(module.actions());
        }
        let unique: BTreeSet<&str> = partitioned.iter().copied().collect();
        let expected: BTreeSet<&str> = tsbot_http::SUPPORTED_ACTIONS.iter().copied().collect();
        assert_eq!(
            partitioned.len(),
            unique.len(),
            "duplicate action across core and on-demand music modules"
        );
        assert_eq!(
            unique, expected,
            "core + on-demand music modules must exactly match tsbot_http::SUPPORTED_ACTIONS"
        );
        assert_eq!(unique.len(), 39);
    }

    #[test]
    fn resident_tsbot_music_control_schema_stays_within_budget() {
        let cfg = tsbot_config();
        let tool = MusicControl::new(Some(&cfg));
        let full_schema = json!({
            "type": "function",
            "function": {
                "name": tool.name(),
                "description": tool.description(),
                "parameters": tool.parameters(),
            }
        });
        let compact = full_schema.to_string();
        assert!(
            compact.chars().count() <= 2_500,
            "resident tsbot music_control schema grew to {} chars (budget <= 2500)",
            compact.chars().count()
        );
    }

    #[test]
    fn resident_11_tool_worst_case_schemas_stay_within_compressed_budget() {
        use crate::config::web_search::{SearchProvider, WebSearchConfig};
        use crate::config::{ImConnectorConfig, McpTransport, VoiceReplayConfig};
        use crate::mcp::{McpCallOutput, McpManager, McpServerState, McpServerStatus};
        use crate::tools::{ToolRegistry, VoiceAudioHandles};

        let mut tg = ImConnectorConfig::test_telegram("tg-main");
        tg.enabled = true;
        tg.writable = true;
        tg.allowed_chats = vec!["-1001".to_string()];

        let mut sat = ImConnectorConfig::test_satori("satori-qq");
        sat.enabled = true;
        sat.writable = true;
        sat.allowed_chats = vec!["grp-1".to_string()];

        let config = Arc::new(AppConfig {
            music_backend: Some(tsbot_config()),
            im_connectors: vec![tg, sat],
            voice_replay: VoiceReplayConfig {
                enabled: true,
                ..VoiceReplayConfig::default()
            },
            web_search: WebSearchConfig {
                provider: SearchProvider::Exa,
            },
            ..AppConfig::default()
        });
        let mock_mcp = Arc::new(McpManager::for_mock_servers(
            vec![McpServerStatus {
                name: "docs".to_string(),
                description: String::new(),
                transport: McpTransport::StreamableHttp,
                state: McpServerState::Connected,
                tool_count: 1,
                last_error: None,
            }],
            Vec::new(),
            Arc::new(|public_tool, _, _| {
                Box::pin(async move {
                    Ok(McpCallOutput {
                        server: "docs".to_string(),
                        public_tool,
                        is_error: false,
                        text: "ok".to_string(),
                    })
                })
            }),
        ));

        let registry = ToolRegistry::with_defaults(
            config,
            VoiceAudioHandles::default(),
            Some(mock_mcp),
            None,
            None,
        );
        let baseline_11: Vec<String> = [
            "ban_client",
            "get_client_info",
            "kick_client",
            "mcp:docs:*",
            "move_client",
            "music_control",
            "poke_client",
            "send_message",
            "voice_replay",
            "web_fetch",
            "web_search",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let schemas = registry.to_tool_schemas(&baseline_11);
        assert_eq!(schemas.len(), 11);

        let per_tool: Vec<(String, usize)> = schemas
            .iter()
            .map(|s| {
                (
                    s["function"]["name"].as_str().unwrap().to_string(),
                    s.to_string().chars().count(),
                )
            })
            .collect();
        let total_chars = Value::Array(schemas).to_string().chars().count();
        assert!(
            total_chars <= 5_450,
            "11-tool worst-case schema total is {total_chars} chars (budget <= 5450): {per_tool:?}"
        );
    }

    #[test]
    fn destructive_music_actions_are_explicitly_documented() {
        let queue_desc = MusicModule::Queue.description();
        let queue_schema = MusicModule::Queue.parameters();
        let queue_action_desc = queue_schema["properties"]["action"]["description"]
            .as_str()
            .unwrap();
        assert!(queue_desc.contains("queue_clear"));
        assert!(queue_desc.to_lowercase().contains("destructive"));
        assert!(queue_action_desc.contains("queue_clear"));

        let saved_desc = MusicModule::SavedQueues.description();
        let saved_schema = MusicModule::SavedQueues.parameters();
        let saved_action_desc = saved_schema["properties"]["action"]["description"]
            .as_str()
            .unwrap();
        let overwrite_desc = saved_schema["properties"]["overwrite"]["description"]
            .as_str()
            .unwrap();
        assert!(saved_desc.contains("delete_saved_queue"));
        assert!(saved_desc.contains("save_queue"));
        assert!(saved_desc.contains("overwrite=true"));
        assert!(saved_desc.to_lowercase().contains("destructive"));
        assert!(saved_action_desc.contains("delete_saved_queue"));
        assert!(saved_action_desc.contains("save_queue"));
        assert!(overwrite_desc.contains("false"));
        assert!(overwrite_desc.to_lowercase().contains("overwrite"));
    }

    #[test]
    fn legacy_backends_do_not_expose_load_modules() {
        for backend in ["ts3audiobot", "tsmusicbot"] {
            let tool = MusicControl::new(Some(&MusicBackendConfig {
                backend: backend.to_string(),
                base_url: String::new(),
                musicbot_name: "Bot".to_string(),
            }));
            let params = tool.parameters();
            let actions = enum_values(&params, "action");
            assert!(
                !actions.contains(&LOAD_MODULES_ACTION),
                "{backend} must not expose load_modules"
            );
        }
    }

    #[test]
    fn parse_load_modules_args_validates_deduplicates_and_canonicalizes() {
        let modules = parse_load_modules_args(&json!({
            "action": "load_modules",
            "modules": ["music_extras", "music_queue", "music_extras", "music_sources"]
        }))
        .unwrap();
        assert_eq!(
            modules,
            vec![
                MusicModule::Sources,
                MusicModule::Queue,
                MusicModule::Extras,
            ]
        );

        assert!(parse_load_modules_args(&json!({"modules": []})).is_err());
        assert!(parse_load_modules_args(&json!({"modules": ["music_unknown"]})).is_err());
        assert!(parse_load_modules_args(&json!({})).is_err());
    }

    #[tokio::test]
    async fn calling_migrated_action_on_music_control_returns_module_guidance() {
        let cfg = tsbot_config();
        let tool = MusicControl::new(Some(&cfg));
        let ctx = context_with_backend(Some(cfg));

        for (action, expected_module) in [
            ("queue_bilibili", "music_sources"),
            ("queue_list", "music_queue"),
            ("delete_saved_queue", "music_saved_queues"),
            ("lyrics", "music_extras"),
        ] {
            let err = tool
                .execute(json!({"action": action}), &ctx)
                .await
                .unwrap_err()
                .to_string();
            assert!(
                err.contains(expected_module) && err.contains("load_modules"),
                "expected guidance for {action} -> {expected_module}, got: {err}"
            );
        }
    }

    #[tokio::test]
    async fn subtool_rejects_actions_owned_by_other_tools() {
        let ctx = context_with_backend(Some(tsbot_config()));

        let core_err = MusicModule::Queue
            .execute(json!({"action": "play"}), &ctx)
            .await
            .unwrap_err()
            .to_string();
        assert!(core_err.contains("music_control"), "{core_err}");

        let sibling_err = MusicModule::Queue
            .execute(json!({"action": "saved_queues"}), &ctx)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            sibling_err.contains("music_saved_queues") && sibling_err.contains("load_modules"),
            "{sibling_err}"
        );

        let unknown_err = MusicModule::Queue
            .execute(json!({"action": "nonexistent"}), &ctx)
            .await
            .unwrap_err()
            .to_string();
        assert!(unknown_err.contains("Unknown action"), "{unknown_err}");
    }
}
