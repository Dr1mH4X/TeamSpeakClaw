use anyhow::{bail, Result};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;

pub const IDENTITY_SCHEMA_VERSION: u32 = 1;

const PERSON_ID_MIN_LEN: usize = 2;
const PERSON_ID_MAX_LEN: usize = 32;

/// 跨平台稳定身份键：`ts:<uid>` 或 `im:<connector_id>:<sender_id>`。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlatformKey {
    TeamSpeak {
        uid: String,
    },
    Im {
        connector_id: String,
        sender_id: String,
    },
}

impl PlatformKey {
    /// 解析规范字符串形式的平台身份键，拒绝空值、临时 `clid:*` 与空白/控制字符。
    pub fn parse(raw: &str) -> Result<Self> {
        if let Some(uid) = raw.strip_prefix("ts:") {
            validate_ts_uid(uid)?;
            return Ok(Self::TeamSpeak {
                uid: uid.to_string(),
            });
        }
        if let Some(rest) = raw.strip_prefix("im:") {
            let Some((connector_id, sender_id)) = rest.split_once(':') else {
                bail!("invalid IM platform key '{raw}': expected 'im:<connector_id>:<sender_id>'");
            };
            validate_connector_id(connector_id)?;
            validate_im_sender_id(sender_id)?;
            return Ok(Self::Im {
                connector_id: connector_id.to_string(),
                sender_id: sender_id.to_string(),
            });
        }
        bail!(
            "invalid platform key '{raw}': expected 'ts:<uid>' or 'im:<connector_id>:<sender_id>'"
        )
    }

    /// 构造 TeamSpeak 稳定身份键；空值、临时 `clid:*` 或含空白/控制字符时返回 `None`。
    pub fn for_ts(uid: &str) -> Option<Self> {
        validate_ts_uid(uid).ok()?;
        Some(Self::TeamSpeak {
            uid: uid.to_string(),
        })
    }

    /// 构造 IM 稳定身份键；`connector_id` 非法或 `sender_id` 为空/含空白或控制字符时返回 `None`。
    pub fn for_im(connector_id: &str, sender_id: &str) -> Option<Self> {
        validate_connector_id(connector_id).ok()?;
        validate_im_sender_id(sender_id).ok()?;
        Some(Self::Im {
            connector_id: connector_id.to_string(),
            sender_id: sender_id.to_string(),
        })
    }

    /// 规范字符串表示：`ts:<uid>` 或 `im:<connector_id>:<sender_id>`。
    pub fn canonical_key(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for PlatformKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TeamSpeak { uid } => write!(f, "ts:{uid}"),
            Self::Im {
                connector_id,
                sender_id,
            } => write!(f, "im:{connector_id}:{sender_id}"),
        }
    }
}

pub(crate) fn is_hidden_format_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

fn validate_ts_uid(uid: &str) -> Result<()> {
    if uid.is_empty() {
        bail!("TeamSpeak UID must not be empty");
    }
    if uid.starts_with("clid:") {
        bail!("ephemeral TeamSpeak clid '{uid}' cannot be used as a persistent identity");
    }
    if uid
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || is_hidden_format_char(ch))
    {
        bail!("TeamSpeak UID must not contain whitespace, control, or hidden format characters");
    }
    Ok(())
}

fn validate_connector_id(connector_id: &str) -> Result<()> {
    if connector_id.is_empty()
        || !connector_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        bail!("IM connector_id '{connector_id}' must match ^[A-Za-z0-9_-]+$");
    }
    Ok(())
}

fn validate_im_sender_id(sender_id: &str) -> Result<()> {
    if sender_id.is_empty() {
        bail!("IM sender_id must not be empty");
    }
    if sender_id
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || is_hidden_format_char(ch))
    {
        bail!("IM sender_id must not contain whitespace, control, or hidden format characters");
    }
    Ok(())
}

