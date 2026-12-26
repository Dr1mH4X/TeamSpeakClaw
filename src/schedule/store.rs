use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{
    DateTime, Datelike, Days, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime,
    SecondsFormat, TimeDelta, TimeZone, Timelike, Utc, Weekday,
};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, Notify};

pub const MAX_ACTIVE_SCHEDULES: usize = 64;
pub const MIN_DELAY_SECONDS: u64 = 10;
pub const SCHEDULE_TEXT_MAX_CHARS: usize = 200;
pub const MISSED_GRACE_SECS: u64 = 600;
pub const RETRY_INTERVAL_SECS: u64 = 30;
pub const MAX_IDLE_SLEEP_SECS: u64 = 30;
pub const COMPLETED_RETENTION_SECS: u64 = 86_400;

const SCHEDULE_FILE_NAME: &str = "schedules.json";
const SCHEDULE_TMP_FILE_NAME: &str = "schedules.json.tmp";
const SCHEDULE_STORE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleRepeat {
    Once,
    Daily,
    Weekly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleStatus {
    Active,
    Completed,
    Cancelled,
    Expired,
}

impl ScheduleStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleTarget {
    TsChannel,
    TsPrivate {
        uid: String,
    },
    ImChat {
        connector_id: String,
        chat_id: String,
        explicit_outbound: bool,
    },
}

impl ScheduleTarget {
    pub fn summary(&self) -> String {
        match self {
            Self::TsChannel => "ts_channel".to_string(),
            Self::TsPrivate { uid } => format!("ts_private:{uid}"),
            Self::ImChat {
                connector_id,
                chat_id,
                ..
            } => format!("im:{connector_id}:{chat_id}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleTask {
    pub id: String,
    pub text: String,
    pub due_at_utc: DateTime<Utc>,
    pub repeat: ScheduleRepeat,
    pub local_hour: u32,
    pub local_minute: u32,
    pub local_second: u32,
    pub local_weekday: Option<Weekday>,
    pub target: ScheduleTarget,
    pub speak_tts: bool,
    pub status: ScheduleStatus,
    pub creator_key: String,
    pub creator_name: String,
    pub created_at_utc: DateTime<Utc>,
    pub last_fired_at_utc: Option<DateTime<Utc>>,
    pub last_attempt_at_utc: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleView {
    pub id: String,
    pub text: String,
    pub due_at_utc: String,
    pub due_at_local: String,
    pub repeat: ScheduleRepeat,
    pub target_summary: String,
    pub speak_tts: bool,
    pub status: ScheduleStatus,
    pub creator_name: String,
    pub last_fired_at_utc: Option<String>,
}

impl ScheduleView {
    fn from_task(task: &ScheduleTask) -> Self {
        Self {
            id: task.id.clone(),
            text: task.text.clone(),
            due_at_utc: format_utc_rfc3339(task.due_at_utc),
            due_at_local: format_local_time(task.due_at_utc),
            repeat: task.repeat,
            target_summary: task.target.summary(),
            speak_tts: task.speak_tts,
            status: task.status,
            creator_name: task.creator_name.clone(),
            last_fired_at_utc: task.last_fired_at_utc.map(format_utc_rfc3339),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddScheduleRequest {
    pub text: String,
    pub due_at_utc: DateTime<Utc>,
    pub repeat: ScheduleRepeat,
    pub target: ScheduleTarget,
    pub speak_tts: bool,
    pub creator_key: String,
    pub creator_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedSchedules {
    version: u32,
    tasks: Vec<ScheduleTask>,
}

pub struct ScheduleStore {
    root_dir: PathBuf,
    file_path: PathBuf,
    tasks: Mutex<Vec<ScheduleTask>>,
    notify: Arc<Notify>,
}

impl ScheduleStore {
    pub async fn open(root_dir: PathBuf) -> Result<Self> {
        let file_path = root_dir.join(SCHEDULE_FILE_NAME);
        let tasks = match tokio::fs::read(&file_path).await {
            Ok(bytes) => {
                let persisted: PersistedSchedules = serde_json::from_slice(&bytes)
                    .with_context(|| format!("failed to parse {}", file_path.display()))?;
                if persisted.version != SCHEDULE_STORE_VERSION {
                    bail!(
                        "unsupported schedules.json version {} in {}",
                        persisted.version,
                        file_path.display()
                    );
                }
                persisted.tasks
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(err) => {
                return Err(err).with_context(|| format!("failed to read {}", file_path.display()));
            }
        };

        Ok(Self {
            root_dir,
            file_path,
            tasks: Mutex::new(tasks),
            notify: Arc::new(Notify::new()),
        })
    }

    pub fn parse_due_at(raw: &str, now_utc: DateTime<Utc>) -> Result<DateTime<Utc>> {
        let trimmed = raw.trim();
        let now_local = format_local_time(now_utc);
        if trimmed.is_empty() {
            bail!("due_at must not be empty (current local time: {now_local})");
        }

        let due_utc = parse_timestamp_to_utc(trimmed).with_context(|| {
            format!(
                "invalid due_at '{trimmed}': expected RFC 3339 or local YYYY-MM-DD HH:MM[:SS] (current local time: {now_local})"
            )
        })?;

        if due_utc <= now_utc {
            bail!(
                "due_at must be in the future (got local {}, current local time: {now_local})",
                format_local_time(due_utc)
            );
        }

        Ok(due_utc)
    }

    pub async fn add_task(&self, req: AddScheduleRequest) -> Result<ScheduleView> {
        self.add_task_at(req, Utc::now()).await
    }

    pub(crate) async fn add_task_at(
        &self,
        req: AddScheduleRequest,
        now_utc: DateTime<Utc>,
    ) -> Result<ScheduleView> {
        let text = sanitize_schedule_text(&req.text)?;
        let creator_key = req.creator_key.trim().to_string();
        if creator_key.is_empty() {
            bail!("creator_key must not be empty");
        }
        let creator_name = sanitize_label(&req.creator_name, &creator_key);
        let target = normalize_target(req.target)?;

        if req.speak_tts && matches!(target, ScheduleTarget::ImChat { .. }) {
            bail!("speak_tts is only supported for TeamSpeak targets");
        }

        if req.due_at_utc <= now_utc {
            bail!(
                "due_at must be in the future (current local time: {})",
                format_local_time(now_utc)
            );
        }

        let due_local = req.due_at_utc.with_timezone(&Local);
        let local_weekday = (req.repeat == ScheduleRepeat::Weekly).then(|| due_local.weekday());

        let mut guard = self.tasks.lock().await;
        let active_count = guard
            .iter()
            .filter(|task| task.status == ScheduleStatus::Active)
            .count();
        if active_count >= MAX_ACTIVE_SCHEDULES {
            bail!("active schedule limit reached ({MAX_ACTIVE_SCHEDULES})");
        }

        let id = generate_task_id(&guard);
        let task = ScheduleTask {
            id,
            text,
            due_at_utc: req.due_at_utc,
            repeat: req.repeat,
            local_hour: due_local.hour(),
            local_minute: due_local.minute(),
            local_second: due_local.second(),
            local_weekday,
            target,
            speak_tts: req.speak_tts,
            status: ScheduleStatus::Active,
            creator_key,
            creator_name,
            created_at_utc: now_utc,
            last_fired_at_utc: None,
            last_attempt_at_utc: None,
        };
        let view = ScheduleView::from_task(&task);

        let mut next_tasks = guard.clone();
        next_tasks.push(task);
        self.persist_tasks(&next_tasks).await?;
        *guard = next_tasks;
        drop(guard);

        self.notify.notify_one();
        Ok(view)
    }

    pub async fn list_tasks(&self, include_inactive: bool) -> Vec<ScheduleView> {
        let guard = self.tasks.lock().await;
        let mut selected: Vec<&ScheduleTask> = guard
            .iter()
            .filter(|task| include_inactive || task.status == ScheduleStatus::Active)
            .collect();

        selected.sort_by(|a, b| {
            let a_inactive = a.status != ScheduleStatus::Active;
            let b_inactive = b.status != ScheduleStatus::Active;
            a_inactive
                .cmp(&b_inactive)
                .then_with(|| a.due_at_utc.cmp(&b.due_at_utc))
                .then_with(|| a.id.cmp(&b.id))
        });

        selected.into_iter().map(ScheduleView::from_task).collect()
    }

    pub async fn cancel_task(
        &self,
        id: &str,
        caller_key: &str,
        is_admin: bool,
    ) -> Result<ScheduleView> {
        let id = id.trim();
        if id.is_empty() {
            bail!("schedule id must not be empty");
        }

        let mut guard = self.tasks.lock().await;
        let Some(pos) = guard.iter().position(|task| task.id == id) else {
            bail!("schedule '{id}' not found");
        };

        let existing = &guard[pos];
        if !is_admin && existing.creator_key != caller_key {
            bail!("only the creator or an admin can cancel schedule '{id}'");
        }
        if existing.status != ScheduleStatus::Active {
            bail!("schedule '{id}' is already {}", existing.status.as_str());
        }

        let mut next_tasks = guard.clone();
        next_tasks[pos].status = ScheduleStatus::Cancelled;
        next_tasks[pos].last_attempt_at_utc = None;
        let view = ScheduleView::from_task(&next_tasks[pos]);

        self.persist_tasks(&next_tasks).await?;
        *guard = next_tasks;
        drop(guard);

        self.notify.notify_one();
        Ok(view)
    }

    pub async fn next_wakeup_utc(&self, now_utc: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let guard = self.tasks.lock().await;
        let grace = TimeDelta::seconds(MISSED_GRACE_SECS as i64);
        let retry_interval = TimeDelta::seconds(RETRY_INTERVAL_SECS as i64);

        guard
            .iter()
            .filter(|task| task.status == ScheduleStatus::Active)
            .map(|task| {
                if task.due_at_utc > now_utc {
                    return task.due_at_utc;
                }
                if now_utc.signed_duration_since(task.due_at_utc) > grace {
                    return now_utc;
                }
                // 超过宽限窗口 +1ms 确保唤醒后 `now - due_at > grace` 严格成立，避免边界自旋
                let expire_at = task.due_at_utc + grace + TimeDelta::milliseconds(1);
                if task
                    .last_fired_at_utc
                    .is_some_and(|fired| fired >= task.due_at_utc)
                {
                    return expire_at.max(now_utc);
                }
                match task.last_attempt_at_utc {
                    None => now_utc,
                    Some(last_attempt) => {
                        let retry_at = last_attempt + retry_interval;
                        retry_at.min(expire_at).max(now_utc)
                    }
                }
            })
            .min()
    }

    pub async fn collect_due_tasks(&self, now_utc: DateTime<Utc>) -> Result<Vec<ScheduleTask>> {
        let mut guard = self.tasks.lock().await;
        let grace = TimeDelta::seconds(MISSED_GRACE_SECS as i64);
        let retention = TimeDelta::seconds(COMPLETED_RETENTION_SECS as i64);
        let retry_interval = TimeDelta::seconds(RETRY_INTERVAL_SECS as i64);

        let mut next_tasks = guard.clone();
        let mut dirty = false;

        for task in &mut next_tasks {
            if task.status != ScheduleStatus::Active {
                continue;
            }
            if now_utc.signed_duration_since(task.due_at_utc) > grace {
                match task.repeat {
                    ScheduleRepeat::Once => {
                        task.status = ScheduleStatus::Expired;
                        task.last_attempt_at_utc = None;
                    }
                    ScheduleRepeat::Daily | ScheduleRepeat::Weekly => {
                        task.due_at_utc = next_recurring_due_at_utc(task, now_utc)?;
                        task.last_attempt_at_utc = None;
                    }
                }
                dirty = true;
            }
        }

        let before_prune = next_tasks.len();
        next_tasks.retain(|task| {
            if task.status == ScheduleStatus::Active {
                return true;
            }
            let ref_time = task
                .last_fired_at_utc
                .map_or(task.due_at_utc, |fired| fired.max(task.due_at_utc))
                .max(task.created_at_utc);
            now_utc.signed_duration_since(ref_time) <= retention
        });
        if next_tasks.len() != before_prune {
            dirty = true;
        }

        if dirty {
            self.persist_tasks(&next_tasks).await?;
            *guard = next_tasks;
        }

        let mut due: Vec<ScheduleTask> = guard
            .iter()
            .filter(|task| {
                if task.status != ScheduleStatus::Active || task.due_at_utc > now_utc {
                    return false;
                }
                if task
                    .last_fired_at_utc
                    .is_some_and(|fired| fired >= task.due_at_utc)
                {
                    return false;
                }
                match task.last_attempt_at_utc {
                    None => true,
                    Some(last_attempt) => {
                        now_utc.signed_duration_since(last_attempt) >= retry_interval
                    }
                }
            })
            .cloned()
            .collect();

        due.sort_by(|a, b| {
            a.due_at_utc
                .cmp(&b.due_at_utc)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(due)
    }

    pub async fn mark_delivered(
        &self,
        id: &str,
        expected_due_at_utc: DateTime<Utc>,
        fired_at_utc: DateTime<Utc>,
    ) -> Result<()> {
        let mut guard = self.tasks.lock().await;
        let Some(pos) = guard.iter().position(|task| task.id == id) else {
            return Ok(());
        };
        if guard[pos].status != ScheduleStatus::Active
            || guard[pos].due_at_utc != expected_due_at_utc
        {
            return Ok(());
        }

        let mut next_tasks = guard.clone();
        let task = &mut next_tasks[pos];
        task.last_fired_at_utc = Some(fired_at_utc);
        task.last_attempt_at_utc = None;
        match task.repeat {
            ScheduleRepeat::Once => {
                task.status = ScheduleStatus::Completed;
            }
            ScheduleRepeat::Daily | ScheduleRepeat::Weekly => {
                let advance_after = fired_at_utc.max(expected_due_at_utc);
                task.due_at_utc = next_recurring_due_at_utc(task, advance_after)?;
            }
        }

        self.persist_tasks(&next_tasks).await?;
        *guard = next_tasks;
        Ok(())
    }

    pub async fn mark_attempt_failed(
        &self,
        id: &str,
        expected_due_at_utc: DateTime<Utc>,
        attempted_at_utc: DateTime<Utc>,
    ) -> Result<()> {
        let mut guard = self.tasks.lock().await;
        let Some(pos) = guard.iter().position(|task| task.id == id) else {
            return Ok(());
        };
        if guard[pos].status != ScheduleStatus::Active
            || guard[pos].due_at_utc != expected_due_at_utc
        {
            return Ok(());
        }

        let mut next_tasks = guard.clone();
        next_tasks[pos].last_attempt_at_utc = Some(attempted_at_utc);

        self.persist_tasks(&next_tasks).await?;
        *guard = next_tasks;
        Ok(())
    }

    pub fn notify_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }

    async fn persist_tasks(&self, tasks: &[ScheduleTask]) -> Result<()> {
        tokio::fs::create_dir_all(&self.root_dir)
            .await
            .with_context(|| format!("failed to create directory {}", self.root_dir.display()))?;

        let payload = PersistedSchedules {
            version: SCHEDULE_STORE_VERSION,
            tasks: tasks.to_vec(),
        };
        let bytes =
            serde_json::to_vec_pretty(&payload).context("failed to serialize schedule store")?;

        let tmp_path = self.root_dir.join(SCHEDULE_TMP_FILE_NAME);
        write_atomic_file(&tmp_path, &self.file_path, &bytes).await
    }
}

async fn write_atomic_file(tmp_path: &Path, target_path: &Path, bytes: &[u8]) -> Result<()> {
    let write_res = async {
        let mut file = tokio::fs::File::create(tmp_path)
            .await
            .with_context(|| format!("failed to create {}", tmp_path.display()))?;
        file.write_all(bytes)
            .await
            .with_context(|| format!("failed to write {}", tmp_path.display()))?;
        file.sync_all()
            .await
            .with_context(|| format!("failed to sync {}", tmp_path.display()))?;
        Ok::<(), anyhow::Error>(())
    }
    .await;

    if let Err(err) = write_res {
        let _ = tokio::fs::remove_file(tmp_path).await;
        return Err(err);
    }

    tokio::fs::rename(tmp_path, target_path)
        .await
        .with_context(|| {
            format!(
                "failed to replace {} with {}",
                target_path.display(),
                tmp_path.display()
            )
        })
}

fn format_utc_rfc3339(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn format_local_time(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string()
}

fn parse_timestamp_to_utc(trimmed: &str) -> Result<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok(dt.with_timezone(&Utc));
    }

    for fmt in [
        "%Y-%m-%dT%H:%M:%S%#z",
        "%Y-%m-%d %H:%M:%S%#z",
        "%Y-%m-%dT%H:%M%#z",
        "%Y-%m-%d %H:%M%#z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(trimmed, fmt) {
            return Ok(dt.with_timezone(&Utc));
        }
    }

    if let Some(stem) = trimmed
        .strip_suffix('Z')
        .or_else(|| trimmed.strip_suffix('z'))
    {
        for fmt in ["%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"] {
            if let Ok(naive) = NaiveDateTime::parse_from_str(stem, fmt) {
                return Ok(naive.and_utc());
            }
        }
    }

    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return resolve_local_naive_strict(naive);
        }
    }

    Err(anyhow!("unrecognized timestamp format"))
}

fn resolve_local_naive_strict(naive: NaiveDateTime) -> Result<DateTime<Utc>> {
    match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Ok(dt.with_timezone(&Utc)),
        LocalResult::Ambiguous(earliest, _) => Ok(earliest.with_timezone(&Utc)),
        LocalResult::None => bail!("local time '{naive}' does not exist due to DST transition"),
    }
}

fn sanitize_schedule_text(raw: &str) -> Result<String> {
    let cleaned: String = raw
        .chars()
        .filter_map(|ch| {
            if matches!(ch, '\r' | '\n' | '\t') {
                Some(' ')
            } else if ch.is_control() {
                None
            } else {
                Some(ch)
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    let len = trimmed.chars().count();
    if len == 0 {
        bail!("schedule text must not be empty");
    }
    if len > SCHEDULE_TEXT_MAX_CHARS {
        bail!("schedule text exceeds {SCHEDULE_TEXT_MAX_CHARS} characters (got {len})");
    }
    Ok(trimmed.to_string())
}

fn sanitize_label(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw.chars().filter(|ch| !ch.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn normalize_target(target: ScheduleTarget) -> Result<ScheduleTarget> {
    match target {
        ScheduleTarget::TsChannel => Ok(ScheduleTarget::TsChannel),
        ScheduleTarget::TsPrivate { uid } => {
            let Some(crate::memory::PlatformKey::TeamSpeak { uid }) =
                crate::memory::PlatformKey::for_ts(&uid)
            else {
                bail!("ts_private target requires a valid persistent TeamSpeak uid (got '{uid}')");
            };
            Ok(ScheduleTarget::TsPrivate { uid })
        }
        ScheduleTarget::ImChat {
            connector_id,
            chat_id,
            explicit_outbound,
        } => {
            let connector_id = connector_id.trim().to_string();
            let chat_id = chat_id.trim().to_string();
            if connector_id.is_empty() {
                bail!("im_chat target requires a non-empty connector_id");
            }
            if chat_id.is_empty() {
                bail!("im_chat target requires a non-empty chat_id");
            }
            Ok(ScheduleTarget::ImChat {
                connector_id,
                chat_id,
                explicit_outbound,
            })
        }
    }
}

fn generate_task_id(existing: &[ScheduleTask]) -> String {
    loop {
        let hex = uuid::Uuid::new_v4().simple().to_string();
        let candidate = format!("sch_{}", &hex[..8]);
        if !existing.iter().any(|task| task.id == candidate) {
            return candidate;
        }
    }
}

fn next_recurring_due_at_utc(
    task: &ScheduleTask,
    after_utc: DateTime<Utc>,
) -> Result<DateTime<Utc>> {
    next_recurring_due_at_in_tz(task, after_utc, &Local)
}

fn next_recurring_due_at_in_tz<Tz: TimeZone>(
    task: &ScheduleTask,
    after_utc: DateTime<Utc>,
    tz: &Tz,
) -> Result<DateTime<Utc>> {
    let target_time =
        NaiveTime::from_hms_opt(task.local_hour, task.local_minute, task.local_second).ok_or_else(
            || {
                anyhow!(
                    "invalid local wall-clock time {:02}:{:02}:{:02} on schedule '{}'",
                    task.local_hour,
                    task.local_minute,
                    task.local_second,
                    task.id
                )
            },
        )?;

    let after_local = after_utc.with_timezone(tz);
    let start_date = after_local.date_naive();

    match task.repeat {
        ScheduleRepeat::Once => bail!("cannot advance non-repeating schedule '{}'", task.id),
        ScheduleRepeat::Daily => {
            for day_offset in 0..=4u64 {
                let date = start_date
                    .checked_add_days(Days::new(day_offset))
                    .ok_or_else(|| anyhow!("date overflow advancing daily schedule"))?;
                if let Some(utc) = resolve_occurrence_in_tz(tz, date, target_time) {
                    if utc > after_utc {
                        return Ok(utc);
                    }
                }
            }
            bail!("failed to compute next daily occurrence for '{}'", task.id)
        }
        ScheduleRepeat::Weekly => {
            let weekday = task
                .local_weekday
                .unwrap_or_else(|| task.due_at_utc.with_timezone(tz).weekday());
            let days_ahead = (weekday.num_days_from_monday() + 7
                - start_date.weekday().num_days_from_monday())
                % 7;
            let first_date = start_date
                .checked_add_days(Days::new(u64::from(days_ahead)))
                .ok_or_else(|| anyhow!("date overflow advancing weekly schedule"))?;

            for week_offset in 0..=2u64 {
                let date = first_date
                    .checked_add_days(Days::new(week_offset * 7))
                    .ok_or_else(|| anyhow!("date overflow advancing weekly schedule"))?;
                if let Some(utc) = resolve_occurrence_in_tz(tz, date, target_time) {
                    if utc > after_utc {
                        return Ok(utc);
                    }
                }
            }
            bail!("failed to compute next weekly occurrence for '{}'", task.id)
        }
    }
}

/// 将指定本地日期与墙钟时间解析为 UTC；夏令时回拨取首个有效时刻，春跳空洞顺延至空洞后的首个有效分钟。
fn resolve_occurrence_in_tz<Tz: TimeZone>(
    tz: &Tz,
    date: NaiveDate,
    target_time: NaiveTime,
) -> Option<DateTime<Utc>> {
    let naive = date.and_time(target_time);
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        LocalResult::Ambiguous(earliest, _) => Some(earliest.with_timezone(&Utc)),
        LocalResult::None => {
            for mins in 1..=180i64 {
                let shifted = naive + TimeDelta::minutes(mins);
                match tz.from_local_datetime(&shifted) {
                    LocalResult::Single(dt) => return Some(dt.with_timezone(&Utc)),
                    LocalResult::Ambiguous(earliest, _) => {
                        return Some(earliest.with_timezone(&Utc));
                    }
                    LocalResult::None => {}
                }
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("tsc-schedule-{label}-{}", uuid::Uuid::new_v4()));
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn base_req(text: &str, due_at_utc: DateTime<Utc>) -> AddScheduleRequest {
        AddScheduleRequest {
            text: text.to_string(),
            due_at_utc,
            repeat: ScheduleRepeat::Once,
            target: ScheduleTarget::TsChannel,
            speak_tts: false,
            creator_key: "ts:alice".to_string(),
            creator_name: "Alice".to_string(),
        }
    }

    #[test]
    fn constants_match_policy_contract() {
        assert_eq!(MAX_ACTIVE_SCHEDULES, 64);
        assert_eq!(MIN_DELAY_SECONDS, 10);
        assert_eq!(SCHEDULE_TEXT_MAX_CHARS, 200);
        assert_eq!(MISSED_GRACE_SECS, 600);
        assert_eq!(RETRY_INTERVAL_SECS, 30);
        assert_eq!(MAX_IDLE_SLEEP_SECS, 30);
        assert_eq!(COMPLETED_RETENTION_SECS, 86_400);
    }

    #[test]
    fn parse_due_at_accepts_rfc3339_iso8601_and_local_naive_and_rejects_past() {
        let now = DateTime::parse_from_rfc3339("2026-12-26T08:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        // RFC 3339 with Z and offset
        let parsed_z = ScheduleStore::parse_due_at("2026-12-26T09:00:00Z", now).unwrap();
        assert_eq!(
            parsed_z,
            DateTime::parse_from_rfc3339("2026-12-26T09:00:00Z")
                .unwrap()
                .with_timezone(&Utc)
        );
        let parsed_offset = ScheduleStore::parse_due_at("2026-12-26T17:00:00+08:00", now).unwrap();
        assert_eq!(parsed_offset, parsed_z);

        // ISO 8601 without seconds with Z / offset
        let parsed_short_z = ScheduleStore::parse_due_at("2026-12-26T09:00Z", now).unwrap();
        assert_eq!(parsed_short_z, parsed_z);
        let parsed_short_off = ScheduleStore::parse_due_at("2026-12-26T17:00+08:00", now).unwrap();
        assert_eq!(parsed_short_off, parsed_z);

        // Local naive formats with and without seconds
        let future_local = (now + TimeDelta::hours(2)).with_timezone(&Local);
        let naive_t_sec = future_local.format("%Y-%m-%dT%H:%M:%S").to_string();
        let naive_space_sec = future_local.format("%Y-%m-%d %H:%M:%S").to_string();
        let naive_t_min = future_local.format("%Y-%m-%dT%H:%M").to_string();
        let naive_space_min = future_local.format("%Y-%m-%d %H:%M").to_string();
        assert_eq!(
            ScheduleStore::parse_due_at(&naive_t_sec, now).unwrap(),
            now + TimeDelta::hours(2)
        );
        assert_eq!(
            ScheduleStore::parse_due_at(&naive_space_sec, now).unwrap(),
            now + TimeDelta::hours(2)
        );
        assert_eq!(
            ScheduleStore::parse_due_at(&naive_t_min, now).unwrap(),
            ScheduleStore::parse_due_at(&naive_space_min, now).unwrap()
        );

        // Equal to now or past must fail and echo current local time
        let expected_local_prefix = now
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let eq_err = ScheduleStore::parse_due_at("2026-12-26T08:00:00Z", now).unwrap_err();
        assert!(eq_err.to_string().contains(&expected_local_prefix));

        let past_err = ScheduleStore::parse_due_at("2026-12-26T07:59:59Z", now).unwrap_err();
        assert!(past_err.to_string().contains(&expected_local_prefix));

        let bad_err = ScheduleStore::parse_due_at("not-a-date", now).unwrap_err();
        assert!(bad_err.to_string().contains(&expected_local_prefix));
    }

    #[test]
    fn target_serde_uses_kind_tag_and_snake_case() {
        let ch = serde_json::to_value(ScheduleTarget::TsChannel).unwrap();
        assert_eq!(ch, serde_json::json!({"kind": "ts_channel"}));

        let priv_msg = serde_json::to_value(ScheduleTarget::TsPrivate {
            uid: "abc=".to_string(),
        })
        .unwrap();
        assert_eq!(
            priv_msg,
            serde_json::json!({"kind": "ts_private", "uid": "abc="})
        );

        let im = serde_json::to_value(ScheduleTarget::ImChat {
            connector_id: "tg-main".to_string(),
            chat_id: "-1001".to_string(),
            explicit_outbound: true,
        })
        .unwrap();
        assert_eq!(
            im,
            serde_json::json!({
                "kind": "im_chat",
                "connector_id": "tg-main",
                "chat_id": "-1001",
                "explicit_outbound": true
            })
        );
    }

    #[tokio::test]
    async fn add_list_cancel_validate_bounds_permissions_and_persist_atomically() {
        let dir = TempDir::new("crud");
        let store = ScheduleStore::open(dir.path.clone()).await.unwrap();
        let now = DateTime::parse_from_rfc3339("2026-12-26T08:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        // Text sanitization: control chars stripped, newlines -> space, trimmed
        let later = now + TimeDelta::minutes(20);
        let earlier = now + TimeDelta::minutes(5);
        let view1 = store
            .add_task_at(
                AddScheduleRequest {
                    text: "  喝水\n\x07休息\t一下  ".to_string(),
                    due_at_utc: later,
                    repeat: ScheduleRepeat::Once,
                    target: ScheduleTarget::TsPrivate {
                        uid: "uid-1".to_string(),
                    },
                    speak_tts: true,
                    creator_key: "ts:alice".to_string(),
                    creator_name: "Alice".to_string(),
                },
                now,
            )
            .await
            .unwrap();
        assert!(view1.id.starts_with("sch_"));
        assert_eq!(view1.id.len(), 12);
        assert!(view1.id[4..].chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(view1.text, "喝水 休息 一下");
        assert_eq!(view1.target_summary, "ts_private:uid-1");
        assert_eq!(view1.due_at_utc, "2026-12-26T08:20:00Z");
        assert_eq!(view1.due_at_local, format_local_time(later));
        assert!(view1.speak_tts);

        // Reject empty / control-only / >200 chars / past due_at / IM TTS / invalid ts_private uid
        for invalid_uid in [
            "",
            "   ",
            "clid:7",
            "uid with space",
            "uid\nline",
            "uid\x07",
        ] {
            assert!(
                store
                    .add_task_at(
                        AddScheduleRequest {
                            target: ScheduleTarget::TsPrivate {
                                uid: invalid_uid.to_string(),
                            },
                            ..base_req("bad uid", later)
                        },
                        now,
                    )
                    .await
                    .is_err(),
                "ts_private must reject invalid uid '{invalid_uid:?}'"
            );
        }

        assert!(store
            .add_task_at(base_req("  \x07\n ", later), now)
            .await
            .is_err());
        assert!(store
            .add_task_at(
                base_req(&"字".repeat(SCHEDULE_TEXT_MAX_CHARS + 1), later),
                now
            )
            .await
            .is_err());
        assert!(store.add_task_at(base_req("past", now), now).await.is_err());
        assert!(store
            .add_task_at(
                AddScheduleRequest {
                    target: ScheduleTarget::ImChat {
                        connector_id: "tg-1".to_string(),
                        chat_id: "123".to_string(),
                        explicit_outbound: false,
                    },
                    speak_tts: true,
                    ..base_req("no tts on im", later)
                },
                now,
            )
            .await
            .is_err());

        // Add earlier task by Bob; list_tasks must sort active by due_at_utc
        let view2 = store
            .add_task_at(
                AddScheduleRequest {
                    creator_key: "ts:bob".to_string(),
                    creator_name: "Bob".to_string(),
                    ..base_req(&"a".repeat(SCHEDULE_TEXT_MAX_CHARS), earlier)
                },
                now,
            )
            .await
            .unwrap();

        let active = store.list_tasks(false).await;
        assert_eq!(active.len(), 2);
        assert_eq!(active[0].id, view2.id);
        assert_eq!(active[1].id, view1.id);

        // Non-owner non-admin cannot cancel
        assert!(store.cancel_task(&view1.id, "ts:bob", false).await.is_err());

        // Admin can cancel someone else's task
        let cancelled = store
            .cancel_task(&view1.id, "ts:admin", true)
            .await
            .unwrap();
        assert_eq!(cancelled.status, ScheduleStatus::Cancelled);

        // Already cancelled cannot be cancelled again
        assert!(store
            .cancel_task(&view1.id, "ts:alice", false)
            .await
            .is_err());

        // Active-only excludes cancelled; include_inactive places active first
        assert_eq!(store.list_tasks(false).await.len(), 1);
        let all = store.list_tasks(true).await;
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].status, ScheduleStatus::Active);
        assert_eq!(all[1].status, ScheduleStatus::Cancelled);

        // Atomic persistence: file exists, no leftover .tmp, reloads cleanly
        assert!(dir.path.join(SCHEDULE_FILE_NAME).exists());
        assert!(!dir.path.join(SCHEDULE_TMP_FILE_NAME).exists());

        let reopened = ScheduleStore::open(dir.path.clone()).await.unwrap();
        assert_eq!(reopened.list_tasks(true).await, all);
    }

    #[tokio::test]
    async fn active_limit_blocks_65th_active_task_but_ignores_inactive() {
        let dir = TempDir::new("limit");
        let store = ScheduleStore::open(dir.path.clone()).await.unwrap();
        let now = DateTime::parse_from_rfc3339("2026-12-26T08:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let mut first_id = String::new();
        for idx in 0..MAX_ACTIVE_SCHEDULES {
            let due = now + TimeDelta::minutes(idx as i64 + 1);
            let view = store
                .add_task_at(base_req(&format!("task {idx}"), due), now)
                .await
                .unwrap();
            if idx == 0 {
                first_id = view.id;
            }
        }

        let err = store
            .add_task_at(base_req("overflow", now + TimeDelta::hours(2)), now)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("64"));

        // Cancelling one frees a slot even though cancelled task remains stored
        store
            .cancel_task(&first_id, "ts:alice", false)
            .await
            .unwrap();
        store
            .add_task_at(base_req("now fits", now + TimeDelta::hours(2)), now)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn due_collection_retry_expiry_idempotency_and_24h_pruning() {
        let dir = TempDir::new("lifecycle");
        let store = ScheduleStore::open(dir.path.clone()).await.unwrap();
        let now = DateTime::parse_from_rfc3339("2026-12-26T08:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let due_at = now + TimeDelta::seconds(60);

        let view = store
            .add_task_at(base_req("deploy check", due_at), now)
            .await
            .unwrap();

        // Not due yet
        assert_eq!(store.next_wakeup_utc(now).await, Some(due_at));
        assert!(store.collect_due_tasks(now).await.unwrap().is_empty());

        // Due right on time
        let due = store.collect_due_tasks(due_at).await.unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, view.id);

        // Failed attempt throttles retry for 30s
        store
            .mark_attempt_failed(&view.id, due_at, due_at)
            .await
            .unwrap();
        assert_eq!(
            store.next_wakeup_utc(due_at + TimeDelta::seconds(10)).await,
            Some(due_at + TimeDelta::seconds(RETRY_INTERVAL_SECS as i64))
        );
        assert!(store
            .collect_due_tasks(due_at + TimeDelta::seconds(29))
            .await
            .unwrap()
            .is_empty());

        // Eligible again at +30s
        let retry_at = due_at + TimeDelta::seconds(RETRY_INTERVAL_SECS as i64);
        assert_eq!(store.collect_due_tasks(retry_at).await.unwrap().len(), 1);

        // Delivered transitions Once -> Completed and is idempotent on duplicate/stale calls
        store
            .mark_delivered(&view.id, due_at, retry_at)
            .await
            .unwrap();
        store
            .mark_delivered(&view.id, due_at, retry_at + TimeDelta::seconds(5))
            .await
            .unwrap();

        let all = store.list_tasks(true).await;
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].status, ScheduleStatus::Completed);
        assert_eq!(all[0].last_fired_at_utc, Some(format_utc_rfc3339(retry_at)));
        assert_eq!(store.next_wakeup_utc(retry_at).await, None);

        // Retained within 24h, pruned strictly after 24h
        assert!(store
            .collect_due_tasks(retry_at + TimeDelta::seconds(COMPLETED_RETENTION_SECS as i64))
            .await
            .unwrap()
            .is_empty());
        assert_eq!(store.list_tasks(true).await.len(), 1);

        assert!(store
            .collect_due_tasks(retry_at + TimeDelta::seconds(COMPLETED_RETENTION_SECS as i64 + 1))
            .await
            .unwrap()
            .is_empty());
        assert!(store.list_tasks(true).await.is_empty());
    }

    #[tokio::test]
    async fn once_expires_after_grace_and_repeat_advances_past_downtime_without_storm() {
        let dir = TempDir::new("grace-repeat");
        let store = ScheduleStore::open(dir.path.clone()).await.unwrap();
        let now = DateTime::parse_from_rfc3339("2026-12-26T08:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let due_at = now + TimeDelta::minutes(5);

        let once = store
            .add_task_at(base_req("once missed", due_at), now)
            .await
            .unwrap();
        let daily = store
            .add_task_at(
                AddScheduleRequest {
                    repeat: ScheduleRepeat::Daily,
                    ..base_req("daily standup", due_at)
                },
                now,
            )
            .await
            .unwrap();
        let weekly = store
            .add_task_at(
                AddScheduleRequest {
                    repeat: ScheduleRepeat::Weekly,
                    ..base_req("weekly sync", due_at)
                },
                now,
            )
            .await
            .unwrap();

        // 15 minutes past due (> 10m grace, < 24h retention): Once -> Expired and still retained
        let after_grace = due_at + TimeDelta::minutes(15);
        let due_after_grace = store.collect_due_tasks(after_grace).await.unwrap();
        assert!(due_after_grace.is_empty());
        let after_grace_all = store.list_tasks(true).await;
        assert_eq!(
            after_grace_all
                .iter()
                .find(|v| v.id == once.id)
                .unwrap()
                .status,
            ScheduleStatus::Expired
        );

        // Simulate 10 days of downtime: no reminders should fire as a missed burst,
        // old expired Once is pruned (> 24h), and recurring tasks advance past downtime
        let after_downtime = due_at + TimeDelta::days(10) + TimeDelta::minutes(30);
        let due = store.collect_due_tasks(after_downtime).await.unwrap();
        assert!(
            due.is_empty(),
            "missed downtime must not trigger storm burst"
        );

        let all = store.list_tasks(true).await;
        assert!(
            all.iter().all(|v| v.id != once.id),
            "expired task older than 24h must be pruned"
        );
        let find_status = |id: &str| all.iter().find(|v| v.id == id).unwrap().status;
        assert_eq!(find_status(&daily.id), ScheduleStatus::Active);
        assert_eq!(find_status(&weekly.id), ScheduleStatus::Active);

        // Both recurring tasks must now be strictly > after_downtime with original local wall clock
        let expected_local_hms = due_at.with_timezone(&Local).time();
        let expected_weekday = due_at.with_timezone(&Local).weekday();

        let reopened = ScheduleStore::open(dir.path.clone()).await.unwrap();
        let guard = reopened.tasks.lock().await;
        let daily_task = guard.iter().find(|t| t.id == daily.id).unwrap();
        assert!(daily_task.due_at_utc > after_downtime);
        assert!(daily_task.due_at_utc <= after_downtime + TimeDelta::days(1));
        assert_eq!(
            daily_task.due_at_utc.with_timezone(&Local).time(),
            expected_local_hms
        );

        let weekly_task = guard.iter().find(|t| t.id == weekly.id).unwrap();
        assert!(weekly_task.due_at_utc > after_downtime);
        assert!(weekly_task.due_at_utc <= after_downtime + TimeDelta::days(7));
        assert_eq!(
            weekly_task.due_at_utc.with_timezone(&Local).time(),
            expected_local_hms
        );
        assert_eq!(
            weekly_task.due_at_utc.with_timezone(&Local).weekday(),
            expected_weekday
        );
    }

    #[test]
    fn recurring_advancement_preserves_wall_clock_in_fixed_offset_timezone() {
        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        let due = tz
            .with_ymd_and_hms(2026, 12, 21, 9, 30, 0)
            .unwrap()
            .with_timezone(&Utc); // Monday 09:30 +08:00
        let task = ScheduleTask {
            id: "sch_11111111".to_string(),
            text: "weekly".to_string(),
            due_at_utc: due,
            repeat: ScheduleRepeat::Weekly,
            local_hour: 9,
            local_minute: 30,
            local_second: 0,
            local_weekday: Some(Weekday::Mon),
            target: ScheduleTarget::TsChannel,
            speak_tts: false,
            status: ScheduleStatus::Active,
            creator_key: "ts:u1".to_string(),
            creator_name: "Alice".to_string(),
            created_at_utc: due - TimeDelta::hours(1),
            last_fired_at_utc: None,
            last_attempt_at_utc: None,
        };

        // Fired on exact due instant -> next Monday 09:30 +08:00
        let next = next_recurring_due_at_in_tz(&task, due, &tz).unwrap();
        let next_local = next.with_timezone(&tz);
        assert_eq!(next_local.weekday(), Weekday::Mon);
        assert_eq!(
            next_local.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2026-12-28 09:30:00"
        );

        // Downtime until Wednesday 2027-01-06 10:00 +08:00 -> Monday 2027-01-11 09:30 +08:00
        let after_down = tz
            .with_ymd_and_hms(2027, 1, 6, 10, 0, 0)
            .unwrap()
            .with_timezone(&Utc);
        let jumped = next_recurring_due_at_in_tz(&task, after_down, &tz).unwrap();
        assert_eq!(
            jumped
                .with_timezone(&tz)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string(),
            "2027-01-11 09:30:00"
        );
    }
}
