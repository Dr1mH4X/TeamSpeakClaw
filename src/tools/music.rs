mod chat;
pub mod ts3audiobot;
pub mod tsbot_http;
pub mod tsmusicbot;

use crate::config::music_backend::VALID_BACKENDS;
use crate::config::MusicBackendConfig;
use crate::tools::{Platform, Tool, UnifiedExecutionContext};
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use tracing::info;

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
            "ts3audiobot" => "Control the TS3AudioBot music player via chat commands. \
                             Play songs, manage playlists, and switch modes.",
            "tsmusicbot" => "Control the TSMusicBot music player via chat commands. \
                            Supports play, pause, resume, next/prev, stop, volume, mode, queue, search, add, playlist, fm.",
            "tsbot_backend" => "Control the NeteaseTSBot music player. Inspect status and enabled features, \
                                search and enqueue tracks from NetEase Music, QQ Music, Bilibili, Kugou, Jellyfin, \
                                yt-dlp, direct URLs, or local files, resolve share/Spotify links, and manage the \
                                queue, saved queues, history, lyrics, sleep timer, volume, and audio FX presets.",
            _ => "",
        }
    }

    fn parameters(&self) -> Value {
        match self.backend.as_str() {
            "ts3audiobot" => ts3audiobot_schema(),
            "tsmusicbot" => tsmusicbot_schema(),
            "tsbot_backend" => tsbot_schema(),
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
            "tsbot_backend" => tsbot_http::execute(action, &args, &cfg.base_url).await,
            "ts3audiobot" => {
                if ctx.platform == Platform::NapCat {
                    info!("MusicControl: NC request forwarded to TS");
                }
                ts3audiobot::execute(action, &args, ctx).await
            }
            "tsmusicbot" => {
                if ctx.platform == Platform::NapCat {
                    info!("MusicControl: NC request forwarded to TS");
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
                "description": "The action to perform. Sends commands to TS3AudioBot via chat.",
                "enum": [
                    "play", "add", "gedan", "gedanid",
                    "playid", "addid", "mode", "login",
                    "next", "stop"
                ]
            },
            "value": {
                "type": "string",
                "description": "Action argument: song name, playlist name/ID, mode number (0=sequential, 1=sequential loop, 2=random, 3=random loop), etc."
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
                "description": "The action to perform. Sends ! commands to TSMusicBot via private chat.",
                "enum": [
                    "play", "add", "search", "playlist",
                    "pause", "resume", "next", "skip", "previous", "prev", "stop",
                    "vol", "volume", "mode", "queue", "now", "fm"
                ]
            },
            "value": {
                "type": "string",
                "description": "Action argument: song name, playlist name, volume 0-100, mode (seq/loop/random/rloop), etc."
            },
            "keywords": {
                "type": "string",
                "description": "Search keywords (alternative to 'value' for search/play actions)."
            }
        },
        "required": ["action"]
    })
}

