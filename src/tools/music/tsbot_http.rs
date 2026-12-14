use crate::tools::http::shared_client;
use crate::tools::truncate_with_suffix;
use anyhow::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, Path};
use url::Url;

/// 常规播控、队列与查询请求的超时（秒）
const DEFAULT_TIMEOUT_SECS: u64 = 15;
/// yt-dlp、B站合集展开与分享链接解析等慢上游请求的超时（秒）
const SLOW_TIMEOUT_SECS: u64 = 30;
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_ERROR_BODY_CHARS: usize = 2_000;
const ERROR_BODY_TRUNCATED_SUFFIX: &str = " (error body truncated)";
const DEFAULT_SEARCH_LIMIT: u64 = 20;
const MAX_SEARCH_LIMIT: u64 = 50;
const DEFAULT_QUEUE_LIST_LIMIT: usize = 50;
const DEFAULT_HISTORY_LIMIT: usize = 20;
const MAX_LIST_ITEMS: u64 = 200;
const MAX_HISTORY_STATS_DAYS: u64 = 3650;
const MAX_SLEEP_TIMER_MINUTES: u64 = 720;

#[cfg(test)]
pub(crate) const SUPPORTED_ACTIONS: &[&str] = &[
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
    "queue_bilibili",
    "queue_bilibili_collection",
    "queue_kugou",
    "queue_jellyfin",
    "queue_ytdlp",
    "queue_url",
    "queue_local",
    "resolve_share",
    "queue_list",
    "queue_play",
    "queue_remove",
    "queue_clear",
    "queue_deduplicate",
    "queue_shuffle_order",
    "saved_queues",
    "save_queue",
    "load_saved_queue",
    "delete_saved_queue",
    "history",
    "history_stats",
    "replay_history",
    "lyrics",
    "repeat",
    "shuffle",
    "volume",
    "fx",
    "sleep_timer",
];

pub(crate) const SEARCH_SOURCES: &[&str] = &[
    "netease", "qqmusic", "bilibili", "kugou", "jellyfin", "ytdlp", "local",
];

pub(crate) const REPEAT_MODES: &[&str] = &["none", "once", "all", "one"];

pub(crate) const NETEASE_LEVELS: &[&str] = &[
    "auto", "standard", "higher", "exhigh", "lossless", "hires", "jyeffect", "sky", "dolby",
    "jymaster",
];

pub(crate) const QQMUSIC_QUALITIES: &[&str] = &["m4a", "128", "320"];

pub(crate) const FX_PRESETS: &[&str] = &[
    "none",
    "bass_boost",
    "nightcore",
    "slowed_reverb",
    "8d",
    "karaoke",
    "vaporwave",
];

pub(crate) const SLEEP_TIMER_MODES: &[&str] = &["off", "after_track", "minutes"];

pub(crate) const SAVED_QUEUE_LOAD_MODES: &[&str] = &["replace", "append"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SearchSource {
    Netease,
    #[serde(rename = "qqmusic")]
    QqMusic,
    Bilibili,
    Kugou,
    Jellyfin,
    Ytdlp,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RepeatMode {
    None,
    Once,
    All,
    One,
}

impl RepeatMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Once => "once",
            Self::All => "all",
            Self::One => "one",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum NeteaseLevel {
    Auto,
    Standard,
    Higher,
    Exhigh,
    Lossless,
    Hires,
    Jyeffect,
    Sky,
    Dolby,
    Jymaster,
}

impl NeteaseLevel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Standard => "standard",
            Self::Higher => "higher",
            Self::Exhigh => "exhigh",
            Self::Lossless => "lossless",
            Self::Hires => "hires",
            Self::Jyeffect => "jyeffect",
            Self::Sky => "sky",
            Self::Dolby => "dolby",
            Self::Jymaster => "jymaster",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
enum QqMusicQuality {
    #[serde(rename = "m4a")]
    M4a,
    #[serde(rename = "128")]
    Mp3_128,
    #[serde(rename = "320")]
    Mp3_320,
}

impl QqMusicQuality {
    fn as_str(self) -> &'static str {
        match self {
            Self::M4a => "m4a",
            Self::Mp3_128 => "128",
            Self::Mp3_320 => "320",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
enum FxPreset {
    #[serde(rename = "none")]
    None,
    #[serde(rename = "bass_boost")]
    BassBoost,
    #[serde(rename = "nightcore")]
    Nightcore,
    #[serde(rename = "slowed_reverb")]
    SlowedReverb,
    #[serde(rename = "8d")]
    EightD,
    #[serde(rename = "karaoke")]
    Karaoke,
    #[serde(rename = "vaporwave")]
    Vaporwave,
}

impl FxPreset {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::BassBoost => "bass_boost",
            Self::Nightcore => "nightcore",
            Self::SlowedReverb => "slowed_reverb",
            Self::EightD => "8d",
            Self::Karaoke => "karaoke",
            Self::Vaporwave => "vaporwave",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SleepTimerMode {
    Off,
    AfterTrack,
    Minutes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedQueueLoadMode {
    Replace,
    Append,
}

impl SavedQueueLoadMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Append => "append",
        }
    }
}

#[derive(Debug, Deserialize)]
struct SearchArgs {
    source: Option<SearchSource>,
    keywords: Option<String>,
    path: Option<String>,
    limit: Option<u64>,
    page: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct QueueNeteaseArgs {
    song_id: String,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    cover_url: Option<String>,
    level: Option<NeteaseLevel>,
    duration_ms: Option<u64>,
    play_now: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct QueueQqMusicArgs {
    song_mid: String,
    title: String,
    artist: Option<String>,
    album_mid: Option<String>,
    quality: Option<QqMusicQuality>,
    duration_ms: Option<u64>,
    play_now: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct QueueBilibiliArgs {
    video_id: String,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    cover_url: Option<String>,
    duration_ms: Option<u64>,
    include_all_pages: Option<bool>,
    play_now: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct QueueKugouArgs {
    song_id: String,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    cover_url: Option<String>,
    duration_ms: Option<u64>,
    play_now: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct QueueJellyfinArgs {
    jellyfin_item_id: String,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    cover_url: Option<String>,
    duration_ms: Option<u64>,
    play_now: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct QueueYtdlpArgs {
    url: String,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    cover_url: Option<String>,
    duration_ms: Option<u64>,
    allow_playlist: Option<bool>,
    max_items: Option<u64>,
    play_now: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct QueueUrlArgs {
    url: String,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    cover_url: Option<String>,
    play_now: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum TsBotCommand {
    Status,
    Features,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Skip,
    Seek {
        seek_time: f64,
    },
    Search(Box<SearchArgs>),
    QueueNetease(Box<QueueNeteaseArgs>),
    #[serde(rename = "queue_qqmusic")]
    QueueQqMusic(Box<QueueQqMusicArgs>),
    QueueBilibili(Box<QueueBilibiliArgs>),
    QueueBilibiliCollection {
        url: String,
        max_items: Option<u64>,
    },
    QueueKugou(Box<QueueKugouArgs>),
    QueueJellyfin(Box<QueueJellyfinArgs>),
    QueueYtdlp(Box<QueueYtdlpArgs>),
    QueueUrl(Box<QueueUrlArgs>),
    QueueLocal {
        path: String,
        recursive: Option<bool>,
        max_items: Option<u64>,
        play_now: Option<bool>,
    },
    ResolveShare {
        text: String,
        enqueue: Option<bool>,
        play_now: Option<bool>,
    },
    QueueList {
        max_items: Option<u64>,
    },
    QueuePlay {
        queue_item_id: u64,
    },
    QueueRemove {
        queue_item_id: u64,
    },
    QueueClear,
    QueueDeduplicate,
    QueueShuffleOrder,
    SavedQueues,
    SaveQueue {
        name: String,
        description: Option<String>,
        overwrite: Option<bool>,
    },
    LoadSavedQueue {
        saved_queue_id: u64,
        load_mode: Option<SavedQueueLoadMode>,
        auto_play: Option<bool>,
    },
    DeleteSavedQueue {
        saved_queue_id: u64,
    },
    History {
        max_items: Option<u64>,
    },
    HistoryStats {
        days: Option<u64>,
    },
    ReplayHistory {
        history_id: u64,
        play_now: Option<bool>,
        level: Option<NeteaseLevel>,
        quality: Option<QqMusicQuality>,
    },
    Lyrics {
        queue_item_id: u64,
    },
    Repeat {
        repeat_mode: RepeatMode,
    },
    Shuffle {
        shuffle_enabled: bool,
    },
    Volume {
        volume_percent: u64,
    },
    Fx {
        fx_pan: Option<f64>,
        fx_width: Option<f64>,
        fx_swap_lr: Option<bool>,
        fx_bass_db: Option<f64>,
        fx_reverb_mix: Option<f64>,
        fx_preset: Option<FxPreset>,
    },
    SleepTimer {
        sleep_timer_mode: Option<SleepTimerMode>,
        sleep_timer_minutes: Option<u64>,
    },
}

impl TsBotCommand {
    /// 仅慢解析动作走 30s 超时，其余播控/队列/常规搜索走 15s，减少后端异常对会话锁与并发槽位的占用。
    fn uses_slow_timeout(&self) -> bool {
        match self {
            Self::ResolveShare { .. }
            | Self::QueueYtdlp(_)
            | Self::QueueBilibiliCollection { .. } => true,
            Self::Search(args) => args.source == Some(SearchSource::Ytdlp),
            _ => false,
        }
    }
}

struct HttpBackend {
    base_url: String,
    default_client: reqwest::Client,
    slow_client: reqwest::Client,
}

struct RequestClient<'a> {
    base_url: &'a str,
    client: &'a reqwest::Client,
}

impl HttpBackend {
    fn new(base_url: &str) -> Self {
        Self::with_clients(
            base_url,
            shared_client(DEFAULT_TIMEOUT_SECS),
            shared_client(SLOW_TIMEOUT_SECS),
        )
    }

    fn with_clients(
        base_url: &str,
        default_client: reqwest::Client,
        slow_client: reqwest::Client,
    ) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            default_client,
            slow_client,
        }
    }

    fn request_client(&self, slow: bool) -> RequestClient<'_> {
        RequestClient {
            base_url: &self.base_url,
            client: if slow {
                &self.slow_client
            } else {
                &self.default_client
            },
        }
    }
}

impl RequestClient<'_> {
    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        Self::send(self.client.get(&url).query(query), path).await
    }

    async fn post(&self, path: &str, body: Option<Value>) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        let req = self.client.post(&url);
        let req = if let Some(b) = body {
            req.json(&b)
        } else {
            req
        };
        Self::send(req, path).await
    }

    async fn post_query(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        Self::send(self.client.post(&url).query(query), path).await
    }

    async fn put(&self, path: &str, body: Value) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        Self::send(self.client.put(&url).json(&body), path).await
    }

    async fn delete(&self, path: &str) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        Self::send(self.client.delete(&url), path).await
    }

    async fn send(req: reqwest::RequestBuilder, path: &str) -> Result<Value> {
        let resp = req.send().await?;
        let status = resp.status();
        let text = read_body_capped(resp, MAX_RESPONSE_BYTES).await?;
        if !status.is_success() {
            let excerpt =
                truncate_with_suffix(&text, MAX_ERROR_BODY_CHARS, ERROR_BODY_TRUNCATED_SUFFIX);
            return Err(anyhow::anyhow!(
                "HTTP {} from {}: {}",
                status,
                path,
                excerpt
            ));
        }
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| json!({"raw": text})))
    }
}

