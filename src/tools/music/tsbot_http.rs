use crate::tools::http::shared_client;
use anyhow::Result;
use serde_json::{json, Value};
use url::Url;

/// 音乐 HTTP 后端的请求总超时（秒）；涵盖 yt-dlp / 分享短链 / Spotify 桥接等上游解析耗时
const TIMEOUT_SECS: u64 = 30;
const DEFAULT_SEARCH_LIMIT: u64 = 20;
const MAX_SEARCH_LIMIT: u64 = 50;
const DEFAULT_QUEUE_LIST_LIMIT: usize = 50;
const DEFAULT_HISTORY_LIMIT: usize = 20;
const MAX_LIST_LIMIT: u64 = 200;
const MAX_HISTORY_STATS_DAYS: u64 = 3650;
const MAX_SLEEP_TIMER_MINUTES: u64 = 720;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchSource {
    Netease,
    QqMusic,
    Bilibili,
    Kugou,
    Jellyfin,
    Ytdlp,
    Local,
}

impl SearchSource {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "netease" => Ok(Self::Netease),
            "qqmusic" => Ok(Self::QqMusic),
            "bilibili" => Ok(Self::Bilibili),
            "kugou" => Ok(Self::Kugou),
            "jellyfin" => Ok(Self::Jellyfin),
            "ytdlp" => Ok(Self::Ytdlp),
            "local" => Ok(Self::Local),
            other => Err(anyhow::anyhow!(
                "source '{}' is unsupported, expected one of: {}",
                other,
                SEARCH_SOURCES.join(", ")
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepeatMode {
    None,
    Once,
    All,
    One,
}

impl RepeatMode {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "none" => Ok(Self::None),
            "once" => Ok(Self::Once),
            "all" => Ok(Self::All),
            "one" => Ok(Self::One),
            other => Err(anyhow::anyhow!(
                "repeat_mode '{}' is unsupported, expected one of: {}",
                other,
                REPEAT_MODES.join(", ")
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Once => "once",
            Self::All => "all",
            Self::One => "one",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "auto" => Ok(Self::Auto),
            "standard" => Ok(Self::Standard),
            "higher" => Ok(Self::Higher),
            "exhigh" => Ok(Self::Exhigh),
            "lossless" => Ok(Self::Lossless),
            "hires" => Ok(Self::Hires),
            "jyeffect" => Ok(Self::Jyeffect),
            "sky" => Ok(Self::Sky),
            "dolby" => Ok(Self::Dolby),
            "jymaster" => Ok(Self::Jymaster),
            other => Err(anyhow::anyhow!(
                "level '{}' is unsupported, expected one of: {}",
                other,
                NETEASE_LEVELS.join(", ")
            )),
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QqMusicQuality {
    M4a,
    Mp3_128,
    Mp3_320,
}

impl QqMusicQuality {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "m4a" => Ok(Self::M4a),
            "128" => Ok(Self::Mp3_128),
            "320" => Ok(Self::Mp3_320),
            other => Err(anyhow::anyhow!(
                "quality '{}' is unsupported, expected one of: {}",
                other,
                QQMUSIC_QUALITIES.join(", ")
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::M4a => "m4a",
            Self::Mp3_128 => "128",
            Self::Mp3_320 => "320",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FxPreset {
    None,
    BassBoost,
    Nightcore,
    SlowedReverb,
    EightD,
    Karaoke,
    Vaporwave,
}

impl FxPreset {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "none" => Ok(Self::None),
            "bass_boost" => Ok(Self::BassBoost),
            "nightcore" => Ok(Self::Nightcore),
            "slowed_reverb" => Ok(Self::SlowedReverb),
            "8d" => Ok(Self::EightD),
            "karaoke" => Ok(Self::Karaoke),
            "vaporwave" => Ok(Self::Vaporwave),
            other => Err(anyhow::anyhow!(
                "fx_preset '{}' is unsupported, expected one of: {}",
                other,
                FX_PRESETS.join(", ")
            )),
        }
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SleepTimerMode {
    Off,
    AfterTrack,
    Minutes,
}

impl SleepTimerMode {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "off" => Ok(Self::Off),
            "after_track" => Ok(Self::AfterTrack),
            "minutes" => Ok(Self::Minutes),
            other => Err(anyhow::anyhow!(
                "sleep_timer_mode '{}' is unsupported, expected one of: {}",
                other,
                SLEEP_TIMER_MODES.join(", ")
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SavedQueueLoadMode {
    Replace,
    Append,
}

impl SavedQueueLoadMode {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "replace" => Ok(Self::Replace),
            "append" => Ok(Self::Append),
            other => Err(anyhow::anyhow!(
                "load_mode '{}' is unsupported, expected one of: {}",
                other,
                SAVED_QUEUE_LOAD_MODES.join(", ")
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Append => "append",
        }
    }
}

pub(crate) struct HttpBackend {
    base_url: String,
    client: reqwest::Client,
}

impl HttpBackend {
    pub(crate) fn new(base_url: &str) -> Self {
        Self::with_client(base_url, shared_client(TIMEOUT_SECS))
    }

    fn with_client(base_url: &str, client: reqwest::Client) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            client,
        }
    }

    pub(crate) async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        Self::send(self.client.get(&url).query(query), path).await
    }

    pub(crate) async fn post(&self, path: &str, body: Option<Value>) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        let req = self.client.post(&url);
        let req = if let Some(b) = body {
            req.json(&b)
        } else {
            req
        };
        Self::send(req, path).await
    }

    pub(crate) async fn post_query(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        Self::send(self.client.post(&url).query(query), path).await
    }

    pub(crate) async fn put(&self, path: &str, body: Value) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        Self::send(self.client.put(&url).json(&body), path).await
    }

    pub(crate) async fn delete(&self, path: &str) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        Self::send(self.client.delete(&url), path).await
    }

    async fn send(req: reqwest::RequestBuilder, path: &str) -> Result<Value> {
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(anyhow::anyhow!("HTTP {} from {}: {}", status, path, text));
        }
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| json!({"raw": text})))
    }
}

fn optional_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(anyhow::anyhow!("Parameter '{}' must be a string", key)),
    }
}

fn required_non_empty_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    let value = optional_str(args, key)?.ok_or_else(|| anyhow::anyhow!("Missing {key}"))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(anyhow::anyhow!("{key} cannot be empty"));
    }
    Ok(trimmed)
}