fn tsbot_schema() -> Value {
    let mut properties = serde_json::Map::new();
    let entries = [
        (
            "action",
            json!({
                "type": "string",
                "description": "The action to perform on NeteaseTSBot.",
                "enum": tsbot_http::SUPPORTED_ACTIONS
            }),
        ),
        (
            "source",
            json!({
                "type": "string",
                "description": "Music source for 'search' action. Default 'netease'.",
                "enum": tsbot_http::SEARCH_SOURCES
            }),
        ),
        (
            "keywords",
            json!({
                "type": "string",
                "description": "Search keywords for 'search' action (optional when source is 'local')."
            }),
        ),
        (
            "page",
            json!({
                "type": "integer",
                "description": "1-based page number for 'search' action (not supported when source='ytdlp'). Default 1.",
                "minimum": 1
            }),
        ),
        (
            "song_id",
            json!({
                "type": "string",
                "description": "Song ID for 'queue_netease' or 'queue_kugou'."
            }),
        ),
        (
            "title",
            json!({
                "type": "string",
                "description": "Song or video title (required for queue_netease, queue_qqmusic, queue_bilibili; optional for other queue_* actions)."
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
            "level",
            json!({
                "type": "string",
                "description": "Audio quality level for NetEase ('queue_netease' or 'replay_history'). Default 'auto'.",
                "enum": tsbot_http::NETEASE_LEVELS
            }),
        ),
        (
            "play_now",
            json!({
                "type": "boolean",
                "description": "If true, play immediately instead of appending to queue (used by queue_netease, queue_qqmusic, queue_bilibili, queue_kugou, queue_jellyfin, queue_ytdlp, queue_url, queue_local, resolve_share, replay_history)."
            }),
        ),
        (
            "song_mid",
            json!({
                "type": "string",
                "description": "QQ Music song mid for 'queue_qqmusic'."
            }),
        ),
        (
            "quality",
            json!({
                "type": "string",
                "description": "Audio quality for QQ Music ('queue_qqmusic' or 'replay_history'). Default '320'.",
                "enum": tsbot_http::QQMUSIC_QUALITIES
            }),
        ),
        (
            "album_mid",
            json!({
                "type": "string",
                "description": "QQ Music album mid for 'queue_qqmusic'."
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
                "description": "Relative file or directory path for 'queue_local', or subdirectory for 'search' with source='local'."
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
            "text",
            json!({
                "type": "string",
                "description": "Share text or link (NetEase, QQ Music, Bilibili, Kugou, Spotify, YouTube, or short links) for 'resolve_share'."
            }),
        ),
        (
            "enqueue",
            json!({
                "type": "boolean",
                "description": "If true, enqueue the resolved track or playlist immediately in 'resolve_share'."
            }),
        ),
        (
            "queue_item_id",
            json!({
                "type": "integer",
                "description": "Queue item ID for 'queue_play', 'queue_remove', or 'lyrics'.",
                "minimum": 1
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
                "description": "If true (default), overwrite an existing saved queue with the same name in 'save_queue'."
            }),
        ),
        (
            "load_mode",
            json!({
                "type": "string",
                "description": "How to load a saved queue in 'load_saved_queue'. Default 'replace'.",
                "enum": tsbot_http::SAVED_QUEUE_LOAD_MODES
            }),
        ),
        (
            "auto_play",
            json!({
                "type": "boolean",
                "description": "Whether to start playback after loading a saved queue in 'load_saved_queue'. Default true."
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
            "days",
            json!({
                "type": "integer",
                "description": "Lookback window in days for 'history_stats' (0 for all time, default 30).",
                "minimum": 0,
                "maximum": 3650
            }),
        ),
        (
            "seek_time",
            json!({
                "type": "number",
                "description": "Seek position in seconds for 'seek' action.",
                "minimum": 0
            }),
        ),
        (
            "limit",
            json!({
                "type": "integer",
                "description": "Search result limit for 'search' action.",
                "minimum": 1,
                "maximum": 50,
                "default": 20
            }),
        ),
        (
            "max_items",
            json!({
                "type": "integer",
                "description": "Maximum number of items (1-200) for 'queue_list', 'history', 'queue_ytdlp', 'queue_local', or 'queue_bilibili_collection'.",
                "minimum": 1,
                "maximum": 200
            }),
        ),
        (
            "repeat_mode",
            json!({
                "type": "string",
                "description": "Repeat mode for 'repeat' action.",
                "enum": tsbot_http::REPEAT_MODES
            }),
        ),
        (
            "shuffle_enabled",
            json!({
                "type": "boolean",
                "description": "Enable/disable shuffle for 'shuffle' action."
            }),
        ),
        (
            "volume_percent",
            json!({
                "type": "integer",
                "description": "Volume percentage for 'volume' action.",
                "minimum": 0,
                "maximum": 200
            }),
        ),
        (
            "fx_pan",
            json!({
                "type": "number",
                "description": "Pan value (-1 to 1) for 'fx' action."
            }),
        ),
        (
            "fx_width",
            json!({
                "type": "number",
                "description": "Stereo width for 'fx' action."
            }),
        ),
        (
            "fx_swap_lr",
            json!({
                "type": "boolean",
                "description": "Swap left/right channels for 'fx' action."
            }),
        ),
        (
            "fx_bass_db",
            json!({
                "type": "number",
                "description": "Bass gain in dB for 'fx' action."
            }),
        ),
        (
            "fx_reverb_mix",
            json!({
                "type": "number",
                "description": "Reverb mix for 'fx' action."
            }),
        ),
        (
            "fx_preset",
            json!({
                "type": "string",
                "description": "One-click audio FX preset for 'fx' action. Omit all fx_* fields to read current FX.",
                "enum": tsbot_http::FX_PRESETS
            }),
        ),
        (
            "sleep_timer_mode",
            json!({
                "type": "string",
                "description": "Sleep timer mode for 'sleep_timer' action. Omit to query the current sleep timer.",
                "enum": tsbot_http::SLEEP_TIMER_MODES
            }),
        ),
        (
            "sleep_timer_minutes",
            json!({
                "type": "integer",
                "description": "Duration in minutes (1-720) when sleep_timer_mode is 'minutes'.",
                "minimum": 1,
                "maximum": 720
            }),
        ),
    ];
    for (key, schema) in entries {
        properties.insert(key.to_string(), schema);
    }

    json!({
        "type": "object",
        "properties": Value::Object(properties),
        "required": ["action"]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enum_values<'a>(schema: &'a Value, prop: &str) -> Vec<&'a str> {
        schema["properties"][prop]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect()
    }

    #[test]
    fn tsbot_schema_enums_stay_in_sync_with_http_backend() {
        let tool = MusicControl::new(Some(&MusicBackendConfig {
            backend: "tsbot_backend".to_string(),
            base_url: "http://127.0.0.1:8009".to_string(),
            musicbot_name: "TSBot".to_string(),
        }));
        assert!(tool.should_register());
        assert!(!tool.description().is_empty());

        let schema = tool.parameters();
        assert_eq!(
            enum_values(&schema, "action"),
            tsbot_http::SUPPORTED_ACTIONS
        );
        assert_eq!(enum_values(&schema, "source"), tsbot_http::SEARCH_SOURCES);
        assert_eq!(
            enum_values(&schema, "repeat_mode"),
            tsbot_http::REPEAT_MODES
        );
        assert_eq!(enum_values(&schema, "level"), tsbot_http::NETEASE_LEVELS);
        assert_eq!(
            enum_values(&schema, "quality"),
            tsbot_http::QQMUSIC_QUALITIES
        );
        assert_eq!(enum_values(&schema, "fx_preset"), tsbot_http::FX_PRESETS);
        assert_eq!(
            enum_values(&schema, "sleep_timer_mode"),
            tsbot_http::SLEEP_TIMER_MODES
        );
        assert_eq!(
            enum_values(&schema, "load_mode"),
            tsbot_http::SAVED_QUEUE_LOAD_MODES
        );
    }
}