/// 校验 `person_id` 是否满足 `^[a-z0-9_-]{2,32}$`（防止路径穿越与 Base64 `/` 文件名冲突）。
pub fn is_valid_person_id(id: &str) -> bool {
    (PERSON_ID_MIN_LEN..=PERSON_ID_MAX_LEN).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// 校验 `person_id` 并返回规范字符串，非法时返回可操作错误。
pub fn validate_person_id(id: &str) -> Result<String> {
    if !is_valid_person_id(id) {
        bail!(
            "invalid person_id '{id}': must match ^[a-z0-9_-]{{{PERSON_ID_MIN_LEN},{PERSON_ID_MAX_LEN}}}$"
        );
    }
    Ok(id.to_string())
}

/// 为稳定平台键生成确定性 `person_id`：`p_<SHA-256(canonical_key) 前 12 位小写十六进制>`。
pub fn generate_person_id(key: &PlatformKey) -> String {
    let canonical = key.canonical_key();
    let digest = Sha256::digest(canonical.as_bytes());
    format!(
        "p_{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5]
    )
}

/// 分配未占用的确定性 `person_id`，若基础哈希已占用则按 `_2`, `_3`, ... 顺序追加后缀。
pub(crate) fn allocate_person_id(key: &PlatformKey, is_taken: impl Fn(&str) -> bool) -> String {
    let base = generate_person_id(key);
    if !is_taken(&base) {
        return base;
    }
    let mut suffix: u64 = 2;
    loop {
        let candidate = format!("{base}_{suffix}");
        if !is_taken(&candidate) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

/// `identities.json` 中单个人物的元数据。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonRecord {
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub updated_at_utc: String,
}

/// `data/identities.json` 版本化索引。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdentityIndex {
    pub version: u32,
    #[serde(default)]
    pub bindings: BTreeMap<String, String>,
    #[serde(default)]
    pub people: BTreeMap<String, PersonRecord>,
}

impl Default for IdentityIndex {
    fn default() -> Self {
        Self {
            version: IDENTITY_SCHEMA_VERSION,
            bindings: BTreeMap::new(),
            people: BTreeMap::new(),
        }
    }
}

impl IdentityIndex {
    /// 校验从磁盘加载（含手工编辑）的索引结构与键值合法性。
    pub(crate) fn validate(&self) -> Result<()> {
        if self.version != IDENTITY_SCHEMA_VERSION {
            bail!(
                "unsupported identities.json version {}, expected {IDENTITY_SCHEMA_VERSION}",
                self.version
            );
        }
        for (raw_key, person_id) in &self.bindings {
            PlatformKey::parse(raw_key)?;
            validate_person_id(person_id)?;
        }
        for person_id in self.people.keys() {
            validate_person_id(person_id)?;
        }
        Ok(())
    }

    pub(crate) fn resolve(&self, key: &PlatformKey) -> Option<String> {
        self.bindings.get(&key.canonical_key()).cloned()
    }

    pub(crate) fn bound_keys_for(&self, person_id: &str) -> Vec<String> {
        self.bindings
            .iter()
            .filter(|(_, v)| v.as_str() == person_id)
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub(crate) fn has_person_id(&self, person_id: &str) -> bool {
        self.people.contains_key(person_id) || self.bindings.values().any(|v| v == person_id)
    }

    pub(crate) fn display_name(&self, person_id: &str) -> Option<String> {
        self.people
            .get(person_id)
            .map(|record| record.display_name.trim().to_string())
            .filter(|name| !name.is_empty())
    }
}

/// `bind_identity` 的合并结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IdentityMergeResult {
    pub person_id: String,
    pub bound_keys: Vec<String>,
    pub merged_person_ids: Vec<String>,
    pub previous_profiles: Vec<(String, String)>,
    pub profile_migrated: bool,
}

pub(crate) fn now_utc_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_key_parses_valid_ts_and_im_keys() {
        let ts = PlatformKey::parse("ts:abc+123/XYZ=").unwrap();
        assert_eq!(
            ts,
            PlatformKey::TeamSpeak {
                uid: "abc+123/XYZ=".to_string()
            }
        );
        assert_eq!(ts.canonical_key(), "ts:abc+123/XYZ=");
        assert_eq!(PlatformKey::for_ts("abc+123/XYZ="), Some(ts));

        let im = PlatformKey::parse("im:tg-main_1:user:42").unwrap();
        assert_eq!(
            im,
            PlatformKey::Im {
                connector_id: "tg-main_1".to_string(),
                sender_id: "user:42".to_string(),
            }
        );
        assert_eq!(im.canonical_key(), "im:tg-main_1:user:42");
        assert_eq!(PlatformKey::for_im("tg-main_1", "user:42"), Some(im));
    }

    #[test]
    fn platform_key_rejects_invalid_and_ephemeral_inputs() {
        for invalid in [
            "",
            "unknown:abc",
            "ts:",
            "ts:clid:7",
            "ts:has space",
            "ts:has\nnewline",
            "ts:has\x00nul",
            "im:",
            "im:tg-main",
            "im::123",
            "im:tg-main:",
            "im:tg.main:123",
            "im:tg/main:123",
            "im:tg-main:user 1",
            "im:tg-main:user\t1",
            "im:tg-main:user\x07",
            "ts:alice\u{200b}uid",
            "ts:alice\u{202e}uid",
            "im:tg-main:user\u{feff}1",
            "im:tg-main:user\u{2066}1",
            " ts:abc",
            "ts:abc ",
        ] {
            assert!(
                PlatformKey::parse(invalid).is_err(),
                "expected parse failure for '{invalid}'"
            );
        }

        assert!(PlatformKey::for_ts("").is_none());
        assert!(PlatformKey::for_ts("clid:42").is_none());
        assert!(PlatformKey::for_ts("a b").is_none());
        assert!(PlatformKey::for_ts("a\rb").is_none());

        assert!(PlatformKey::for_im("", "u1").is_none());
        assert!(PlatformKey::for_im("bad.id", "u1").is_none());
        assert!(PlatformKey::for_im("ok_id", "").is_none());
        assert!(PlatformKey::for_im("ok_id", "u 1").is_none());
    }

    #[test]
    fn person_id_validation_enforces_strict_charset_and_length() {
        assert!(is_valid_person_id("ab"));
        assert!(is_valid_person_id("alice_01-ts"));
        assert!(is_valid_person_id(&"a".repeat(32)));
        assert_eq!(validate_person_id("alice_01").unwrap(), "alice_01");

        for invalid in [
            "",
            "a",
            &"a".repeat(33),
            "Alice",
            "../etc",
            "a/b",
            "a\\b",
            "a.b",
            "a b",
            "用户",
            "abc+123=",
        ] {
            assert!(
                !is_valid_person_id(invalid),
                "expected invalid person_id: '{invalid}'"
            );
            assert!(validate_person_id(invalid).is_err());
        }
    }

    #[test]
    fn auto_generated_person_id_is_deterministic_and_handles_collisions() {
        let key = PlatformKey::for_ts("abc+123/XYZ=").unwrap();
        let base = generate_person_id(&key);
        assert!(base.starts_with("p_"));
        assert_eq!(base.len(), 14);
        assert!(is_valid_person_id(&base));
        assert_eq!(base, generate_person_id(&key));

        let other = PlatformKey::for_im("tg-main", "12345").unwrap();
        assert_ne!(base, generate_person_id(&other));

        let taken = [base.clone(), format!("{base}_2")];
        let allocated = allocate_person_id(&key, |cand| taken.iter().any(|item| item == cand));
        assert_eq!(allocated, format!("{base}_3"));
        assert!(is_valid_person_id(&allocated));
    }

    #[test]
    fn identity_index_validation_accepts_manual_bindings_and_rejects_corruption() {
        let mut idx = IdentityIndex::default();
        idx.bindings
            .insert("ts:abc+123/XYZ=".to_string(), "alice".to_string());
        idx.validate().unwrap();
        assert!(idx.has_person_id("alice"));
        assert_eq!(idx.display_name("alice"), None);
        assert_eq!(idx.bound_keys_for("alice"), vec!["ts:abc+123/XYZ="]);

        let mut bad_version = idx.clone();
        bad_version.version = 2;
        assert!(bad_version.validate().is_err());

        let mut bad_key = IdentityIndex::default();
        bad_key
            .bindings
            .insert("ts:clid:1".to_string(), "alice".to_string());
        assert!(bad_key.validate().is_err());

        let mut bad_pid = IdentityIndex::default();
        bad_pid
            .bindings
            .insert("ts:ok".to_string(), "../escape".to_string());
        assert!(bad_pid.validate().is_err());

        let mut bad_people_key = IdentityIndex::default();
        bad_people_key.people.insert(
            "BadUpper".to_string(),
            PersonRecord {
                display_name: "Bad".to_string(),
                updated_at_utc: now_utc_rfc3339(),
            },
        );
        assert!(bad_people_key.validate().is_err());
    }
}