async fn read_body_capped(mut response: reqwest::Response, max_bytes: usize) -> Result<String> {
    if response
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        anyhow::bail!("music backend response exceeds {max_bytes} bytes");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len().saturating_add(chunk.len()) > max_bytes {
            anyhow::bail!("music backend response exceeds {max_bytes} bytes");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn parse_command(action: &str, args: &Value) -> Result<TsBotCommand> {
    let mut obj = args
        .as_object()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Tool arguments must be a JSON object"))?;
    obj.insert("action".to_string(), Value::String(action.to_string()));
    serde_json::from_value(Value::Object(obj))
        .map_err(|err| anyhow::anyhow!("Invalid arguments for action '{}': {}", action, err))
}

fn require_non_empty<'a>(raw: &'a str, key: &str) -> Result<&'a str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(anyhow::anyhow!("{key} cannot be empty"));
    }
    Ok(trimmed)
}

fn validate_http_url<'a>(raw: &'a str, key: &str) -> Result<&'a str> {
    let trimmed = require_non_empty(raw, key)?;
    let parsed =
        Url::parse(trimmed).map_err(|_| anyhow::anyhow!("{key} must be a valid HTTP(S) URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(anyhow::anyhow!("{key} must use http or https"));
    }
    if parsed.host_str().is_none() {
        return Err(anyhow::anyhow!("{key} must include a host"));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(anyhow::anyhow!("{key} must not contain credentials"));
    }
    Ok(trimmed)
}

/// 拒绝绝对路径、Windows 盘符前缀、空字节与 `..` 越界段，避免将越权路径转发给后端。
fn validate_relative_local_path<'a>(raw: &'a str, key: &str) -> Result<&'a str> {
    let trimmed = require_non_empty(raw, key)?;
    if trimmed.contains('\0')
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.as_bytes().get(1) == Some(&b':')
    {
        return Err(anyhow::anyhow!(
            "{key} must be a relative path inside the local music library"
        ));
    }
    if trimmed.split(['/', '\\']).any(|segment| segment == "..")
        || Path::new(trimmed).components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(anyhow::anyhow!(
            "{key} must not contain parent traversal ('..')"
        ));
    }
    Ok(trimmed)
}

fn require_positive_id(id: u64, key: &str) -> Result<u64> {
    if id == 0 {
        return Err(anyhow::anyhow!("{key} must be a positive integer"));
    }
    Ok(id)
}

fn require_finite(value: f64, key: &str) -> Result<f64> {
    if !value.is_finite() {
        return Err(anyhow::anyhow!("{key} must be a finite number"));
    }
    Ok(value)
}

fn validate_bounded(value: u64, min: u64, max: u64, key: &str) -> Result<u64> {
    if !(min..=max).contains(&value) {
        return Err(anyhow::anyhow!("{key} must be between {min} and {max}"));
    }
    Ok(value)
}