fn required_http_url<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    let raw = required_non_empty_str(args, key)?;
    let parsed =
        Url::parse(raw).map_err(|_| anyhow::anyhow!("{key} must be a valid HTTP(S) URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(anyhow::anyhow!("{key} must use http or https"));
    }
    Ok(raw)
}

fn optional_bool(args: &Value, key: &str) -> Result<Option<bool>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(anyhow::anyhow!("Parameter '{}' must be a boolean", key)),
    }
}

fn optional_u64(args: &Value, key: &str) -> Result<Option<u64>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("Parameter '{}' must be a non-negative integer", key)),
    }
}

fn required_positive_u64(args: &Value, key: &str) -> Result<u64> {
    let value = optional_u64(args, key)?.ok_or_else(|| anyhow::anyhow!("Missing {key}"))?;
    if value == 0 {
        return Err(anyhow::anyhow!("{key} must be a positive integer"));
    }
    Ok(value)
}

fn optional_finite_f64(args: &Value, key: &str) -> Result<Option<f64>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let num = v
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("Parameter '{}' must be a number", key))?;
            if !num.is_finite() {
                return Err(anyhow::anyhow!("{key} must be a finite number"));
            }
            Ok(Some(num))
        }
    }
}

fn bounded_limit(args: &Value, default: u64, max: u64) -> Result<u64> {
    let limit = optional_u64(args, "limit")?.unwrap_or(default);
    if !(1..=max).contains(&limit) {
        return Err(anyhow::anyhow!("limit must be between 1 and {max}"));
    }
    Ok(limit)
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

fn insert_optional_metadata(body: &mut Value, args: &Value, keys: &[&str]) -> Result<()> {
    for &key in keys {
        if let Some(value) = optional_str(args, key)? {
            body[key] = json!(value);
        }
    }
    Ok(())
}

async fn execute_search(http: &HttpBackend, args: &Value) -> Result<Value> {
    let source = match optional_str(args, "source")? {
        Some(raw) => SearchSource::parse(raw)?,
        None => SearchSource::Netease,
    };
    let limit = bounded_limit(args, DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT)?;
    let page = optional_u64(args, "page")?.unwrap_or(1);
    if page == 0 {
        return Err(anyhow::anyhow!("page must be at least 1"));
    }
    let offset = page
        .checked_sub(1)
        .and_then(|p| p.checked_mul(limit))
        .ok_or_else(|| anyhow::anyhow!("page offset overflow"))?;

    let limit_str = limit.to_string();
    let page_str = page.to_string();
    let offset_str = offset.to_string();

    if source == SearchSource::Local {
        let query_text = optional_str(args, "keywords")?.map_or("", str::trim);
        let dir = optional_str(args, "path")?.map_or("", str::trim);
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

    let kw = required_non_empty_str(args, "keywords")?;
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

async fn execute_fx(http: &HttpBackend, args: &Value) -> Result<Value> {
    let mut body = serde_json::Map::new();
    if let Some(v) = optional_finite_f64(args, "fx_pan")? {
        body.insert("pan".to_string(), json!(v));
    }
    if let Some(v) = optional_finite_f64(args, "fx_width")? {
        body.insert("width".to_string(), json!(v));
    }
    if let Some(v) = optional_bool(args, "fx_swap_lr")? {
        body.insert("swap_lr".to_string(), json!(v));
    }
    if let Some(v) = optional_finite_f64(args, "fx_bass_db")? {
        body.insert("bass_db".to_string(), json!(v));
    }
    if let Some(v) = optional_finite_f64(args, "fx_reverb_mix")? {
        body.insert("reverb_mix".to_string(), json!(v));
    }
    if let Some(raw) = optional_str(args, "fx_preset")? {
        let preset = FxPreset::parse(raw)?;
        body.insert("preset".to_string(), json!(preset.as_str()));
    }

    if body.is_empty() {
        return http.get("/voice/fx", &[]).await;
    }
    http.put("/voice/fx", Value::Object(body)).await
}

async fn execute_sleep_timer(http: &HttpBackend, args: &Value) -> Result<Value> {
    let Some(mode_raw) = optional_str(args, "sleep_timer_mode")? else {
        if optional_u64(args, "sleep_timer_minutes")?.is_some() {
            return Err(anyhow::anyhow!(
                "sleep_timer_mode must be 'minutes' when sleep_timer_minutes is set"
            ));
        }
        return http.get("/voice/sleep-timer", &[]).await;
    };

    match SleepTimerMode::parse(mode_raw)? {
        SleepTimerMode::Off => http.delete("/voice/sleep-timer").await,
        SleepTimerMode::AfterTrack => {
            http.put("/voice/sleep-timer", json!({"mode": "after_track"}))
                .await
        }
        SleepTimerMode::Minutes => {
            let mins = optional_u64(args, "sleep_timer_minutes")?
                .ok_or_else(|| anyhow::anyhow!("Missing sleep_timer_minutes"))?;
            if !(1..=MAX_SLEEP_TIMER_MINUTES).contains(&mins) {
                return Err(anyhow::anyhow!(
                    "sleep_timer_minutes must be between 1 and {MAX_SLEEP_TIMER_MINUTES}"
                ));
            }
            http.put(
                "/voice/sleep-timer",
                json!({"mode": "minutes", "minutes": mins}),
            )
            .await
        }
    }
}

pub(crate) async fn execute(action: &str, args: &Value, base_url: &str) -> Result<Value> {
    let http = HttpBackend::new(base_url);
    execute_with_backend(action, args, &http).await
}

async fn execute_with_backend(action: &str, args: &Value, http: &HttpBackend) -> Result<Value> {
    match action {
        "status" => http.get("/voice/status", &[]).await,
        "features" => http.get("/features", &[]).await,
        "play" => http.post("/voice/play", None).await,
        "pause" => http.post("/voice/pause", None).await,
        "stop" => http.post("/voice/stop", None).await,
        "next" => http.post("/voice/next", None).await,
        "previous" => http.post("/voice/previous", None).await,
        "skip" => http.post("/voice/skip", None).await,

        "seek" => {
            let t = optional_finite_f64(args, "seek_time")?
                .ok_or_else(|| anyhow::anyhow!("Missing seek_time"))?;
            if t < 0.0 {
                return Err(anyhow::anyhow!("seek_time must be non-negative"));
            }
            http.post("/voice/seek", Some(json!({"time": t}))).await
        }

        "search" => execute_search(http, args).await,

        "queue_netease" => {
            let song_id = required_non_empty_str(args, "song_id")?;
            let title = required_non_empty_str(args, "title")?;
            let mut body = json!({
                "song_id": song_id,
                "title": title,
            });
            insert_optional_metadata(&mut body, args, &["artist", "album", "cover_url"])?;
            if let Some(raw_level) = optional_str(args, "level")? {
                body["level"] = json!(NeteaseLevel::parse(raw_level)?.as_str());
            }
            if let Some(v) = optional_u64(args, "duration_ms")? {
                body["duration_ms"] = json!(v);
            }
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/queue/netease", Some(body)).await
        }

        "queue_qqmusic" => {
            let song_mid = required_non_empty_str(args, "song_mid")?;
            let title = required_non_empty_str(args, "title")?;
            let mut body = json!({
                "song_mid": song_mid,
                "title": title,
            });
            insert_optional_metadata(&mut body, args, &["artist", "album_mid"])?;
            if let Some(raw_quality) = optional_str(args, "quality")? {
                body["quality"] = json!(QqMusicQuality::parse(raw_quality)?.as_str());
            }
            if let Some(v) = optional_u64(args, "duration_ms")? {
                body["duration_ms"] = json!(v);
            }
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/queue/qqmusic", Some(body)).await
        }

        "queue_bilibili" => {
            let video_id = required_non_empty_str(args, "video_id")?;
            let title = required_non_empty_str(args, "title")?;
            let mut body = json!({
                "video_id": video_id,
                "title": title,
            });
            insert_optional_metadata(&mut body, args, &["artist", "album", "cover_url"])?;
            if let Some(v) = optional_u64(args, "duration_ms")? {
                body["duration_ms"] = json!(v);
            }
            if let Some(v) = optional_bool(args, "include_all_pages")? {
                body["include_all_pages"] = json!(v);
            }
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/queue/bilibili", Some(body)).await
        }

        "queue_bilibili_collection" => {
            let url = required_http_url(args, "url")?;
            let mut body = json!({ "url": url });
            if args.get("limit").is_some_and(|v| !v.is_null()) {
                let limit = bounded_limit(args, 100, MAX_LIST_LIMIT)?;
                body["limit"] = json!(limit);
            }
            http.post("/queue/bilibili/collection", Some(body)).await
        }

        "queue_kugou" => {
            let song_id = required_non_empty_str(args, "song_id")?;
            let mut body = json!({ "song_id": song_id });
            insert_optional_metadata(&mut body, args, &["title", "artist", "album", "cover_url"])?;
            if let Some(v) = optional_u64(args, "duration_ms")? {
                body["duration_ms"] = json!(v);
            }
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/queue/kugou", Some(body)).await
        }

        "queue_jellyfin" => {
            let item_id = required_non_empty_str(args, "jellyfin_item_id")?;
            let mut body = json!({ "item_id": item_id });
            insert_optional_metadata(&mut body, args, &["title", "artist", "album", "cover_url"])?;
            if let Some(v) = optional_u64(args, "duration_ms")? {
                body["duration_ms"] = json!(v);
            }
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/queue/jellyfin", Some(body)).await
        }

        "queue_ytdlp" => {
            let url = required_http_url(args, "url")?;
            let mut body = json!({ "url": url });
            insert_optional_metadata(&mut body, args, &["title", "artist", "album", "cover_url"])?;
            if let Some(v) = optional_u64(args, "duration_ms")? {
                body["duration_ms"] = json!(v);
            }
            if let Some(v) = optional_bool(args, "allow_playlist")? {
                body["allow_playlist"] = json!(v);
            }
            if args.get("limit").is_some_and(|v| !v.is_null()) {
                let limit = bounded_limit(args, 50, MAX_LIST_LIMIT)?;
                body["limit"] = json!(limit);
            }
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/queue/ytdlp", Some(body)).await
        }

        "queue_url" => {
            let url = required_http_url(args, "url")?;
            let mut body = json!({ "url": url });
            insert_optional_metadata(&mut body, args, &["title", "artist", "album", "cover_url"])?;
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/queue/url", Some(body)).await
        }

        "queue_local" => {
            let path = required_non_empty_str(args, "path")?;
            let mut body = json!({ "path": path });
            if let Some(v) = optional_bool(args, "recursive")? {
                body["recursive"] = json!(v);
            }
            if args.get("limit").is_some_and(|v| !v.is_null()) {
                let limit = bounded_limit(args, 100, MAX_LIST_LIMIT)?;
                body["limit"] = json!(limit);
            }
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/queue/local", Some(body)).await
        }

        "resolve_share" => {
            let text = required_non_empty_str(args, "text")?;
            let mut body = json!({ "text": text });
            if let Some(v) = optional_bool(args, "enqueue")? {
                body["enqueue"] = json!(v);
            }
            if let Some(v) = optional_bool(args, "play_now")? {
                body["play_now"] = json!(v);
            }
            http.post("/resolve/share", Some(body)).await
        }

        "queue_list" => {
            let limit = usize::try_from(bounded_limit(
                args,
                DEFAULT_QUEUE_LIST_LIMIT as u64,
                MAX_LIST_LIMIT,
            )?)
            .unwrap_or(DEFAULT_QUEUE_LIST_LIMIT);
            let value = http.get("/queue", &[]).await?;
            Ok(cap_array_response(value, limit))
        }

        "queue_play" => {
            let id = required_positive_u64(args, "queue_item_id")?;
            http.post(&format!("/queue/{id}/play"), None).await
        }

        "queue_remove" => {
            let id = required_positive_u64(args, "queue_item_id")?;
            http.delete(&format!("/queue/{id}")).await
        }

        "queue_clear" => http.delete("/queue").await,
        "queue_deduplicate" => http.post("/queue/deduplicate", None).await,
        "queue_shuffle_order" => http.post("/queue/shuffle-order", None).await,

        "saved_queues" => http.get("/saved-queues", &[]).await,

        "save_queue" => {
            let name = required_non_empty_str(args, "name")?;
            let mut body = json!({ "name": name });
            insert_optional_metadata(&mut body, args, &["description"])?;
            if let Some(v) = optional_bool(args, "overwrite")? {
                body["overwrite"] = json!(v);
            }
            http.post("/saved-queues", Some(body)).await
        }

        "load_saved_queue" => {
            let id = required_positive_u64(args, "saved_queue_id")?;
            let mut body = json!({});
            if let Some(raw_mode) = optional_str(args, "load_mode")? {
                body["mode"] = json!(SavedQueueLoadMode::parse(raw_mode)?.as_str());
            }
            if let Some(v) = optional_bool(args, "auto_play")? {
                body["auto_play"] = json!(v);
            }
            http.post(&format!("/saved-queues/{id}/load"), Some(body))
                .await
        }

        "delete_saved_queue" => {
            let id = required_positive_u64(args, "saved_queue_id")?;
            http.delete(&format!("/saved-queues/{id}")).await
        }

        "history" => {
            let limit = usize::try_from(bounded_limit(
                args,
                DEFAULT_HISTORY_LIMIT as u64,
                MAX_LIST_LIMIT,
            )?)
            .unwrap_or(DEFAULT_HISTORY_LIMIT);
            let value = http.get("/history", &[]).await?;
            Ok(cap_array_response(value, limit))
        }

        "history_stats" => {
            let mut query: Vec<(&str, String)> = Vec::new();
            if let Some(days) = optional_u64(args, "days")? {
                if days > MAX_HISTORY_STATS_DAYS {
                    return Err(anyhow::anyhow!(
                        "days must be between 0 and {MAX_HISTORY_STATS_DAYS}"
                    ));
                }
                query.push(("days", days.to_string()));
            }
            let refs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
            http.get("/history/stats", &refs).await
        }

        "replay_history" => {
            let id = required_positive_u64(args, "history_id")?;
            let mut query: Vec<(&str, String)> = Vec::new();
            if let Some(v) = optional_bool(args, "play_now")? {
                query.push(("play_now", v.to_string()));
            }
            if let Some(raw_level) = optional_str(args, "level")? {
                let level = NeteaseLevel::parse(raw_level)?;
                query.push(("level", level.as_str().to_string()));
            }
            if let Some(raw_quality) = optional_str(args, "quality")? {
                let quality = QqMusicQuality::parse(raw_quality)?;
                query.push(("quality", quality.as_str().to_string()));
            }
            let refs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
            http.post_query(&format!("/history/{id}/replay"), &refs)
                .await
        }

        "lyrics" => {
            let id = required_positive_u64(args, "queue_item_id")?;
            http.get(&format!("/lyrics/{id}"), &[]).await
        }

        "repeat" => {
            let raw = optional_str(args, "repeat_mode")?
                .ok_or_else(|| anyhow::anyhow!("Missing repeat_mode"))?;
            let mode = RepeatMode::parse(raw)?;
            http.post("/voice/repeat", Some(json!({"mode": mode.as_str()})))
                .await
        }

        "shuffle" => {
            let enabled = optional_bool(args, "shuffle_enabled")?
                .ok_or_else(|| anyhow::anyhow!("Missing shuffle_enabled"))?;
            http.post("/voice/shuffle", Some(json!({"enabled": enabled})))
                .await
        }

        "volume" => {
            let vol = optional_u64(args, "volume_percent")?
                .ok_or_else(|| anyhow::anyhow!("Missing volume_percent"))?;
            if vol > 200 {
                return Err(anyhow::anyhow!("volume_percent must be between 0 and 200"));
            }
            http.put("/voice/volume", json!({"volume_percent": vol}))
                .await
        }

        "fx" => execute_fx(http, args).await,
        "sleep_timer" => execute_sleep_timer(http, args).await,

        _ => Err(anyhow::anyhow!("Unknown action: {}", action)),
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
        HttpBackend::with_client(base_url, client)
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
            json!({"url": "https://www.bilibili.com/medialist/detail/ml123", "limit": 50}),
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
            json!({"url": "https://youtu.be/dQw4w9WgXcQ", "allow_playlist": true, "limit": 20}),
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
            json!({"path": "albums/ost", "recursive": true, "limit": 30, "play_now": false}),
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
            json!({"limit": 2}),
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
            json!({"name": "raid-night", "description": "boss BGM", "overwrite": false}),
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
            json!({"limit": 1}),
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
                "queue_qqmusic",
                json!({"song_mid": "001", "title": "T", "quality": "flac"}),
            ),
            (
                "queue_netease",
                json!({"song_id": "1", "title": "T", "level": "ultra"}),
            ),
            ("queue_url", json!({"url": "file:///etc/passwd"})),
            ("queue_ytdlp", json!({"url": "not-a-url"})),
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

    #[test]
    fn supported_actions_are_unique() {
        let unique: BTreeSet<&str> = SUPPORTED_ACTIONS.iter().copied().collect();
        assert_eq!(unique.len(), SUPPORTED_ACTIONS.len());
    }
}