fn cap_array_response(value: Value, limit: usize) -> Value {
    match value {
        Value::Array(items) => {
            let total = items.len();
            let truncated = total > limit;
            let items: Vec<Value> = items.into_iter().take(limit).collect();
            json!({
                "total": total,
                "truncated": truncated,
                "items": items,
            })
        }
        other => other,
    }
}

fn push_optional_str(body: &mut serde_json::Map<String, Value>, key: &str, val: Option<String>) {
    if let Some(s) = val {
        body.insert(key.to_string(), Value::String(s));
    }
}

async fn execute_search(http: &RequestClient<'_>, args: SearchArgs) -> Result<Value> {
    let source = args.source.unwrap_or(SearchSource::Netease);
    let limit = validate_bounded(
        args.limit.unwrap_or(DEFAULT_SEARCH_LIMIT),
        1,
        MAX_SEARCH_LIMIT,
        "limit",
    )?;
    let page = args.page.unwrap_or(1);
    if page == 0 {
        return Err(anyhow::anyhow!("page must be at least 1"));
    }
    if source == SearchSource::Ytdlp && page > 1 {
        return Err(anyhow::anyhow!(
            "page > 1 is not supported for source 'ytdlp'"
        ));
    }
    let offset = page
        .checked_sub(1)
        .and_then(|p| p.checked_mul(limit))
        .ok_or_else(|| anyhow::anyhow!("page offset overflow"))?;

    let limit_str = limit.to_string();
    let page_str = page.to_string();
    let offset_str = offset.to_string();

    if source == SearchSource::Local {
        let query_text = args.keywords.as_deref().map_or("", str::trim);
        let dir = match args.path.as_deref().map(str::trim) {
            Some(raw) if !raw.is_empty() => validate_relative_local_path(raw, "path")?,
            _ => "",
        };
        let mut query = vec![("limit", limit_str.as_str())];
        if !dir.is_empty() {
            query.push(("dir", dir));
        }
        if !query_text.is_empty() {
            query.push(("q", query_text));
        }
        if offset > 0 {
            query.push(("offset", offset_str.as_str()));
        }
        return http.get("/sources/local", &query).await;
    }

    let kw_raw = args
        .keywords
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Missing keywords"))?;
    let kw = require_non_empty(kw_raw, "keywords")?;
    match source {
        SearchSource::Netease => {
            let mut query = vec![("keywords", kw), ("limit", limit_str.as_str())];
            if offset > 0 {
                query.push(("offset", offset_str.as_str()));
            }
            http.get("/search", &query).await
        }
        SearchSource::QqMusic => {
            http.get(
                "/qqmusic/search/songs",
                &[
                    ("keywords", kw),
                    ("limit", limit_str.as_str()),
                    ("page", page_str.as_str()),
                ],
            )
            .await
        }
        SearchSource::Bilibili => {
            http.get(
                "/bilibili/search/videos",
                &[
                    ("keywords", kw),
                    ("limit", limit_str.as_str()),
                    ("page", page_str.as_str()),
                ],
            )
            .await
        }
        SearchSource::Kugou => {
            http.get(
                "/kugou/search",
                &[
                    ("keywords", kw),
                    ("limit", limit_str.as_str()),
                    ("page", page_str.as_str()),
                ],
            )
            .await
        }
        SearchSource::Jellyfin => {
            let mut query = vec![("keywords", kw), ("limit", limit_str.as_str())];
            if offset > 0 {
                query.push(("offset", offset_str.as_str()));
            }
            http.get("/jellyfin/search", &query).await
        }
        SearchSource::Ytdlp => {
            http.get(
                "/sources/ytdlp/search",
                &[("keywords", kw), ("limit", limit_str.as_str())],
            )
            .await
        }
        SearchSource::Local => unreachable!(),
    }
}

pub(crate) async fn execute(action: &str, args: &Value, base_url: &str) -> Result<Value> {
    let http = HttpBackend::new(base_url);
    execute_with_backend(action, args, &http).await
}

async fn execute_with_backend(action: &str, args: &Value, http: &HttpBackend) -> Result<Value> {
    let cmd = parse_command(action, args)?;
    let http = http.request_client(cmd.uses_slow_timeout());
    match cmd {
        TsBotCommand::Status => http.get("/voice/status", &[]).await,
        TsBotCommand::Features => http.get("/features", &[]).await,
        TsBotCommand::Play => http.post("/voice/play", None).await,
        TsBotCommand::Pause => http.post("/voice/pause", None).await,
        TsBotCommand::Stop => http.post("/voice/stop", None).await,
        TsBotCommand::Next => http.post("/voice/next", None).await,
        TsBotCommand::Previous => http.post("/voice/previous", None).await,
        TsBotCommand::Skip => http.post("/voice/skip", None).await,

        TsBotCommand::Seek { seek_time } => {
            let t = require_finite(seek_time, "seek_time")?;
            if t < 0.0 {
                return Err(anyhow::anyhow!("seek_time must be non-negative"));
            }
            http.post("/voice/seek", Some(json!({"time": t}))).await
        }

        TsBotCommand::Search(args) => execute_search(&http, *args).await,

        TsBotCommand::QueueNetease(args) => {
            let QueueNeteaseArgs {
                song_id,
                title,
                artist,
                album,
                cover_url,
                level,
                duration_ms,
                play_now,
            } = *args;
            let mut body = serde_json::Map::new();
            body.insert(
                "song_id".to_string(),
                json!(require_non_empty(&song_id, "song_id")?),
            );
            body.insert(
                "title".to_string(),
                json!(require_non_empty(&title, "title")?),
            );
            push_optional_str(&mut body, "artist", artist);
            push_optional_str(&mut body, "album", album);
            push_optional_str(&mut body, "cover_url", cover_url);
            if let Some(level) = level {
                body.insert("level".to_string(), json!(level.as_str()));
            }
            if let Some(v) = duration_ms {
                body.insert("duration_ms".to_string(), json!(v));
            }
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/queue/netease", Some(Value::Object(body))).await
        }

        TsBotCommand::QueueQqMusic(args) => {
            let QueueQqMusicArgs {
                song_mid,
                title,
                artist,
                album_mid,
                quality,
                duration_ms,
                play_now,
            } = *args;
            let mut body = serde_json::Map::new();
            body.insert(
                "song_mid".to_string(),
                json!(require_non_empty(&song_mid, "song_mid")?),
            );
            body.insert(
                "title".to_string(),
                json!(require_non_empty(&title, "title")?),
            );
            push_optional_str(&mut body, "artist", artist);
            push_optional_str(&mut body, "album_mid", album_mid);
            if let Some(quality) = quality {
                body.insert("quality".to_string(), json!(quality.as_str()));
            }
            if let Some(v) = duration_ms {
                body.insert("duration_ms".to_string(), json!(v));
            }
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/queue/qqmusic", Some(Value::Object(body))).await
        }

        TsBotCommand::QueueBilibili(args) => {
            let QueueBilibiliArgs {
                video_id,
                title,
                artist,
                album,
                cover_url,
                duration_ms,
                include_all_pages,
                play_now,
            } = *args;
            let mut body = serde_json::Map::new();
            body.insert(
                "video_id".to_string(),
                json!(require_non_empty(&video_id, "video_id")?),
            );
            body.insert(
                "title".to_string(),
                json!(require_non_empty(&title, "title")?),
            );
            push_optional_str(&mut body, "artist", artist);
            push_optional_str(&mut body, "album", album);
            push_optional_str(&mut body, "cover_url", cover_url);
            if let Some(v) = duration_ms {
                body.insert("duration_ms".to_string(), json!(v));
            }
            if let Some(v) = include_all_pages {
                body.insert("include_all_pages".to_string(), json!(v));
            }
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/queue/bilibili", Some(Value::Object(body)))
                .await
        }

        TsBotCommand::QueueBilibiliCollection { url, max_items } => {
            let mut body = serde_json::Map::new();
            body.insert("url".to_string(), json!(validate_http_url(&url, "url")?));
            if let Some(limit) = max_items {
                body.insert(
                    "limit".to_string(),
                    json!(validate_bounded(limit, 1, MAX_LIST_ITEMS, "max_items")?),
                );
            }
            http.post("/queue/bilibili/collection", Some(Value::Object(body)))
                .await
        }

        TsBotCommand::QueueKugou(args) => {
            let QueueKugouArgs {
                song_id,
                title,
                artist,
                album,
                cover_url,
                duration_ms,
                play_now,
            } = *args;
            let mut body = serde_json::Map::new();
            body.insert(
                "song_id".to_string(),
                json!(require_non_empty(&song_id, "song_id")?),
            );
            push_optional_str(&mut body, "title", title);
            push_optional_str(&mut body, "artist", artist);
            push_optional_str(&mut body, "album", album);
            push_optional_str(&mut body, "cover_url", cover_url);
            if let Some(v) = duration_ms {
                body.insert("duration_ms".to_string(), json!(v));
            }
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/queue/kugou", Some(Value::Object(body))).await
        }

        TsBotCommand::QueueJellyfin(args) => {
            let QueueJellyfinArgs {
                jellyfin_item_id,
                title,
                artist,
                album,
                cover_url,
                duration_ms,
                play_now,
            } = *args;
            let mut body = serde_json::Map::new();
            body.insert(
                "item_id".to_string(),
                json!(require_non_empty(&jellyfin_item_id, "jellyfin_item_id")?),
            );
            push_optional_str(&mut body, "title", title);
            push_optional_str(&mut body, "artist", artist);
            push_optional_str(&mut body, "album", album);
            push_optional_str(&mut body, "cover_url", cover_url);
            if let Some(v) = duration_ms {
                body.insert("duration_ms".to_string(), json!(v));
            }
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/queue/jellyfin", Some(Value::Object(body)))
                .await
        }

        TsBotCommand::QueueYtdlp(args) => {
            let QueueYtdlpArgs {
                url,
                title,
                artist,
                album,
                cover_url,
                duration_ms,
                allow_playlist,
                max_items,
                play_now,
            } = *args;
            let mut body = serde_json::Map::new();
            body.insert("url".to_string(), json!(validate_http_url(&url, "url")?));
            push_optional_str(&mut body, "title", title);
            push_optional_str(&mut body, "artist", artist);
            push_optional_str(&mut body, "album", album);
            push_optional_str(&mut body, "cover_url", cover_url);
            if let Some(v) = duration_ms {
                body.insert("duration_ms".to_string(), json!(v));
            }
            if let Some(v) = allow_playlist {
                body.insert("allow_playlist".to_string(), json!(v));
            }
            if let Some(limit) = max_items {
                body.insert(
                    "limit".to_string(),
                    json!(validate_bounded(limit, 1, MAX_LIST_ITEMS, "max_items")?),
                );
            }
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/queue/ytdlp", Some(Value::Object(body))).await
        }

        TsBotCommand::QueueUrl(args) => {
            let QueueUrlArgs {
                url,
                title,
                artist,
                album,
                cover_url,
                play_now,
            } = *args;
            let mut body = serde_json::Map::new();
            body.insert("url".to_string(), json!(validate_http_url(&url, "url")?));
            push_optional_str(&mut body, "title", title);
            push_optional_str(&mut body, "artist", artist);
            push_optional_str(&mut body, "album", album);
            push_optional_str(&mut body, "cover_url", cover_url);
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/queue/url", Some(Value::Object(body))).await
        }

        TsBotCommand::QueueLocal {
            path,
            recursive,
            max_items,
            play_now,
        } => {
            let mut body = serde_json::Map::new();
            body.insert(
                "path".to_string(),
                json!(validate_relative_local_path(&path, "path")?),
            );
            if let Some(v) = recursive {
                body.insert("recursive".to_string(), json!(v));
            }
            if let Some(limit) = max_items {
                body.insert(
                    "limit".to_string(),
                    json!(validate_bounded(limit, 1, MAX_LIST_ITEMS, "max_items")?),
                );
            }
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/queue/local", Some(Value::Object(body))).await
        }

        TsBotCommand::ResolveShare {
            text,
            enqueue,
            play_now,
        } => {
            let mut body = serde_json::Map::new();
            body.insert("text".to_string(), json!(require_non_empty(&text, "text")?));
            if let Some(v) = enqueue {
                body.insert("enqueue".to_string(), json!(v));
            }
            if let Some(v) = play_now {
                body.insert("play_now".to_string(), json!(v));
            }
            http.post("/resolve/share", Some(Value::Object(body))).await
        }

        TsBotCommand::QueueList { max_items } => {
            let limit = match max_items {
                Some(n) => usize::try_from(validate_bounded(n, 1, MAX_LIST_ITEMS, "max_items")?)
                    .unwrap_or(DEFAULT_QUEUE_LIST_LIMIT),
                None => DEFAULT_QUEUE_LIST_LIMIT,
            };
            let value = http.get("/queue", &[]).await?;
            Ok(cap_array_response(value, limit))
        }

        TsBotCommand::QueuePlay { queue_item_id } => {
            let id = require_positive_id(queue_item_id, "queue_item_id")?;
            http.post(&format!("/queue/{id}/play"), None).await
        }

        TsBotCommand::QueueRemove { queue_item_id } => {
            let id = require_positive_id(queue_item_id, "queue_item_id")?;
            http.delete(&format!("/queue/{id}")).await
        }

        TsBotCommand::QueueClear => http.delete("/queue").await,
        TsBotCommand::QueueDeduplicate => http.post("/queue/deduplicate", None).await,
        TsBotCommand::QueueShuffleOrder => http.post("/queue/shuffle-order", None).await,

        TsBotCommand::SavedQueues => http.get("/saved-queues", &[]).await,

        TsBotCommand::SaveQueue {
            name,
            description,
            overwrite,
        } => {
            let mut body = serde_json::Map::new();
            body.insert("name".to_string(), json!(require_non_empty(&name, "name")?));
            push_optional_str(&mut body, "description", description);
            // 安全默认：未显式传 overwrite 时显式发送 false，防止后端默认 true 静默覆盖已有歌单
            body.insert("overwrite".to_string(), json!(overwrite.unwrap_or(false)));
            http.post("/saved-queues", Some(Value::Object(body))).await
        }

        TsBotCommand::LoadSavedQueue {
            saved_queue_id,
            load_mode,
            auto_play,
        } => {
            let id = require_positive_id(saved_queue_id, "saved_queue_id")?;
            let mut body = serde_json::Map::new();
            if let Some(mode) = load_mode {
                body.insert("mode".to_string(), json!(mode.as_str()));
            }
            if let Some(v) = auto_play {
                body.insert("auto_play".to_string(), json!(v));
            }
            http.post(
                &format!("/saved-queues/{id}/load"),
                Some(Value::Object(body)),
            )
            .await
        }

        TsBotCommand::DeleteSavedQueue { saved_queue_id } => {
            let id = require_positive_id(saved_queue_id, "saved_queue_id")?;
            http.delete(&format!("/saved-queues/{id}")).await
        }

        TsBotCommand::History { max_items } => {
            let limit = match max_items {
                Some(n) => usize::try_from(validate_bounded(n, 1, MAX_LIST_ITEMS, "max_items")?)
                    .unwrap_or(DEFAULT_HISTORY_LIMIT),
                None => DEFAULT_HISTORY_LIMIT,
            };
            let value = http.get("/history", &[]).await?;
            Ok(cap_array_response(value, limit))
        }

        TsBotCommand::HistoryStats { days } => {
            let mut query: Vec<(&str, String)> = Vec::new();
            if let Some(days) = days {
                let valid_days = validate_bounded(days, 0, MAX_HISTORY_STATS_DAYS, "days")?;
                query.push(("days", valid_days.to_string()));
            }
            let refs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
            http.get("/history/stats", &refs).await
        }

        TsBotCommand::ReplayHistory {
            history_id,
            play_now,
            level,
            quality,
        } => {
            let id = require_positive_id(history_id, "history_id")?;
            let mut query: Vec<(&str, String)> = Vec::new();
            if let Some(v) = play_now {
                query.push(("play_now", v.to_string()));
            }
            if let Some(level) = level {
                query.push(("level", level.as_str().to_string()));
            }
            if let Some(quality) = quality {
                query.push(("quality", quality.as_str().to_string()));
            }
            let refs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
            http.post_query(&format!("/history/{id}/replay"), &refs)
                .await
        }

        TsBotCommand::Lyrics { queue_item_id } => {
            let id = require_positive_id(queue_item_id, "queue_item_id")?;
            http.get(&format!("/lyrics/{id}"), &[]).await
        }

        TsBotCommand::Repeat { repeat_mode } => {
            http.post("/voice/repeat", Some(json!({"mode": repeat_mode.as_str()})))
                .await
        }

        TsBotCommand::Shuffle { shuffle_enabled } => {
            http.post("/voice/shuffle", Some(json!({"enabled": shuffle_enabled})))
                .await
        }

        TsBotCommand::Volume { volume_percent } => {
            let vol = validate_bounded(volume_percent, 0, 200, "volume_percent")?;
            http.put("/voice/volume", json!({"volume_percent": vol}))
                .await
        }

        TsBotCommand::Fx {
            fx_pan,
            fx_width,
            fx_swap_lr,
            fx_bass_db,
            fx_reverb_mix,
            fx_preset,
        } => {
            let mut body = serde_json::Map::new();
            if let Some(v) = fx_pan {
                body.insert("pan".to_string(), json!(require_finite(v, "fx_pan")?));
            }
            if let Some(v) = fx_width {
                body.insert("width".to_string(), json!(require_finite(v, "fx_width")?));
            }
            if let Some(v) = fx_swap_lr {
                body.insert("swap_lr".to_string(), json!(v));
            }
            if let Some(v) = fx_bass_db {
                body.insert(
                    "bass_db".to_string(),
                    json!(require_finite(v, "fx_bass_db")?),
                );
            }
            if let Some(v) = fx_reverb_mix {
                body.insert(
                    "reverb_mix".to_string(),
                    json!(require_finite(v, "fx_reverb_mix")?),
                );
            }
            if let Some(preset) = fx_preset {
                body.insert("preset".to_string(), json!(preset.as_str()));
            }
            if body.is_empty() {
                return http.get("/voice/fx", &[]).await;
            }
            http.put("/voice/fx", Value::Object(body)).await
        }

        TsBotCommand::SleepTimer {
            sleep_timer_mode,
            sleep_timer_minutes,
        } => match sleep_timer_mode {
            None => {
                if sleep_timer_minutes.is_some() {
                    return Err(anyhow::anyhow!(
                        "sleep_timer_mode must be 'minutes' when sleep_timer_minutes is set"
                    ));
                }
                http.get("/voice/sleep-timer", &[]).await
            }
            Some(SleepTimerMode::Off) => http.delete("/voice/sleep-timer").await,
            Some(SleepTimerMode::AfterTrack) => {
                http.put("/voice/sleep-timer", json!({"mode": "after_track"}))
                    .await
            }
            Some(SleepTimerMode::Minutes) => {
                let mins = sleep_timer_minutes
                    .ok_or_else(|| anyhow::anyhow!("Missing sleep_timer_minutes"))?;
                let mins =
                    validate_bounded(mins, 1, MAX_SLEEP_TIMER_MINUTES, "sleep_timer_minutes")?;
                http.put(
                    "/voice/sleep-timer",
                    json!({"mode": "minutes", "minutes": mins}),
                )
                .await
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;

    #[derive(Debug)]
    struct CapturedRequest {
        method: String,
        target: String,
        body: String,
    }

    type MockServer = (
        String,
        oneshot::Receiver<CapturedRequest>,
        tokio::task::JoinHandle<()>,
    );

    async fn spawn_mock_server(status_line: &'static str, response_body: String) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut header_end = None;
            let mut content_length = 0usize;
            loop {
                let mut chunk = [0u8; 4096];
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&buf[..pos]);
                        for line in headers.lines().skip(1) {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_length = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if header_end.is_some_and(|end| buf.len() >= end + content_length) {
                    break;
                }
            }
            let end = header_end.unwrap_or(buf.len());
            let head = String::from_utf8_lossy(&buf[..end]);
            let first_line = head.lines().next().unwrap_or("");
            let mut parts = first_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let target = parts.next().unwrap_or("").to_string();
            let body = String::from_utf8_lossy(&buf[end..buf.len().min(end + content_length)])
                .into_owned();
            let _ = tx.send(CapturedRequest {
                method,
                target,
                body,
            });
            let reply = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        });
        (format!("http://{addr}"), rx, server)
    }

    fn test_backend(base_url: &str) -> HttpBackend {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        HttpBackend::with_clients(base_url, client.clone(), client)
    }

    async fn run_captured(action: &str, args: Value, response: Value) -> (Value, CapturedRequest) {
        let (base_url, rx, server) = spawn_mock_server("200 OK", response.to_string()).await;
        let http = test_backend(&base_url);
        let out = execute_with_backend(action, &args, &http).await.unwrap();
        let req = rx.await.unwrap();
        server.await.unwrap();
        (out, req)
    }

    #[tokio::test]
    async fn playback_status_features_and_controls_hit_expected_routes() {
        let (_, req) = run_captured("status", json!({}), json!({"state": "playing"})).await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/voice/status");

        let (_, req) = run_captured("features", json!({}), json!({"kugou_enabled": true})).await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/features");

        for (action, path) in [
            ("play", "/voice/play"),
            ("pause", "/voice/pause"),
            ("stop", "/voice/stop"),
            ("next", "/voice/next"),
            ("previous", "/voice/previous"),
            ("skip", "/voice/skip"),
        ] {
            let (_, req) = run_captured(action, json!({}), json!({"ok": true})).await;
            assert_eq!(req.method, "POST");
            assert_eq!(req.target, path);
        }

        let (_, req) = run_captured("seek", json!({"seek_time": 42.5}), json!({"ok": true})).await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/voice/seek");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"time": 42.5})
        );

        let (_, req) = run_captured(
            "repeat",
            json!({"repeat_mode": "once"}),
            json!({"ok": true, "mode": "once"}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/voice/repeat");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"mode": "once"})
        );

        let (_, req) = run_captured(
            "shuffle",
            json!({"shuffle_enabled": true}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/voice/shuffle");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"enabled": true})
        );

        let (_, req) =
            run_captured("volume", json!({"volume_percent": 85}), json!({"ok": true})).await;
        assert_eq!(req.method, "PUT");
        assert_eq!(req.target, "/voice/volume");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"volume_percent": 85})
        );
    }

    #[tokio::test]
    async fn fx_reads_when_empty_and_updates_with_presets() {
        let (_, req) = run_captured("fx", json!({}), json!({"preset": "none"})).await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/voice/fx");

        let (_, req) = run_captured(
            "fx",
            json!({"fx_preset": "nightcore", "fx_bass_db": 4.0, "fx_swap_lr": true}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "PUT");
        assert_eq!(req.target, "/voice/fx");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"preset": "nightcore", "bass_db": 4.0, "swap_lr": true})
        );
    }

    #[tokio::test]
    async fn sleep_timer_supports_get_put_and_delete() {
        let (_, req) = run_captured("sleep_timer", json!({}), json!({"mode": "off"})).await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/voice/sleep-timer");

        let (_, req) = run_captured(
            "sleep_timer",
            json!({"sleep_timer_mode": "off"}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "DELETE");
        assert_eq!(req.target, "/voice/sleep-timer");

        let (_, req) = run_captured(
            "sleep_timer",
            json!({"sleep_timer_mode": "after_track"}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "PUT");
        assert_eq!(req.target, "/voice/sleep-timer");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"mode": "after_track"})
        );

        let (_, req) = run_captured(
            "sleep_timer",
            json!({"sleep_timer_mode": "minutes", "sleep_timer_minutes": 30}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "PUT");
        assert_eq!(req.target, "/voice/sleep-timer");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"mode": "minutes", "minutes": 30})
        );
    }

    #[tokio::test]
    async fn search_routes_all_seven_sources() {
        let (_, req) = run_captured("search", json!({"keywords": "abc"}), json!({"raw": {}})).await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/search?keywords=abc&limit=20");

        let (_, req) = run_captured(
            "search",
            json!({"keywords": "abc", "source": "netease", "limit": 10, "page": 2}),
            json!({"raw": {}}),
        )
        .await;
        assert_eq!(req.target, "/search?keywords=abc&limit=10&offset=10");

        let (_, req) = run_captured(
            "search",
            json!({"keywords": "abc", "source": "qqmusic", "limit": 15, "page": 2}),
            json!({"songs": []}),
        )
        .await;
        assert_eq!(
            req.target,
            "/qqmusic/search/songs?keywords=abc&limit=15&page=2"
        );

        let (_, req) = run_captured(
            "search",
            json!({"keywords": "abc", "source": "bilibili", "limit": 10, "page": 3}),
            json!({"items": []}),
        )
        .await;
        assert_eq!(
            req.target,
            "/bilibili/search/videos?keywords=abc&limit=10&page=3"
        );

        let (_, req) = run_captured(
            "search",
            json!({"keywords": "abc", "source": "kugou", "limit": 12, "page": 2}),
            json!({"songs": []}),
        )
        .await;
        assert_eq!(req.target, "/kugou/search?keywords=abc&limit=12&page=2");

        let (_, req) = run_captured(
            "search",
            json!({"keywords": "abc", "source": "jellyfin", "limit": 5, "page": 3}),
            json!({"songs": []}),
        )
        .await;
        assert_eq!(
            req.target,
            "/jellyfin/search?keywords=abc&limit=5&offset=10"
        );

        let (_, req) = run_captured(
            "search",
            json!({"keywords": "abc", "source": "ytdlp", "limit": 8}),
            json!({"items": []}),
        )
        .await;
        assert_eq!(req.target, "/sources/ytdlp/search?keywords=abc&limit=8");

        let (_, req) = run_captured(
            "search",
            json!({"source": "local", "path": "ost", "keywords": "bgm", "limit": 25}),
            json!({"items": []}),
        )
        .await;
        assert_eq!(req.target, "/sources/local?limit=25&dir=ost&q=bgm");

        let (_, req) =
            run_captured("search", json!({"source": "local"}), json!({"items": []})).await;
        assert_eq!(req.target, "/sources/local?limit=20");
    }

    #[tokio::test]
    async fn enqueue_and_share_actions_send_exact_payloads() {
        let (_, req) = run_captured(
            "queue_netease",
            json!({
                "song_id": "123",
                "title": "Song",
                "artist": "Artist",
                "level": "jymaster",
                "play_now": true
            }),
            json!({"ok": true, "id": 1}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/queue/netease");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"song_id": "123", "title": "Song", "artist": "Artist", "level": "jymaster", "play_now": true})
        );

        let (_, req) = run_captured(
            "queue_qqmusic",
            json!({
                "song_mid": "001",
                "title": "Song",
                "quality": "m4a",
                "album_mid": "alb1"
            }),
            json!({"ok": true, "id": 2}),
        )
        .await;
        assert_eq!(req.target, "/queue/qqmusic");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"song_mid": "001", "title": "Song", "quality": "m4a", "album_mid": "alb1"})
        );

        let (_, req) = run_captured(
            "queue_bilibili",
            json!({
                "video_id": "BV1xx411c7mD",
                "title": "Demo",
                "include_all_pages": true,
                "play_now": true
            }),
            json!({"ok": true, "id": 3}),
        )
        .await;
        assert_eq!(req.target, "/queue/bilibili");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"video_id": "BV1xx411c7mD", "title": "Demo", "include_all_pages": true, "play_now": true})
        );

        let (_, req) = run_captured(
            "queue_bilibili_collection",
            json!({"url": "https://www.bilibili.com/medialist/detail/ml123", "max_items": 50}),
            json!({"ok": true, "count": 10}),
        )
        .await;
        assert_eq!(req.target, "/queue/bilibili/collection");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"url": "https://www.bilibili.com/medialist/detail/ml123", "limit": 50})
        );

        let (_, req) = run_captured(
            "queue_kugou",
            json!({"song_id": "abc123", "title": "KG", "play_now": false}),
            json!({"ok": true, "id": 4}),
        )
        .await;
        assert_eq!(req.target, "/queue/kugou");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"song_id": "abc123", "title": "KG", "play_now": false})
        );

        let (_, req) = run_captured(
            "queue_jellyfin",
            json!({"jellyfin_item_id": "jf99", "title": "JF", "play_now": true}),
            json!({"ok": true, "id": 5}),
        )
        .await;
        assert_eq!(req.target, "/queue/jellyfin");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"item_id": "jf99", "title": "JF", "play_now": true})
        );

        let (_, req) = run_captured(
            "queue_ytdlp",
            json!({"url": "https://youtu.be/dQw4w9WgXcQ", "allow_playlist": true, "max_items": 20}),
            json!({"ok": true, "id": 6}),
        )
        .await;
        assert_eq!(req.target, "/queue/ytdlp");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"url": "https://youtu.be/dQw4w9WgXcQ", "allow_playlist": true, "limit": 20})
        );

        let (_, req) = run_captured(
            "queue_url",
            json!({"url": "https://stream.example.com/live.mp3", "title": "Radio", "play_now": true}),
            json!({"ok": true, "id": 7}),
        )
        .await;
        assert_eq!(req.target, "/queue/url");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"url": "https://stream.example.com/live.mp3", "title": "Radio", "play_now": true})
        );

        let (_, req) = run_captured(
            "queue_local",
            json!({"path": "albums/ost", "recursive": true, "max_items": 30, "play_now": false}),
            json!({"ok": true, "count": 5}),
        )
        .await;
        assert_eq!(req.target, "/queue/local");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"path": "albums/ost", "recursive": true, "limit": 30, "play_now": false})
        );

        let (_, req) = run_captured(
            "resolve_share",
            json!({"text": "https://open.spotify.com/track/abc", "enqueue": true, "play_now": true}),
            json!({"matched": true, "enqueued": true}),
        )
        .await;
        assert_eq!(req.target, "/resolve/share");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"text": "https://open.spotify.com/track/abc", "enqueue": true, "play_now": true})
        );
    }

    #[tokio::test]
    async fn queue_saved_queue_history_and_lyrics_actions_work() {
        let (out, req) = run_captured(
            "queue_list",
            json!({"max_items": 2}),
            json!([{"id": 1}, {"id": 2}, {"id": 3}]),
        )
        .await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/queue");
        assert_eq!(out["total"], 3);
        assert_eq!(out["truncated"], true);
        assert_eq!(out["items"].as_array().unwrap().len(), 2);

        let (_, req) = run_captured(
            "queue_play",
            json!({"queue_item_id": 9}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/queue/9/play");

        let (_, req) = run_captured(
            "queue_remove",
            json!({"queue_item_id": 9}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "DELETE");
        assert_eq!(req.target, "/queue/9");

        let (_, req) = run_captured("queue_clear", json!({}), json!({"ok": true})).await;
        assert_eq!(req.method, "DELETE");
        assert_eq!(req.target, "/queue");

        let (_, req) = run_captured(
            "queue_deduplicate",
            json!({}),
            json!({"ok": true, "removed": 1}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/queue/deduplicate");

        let (_, req) = run_captured("queue_shuffle_order", json!({}), json!({"ok": true})).await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/queue/shuffle-order");

        let (_, req) = run_captured(
            "saved_queues",
            json!({}),
            json!({"enabled": true, "items": []}),
        )
        .await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/saved-queues");

        let (_, req) = run_captured(
            "save_queue",
            json!({"name": "raid-night", "description": "boss BGM"}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/saved-queues");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"name": "raid-night", "description": "boss BGM", "overwrite": false})
        );

        let (_, req) = run_captured(
            "save_queue",
            json!({"name": "raid-night", "overwrite": true}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/saved-queues");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"name": "raid-night", "overwrite": true})
        );

        let (_, req) = run_captured(
            "load_saved_queue",
            json!({"saved_queue_id": 4, "load_mode": "append", "auto_play": false}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/saved-queues/4/load");
        assert_eq!(
            serde_json::from_str::<Value>(&req.body).unwrap(),
            json!({"mode": "append", "auto_play": false})
        );

        let (_, req) = run_captured(
            "delete_saved_queue",
            json!({"saved_queue_id": 4}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "DELETE");
        assert_eq!(req.target, "/saved-queues/4");

        let (out, req) = run_captured(
            "history",
            json!({"max_items": 1}),
            json!([{"id": 10}, {"id": 9}]),
        )
        .await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/history");
        assert_eq!(out["total"], 2);
        assert_eq!(out["truncated"], true);
        assert_eq!(out["items"].as_array().unwrap().len(), 1);

        let (_, req) = run_captured(
            "history_stats",
            json!({"days": 7}),
            json!({"total_plays": 12}),
        )
        .await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/history/stats?days=7");

        let (_, req) = run_captured(
            "replay_history",
            json!({"history_id": 10, "play_now": false, "level": "hires", "quality": "320"}),
            json!({"ok": true}),
        )
        .await;
        assert_eq!(req.method, "POST");
        assert_eq!(
            req.target,
            "/history/10/replay?play_now=false&level=hires&quality=320"
        );

        let (_, req) =
            run_captured("lyrics", json!({"queue_item_id": 5}), json!({"lyrics": []})).await;
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/lyrics/5");
    }

    #[tokio::test]
    async fn validation_rejects_bad_inputs_before_sending_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());

        let invalid_cases = [
            ("unknown_action", json!({})),
            ("seek", json!({"seek_time": -1.0})),
            ("search", json!({"keywords": "   "})),
            ("search", json!({"keywords": "a", "source": "spotify"})),
            ("search", json!({"keywords": "a", "limit": 51})),
            ("search", json!({"keywords": "a", "page": 0})),
            (
                "search",
                json!({"keywords": "a", "source": "ytdlp", "page": 2}),
            ),
            ("search", json!({"source": "local", "path": "../secret"})),
            ("search", json!({"source": "local", "path": "/etc/passwd"})),
            (
                "queue_qqmusic",
                json!({"song_mid": "001", "title": "T", "quality": "flac"}),
            ),
            (
                "queue_netease",
                json!({"song_id": "1", "title": "T", "level": "ultra"}),
            ),
            ("queue_url", json!({"url": "file:///etc/passwd"})),
            (
                "queue_url",
                json!({"url": "https://user:pass@example.com/a.mp3"}),
            ),
            ("queue_ytdlp", json!({"url": "not-a-url"})),
            ("queue_local", json!({"path": "../outside.mp3"})),
            ("queue_local", json!({"path": "/abs/file.mp3"})),
            ("queue_local", json!({"path": "C:\\music\\a.mp3"})),
            ("queue_local", json!({"path": "ok.mp3", "max_items": 201})),
            ("queue_play", json!({"queue_item_id": 0})),
            ("queue_remove", json!({})),
            ("repeat", json!({"repeat_mode": "loop"})),
            ("volume", json!({"volume_percent": 201})),
            ("fx", json!({"fx_preset": "unknown"})),
            ("sleep_timer", json!({"sleep_timer_mode": "minutes"})),
            (
                "sleep_timer",
                json!({"sleep_timer_mode": "minutes", "sleep_timer_minutes": 721}),
            ),
            ("sleep_timer", json!({"sleep_timer_minutes": 10})),
            (
                "load_saved_queue",
                json!({"saved_queue_id": 1, "load_mode": "merge"}),
            ),
            ("history_stats", json!({"days": 4000})),
        ];

        let http = test_backend(&base_url);
        for (action, args) in invalid_cases {
            let err = execute_with_backend(action, &args, &http)
                .await
                .unwrap_err();
            assert!(!err.to_string().is_empty(), "expected error for {action}");
        }

        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(20), listener.accept())
                .await
                .is_err(),
            "invalid inputs must fail before opening an HTTP connection"
        );
    }

    #[tokio::test]
    async fn propagates_non_success_http_status_with_path_and_body() {
        let (base_url, rx, server) =
            spawn_mock_server("403 Forbidden", r#"{"detail":"disabled"}"#.to_string()).await;
        let http = test_backend(&base_url);
        let err = execute_with_backend("saved_queues", &json!({}), &http)
            .await
            .unwrap_err();
        rx.await.unwrap();
        server.await.unwrap();
        let msg = err.to_string();
        assert!(msg.contains("403"));
        assert!(msg.contains("/saved-queues"));
        assert!(msg.contains("disabled"));
    }

    #[tokio::test]
    async fn rejects_oversized_backend_response_body() {
        let oversized = "x".repeat(MAX_RESPONSE_BYTES + 1);
        let (base_url, rx, server) = spawn_mock_server("200 OK", oversized).await;
        let http = test_backend(&base_url);
        let err = execute_with_backend("queue_list", &json!({}), &http)
            .await
            .unwrap_err();
        rx.await.unwrap();
        let _ = server.await;
        assert!(err.to_string().contains("exceeds"));
    }

    #[test]
    fn supported_actions_are_unique_and_command_stays_compact() {
        let unique: BTreeSet<&str> = SUPPORTED_ACTIONS.iter().copied().collect();
        assert_eq!(unique.len(), SUPPORTED_ACTIONS.len());
        assert!(
            std::mem::size_of::<TsBotCommand>() <= 128,
            "TsBotCommand size {} grew too large",
            std::mem::size_of::<TsBotCommand>()
        );
    }

    #[tokio::test]
    async fn truncates_long_multibyte_non_success_error_body() {
        let long_error = "错".repeat(MAX_ERROR_BODY_CHARS + 500);
        let (base_url, rx, server) =
            spawn_mock_server("500 Internal Server Error", long_error).await;
        let http = test_backend(&base_url);
        let err = execute_with_backend("status", &json!({}), &http)
            .await
            .unwrap_err();
        rx.await.unwrap();
        server.await.unwrap();

        let msg = err.to_string();
        assert!(msg.starts_with("HTTP 500 Internal Server Error from /voice/status: "));
        assert!(msg.ends_with(ERROR_BODY_TRUNCATED_SUFFIX));
        let body_part = msg
            .strip_prefix("HTTP 500 Internal Server Error from /voice/status: ")
            .unwrap();
        assert!(
            body_part.chars().count() <= MAX_ERROR_BODY_CHARS,
            "error body excerpt was {} chars (cap {})",
            body_part.chars().count(),
            MAX_ERROR_BODY_CHARS
        );
        assert!(body_part.contains('错'));
        assert!(body_part.contains('…'));
    }

    #[test]
    fn command_timeout_tier_marks_only_slow_actions() {
        let sample_args = |action: &str| -> Value {
            match action {
                "seek" => json!({"seek_time": 1.0}),
                "search" => json!({"keywords": "abc"}),
                "queue_netease" => json!({"song_id": "1", "title": "t"}),
                "queue_qqmusic" => json!({"song_mid": "1", "title": "t"}),
                "queue_bilibili" => json!({"video_id": "BV1", "title": "t"}),
                "queue_bilibili_collection" | "queue_ytdlp" | "queue_url" => {
                    json!({"url": "https://example.com/a"})
                }
                "queue_kugou" => json!({"song_id": "1"}),
                "queue_jellyfin" => json!({"jellyfin_item_id": "1"}),
                "queue_local" => json!({"path": "a.mp3"}),
                "resolve_share" => json!({"text": "https://example.com/s"}),
                "queue_play" | "queue_remove" | "lyrics" => json!({"queue_item_id": 1}),
                "save_queue" => json!({"name": "fav"}),
                "load_saved_queue" | "delete_saved_queue" => json!({"saved_queue_id": 1}),
                "replay_history" => json!({"history_id": 1}),
                "repeat" => json!({"repeat_mode": "none"}),
                "shuffle" => json!({"shuffle_enabled": true}),
                "volume" => json!({"volume_percent": 50}),
                _ => json!({}),
            }
        };

        for &action in SUPPORTED_ACTIONS {
            let cmd = parse_command(action, &sample_args(action)).unwrap();
            let expected_slow = matches!(
                action,
                "resolve_share" | "queue_ytdlp" | "queue_bilibili_collection"
            );
            assert_eq!(
                cmd.uses_slow_timeout(),
                expected_slow,
                "unexpected timeout tier for action '{action}'"
            );
        }

        for &source in SEARCH_SOURCES {
            let args = if source == "local" {
                json!({"source": source})
            } else {
                json!({"source": source, "keywords": "test"})
            };
            let cmd = parse_command("search", &args).unwrap();
            assert_eq!(
                cmd.uses_slow_timeout(),
                source == "ytdlp",
                "unexpected timeout tier for search(source='{source}')"
            );
        }
    }

    #[tokio::test]
    async fn slow_and_default_actions_route_to_their_own_timeout_clients() {
        async fn spawn_delayed_server(
            delay: std::time::Duration,
        ) -> (String, tokio::task::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                tokio::time::sleep(delay).await;
                let body = r#"{"ok":true}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
            (format!("http://{addr}"), server)
        }

        let default_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_millis(60))
            .build()
            .unwrap();
        let slow_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap();

        // 常规动作使用 default_client（60ms），在 180ms 延迟下超时
        let (base_url, server) = spawn_delayed_server(std::time::Duration::from_millis(180)).await;
        let http =
            HttpBackend::with_clients(&base_url, default_client.clone(), slow_client.clone());
        let fast_err = execute_with_backend("status", &json!({}), &http)
            .await
            .unwrap_err();
        assert!(
            fast_err
                .downcast_ref::<reqwest::Error>()
                .is_some_and(reqwest::Error::is_timeout),
            "expected timeout on default client, got: {fast_err:#}"
        );
        let _ = server.await;

        // 慢解析动作使用 slow_client（2s），在同一延迟下成功
        for (action, args) in [
            ("resolve_share", json!({"text": "https://example.com/s"})),
            ("queue_ytdlp", json!({"url": "https://youtu.be/abc"})),
            (
                "queue_bilibili_collection",
                json!({"url": "https://www.bilibili.com/medialist/detail/ml1"}),
            ),
            ("search", json!({"source": "ytdlp", "keywords": "test"})),
        ] {
            let (base_url, server) =
                spawn_delayed_server(std::time::Duration::from_millis(180)).await;
            let http =
                HttpBackend::with_clients(&base_url, default_client.clone(), slow_client.clone());
            let out = execute_with_backend(action, &args, &http)
                .await
                .unwrap_or_else(|e| panic!("slow action '{action}' should use slow_client: {e}"));
            assert_eq!(out["ok"], true);
            server.await.unwrap();
        }
    }
}
