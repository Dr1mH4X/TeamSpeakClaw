use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// 外部 IM 平台类型（闭集枚举）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorPlatform {
    Telegram,
    Satori,
    Feishu,
}

impl ConnectorPlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
            Self::Satori => "satori",
            Self::Feishu => "feishu",
        }
    }
}

impl fmt::Display for ConnectorPlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 外部 IM 会话类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChatKind {
    Private,
    Group,
}

impl ChatKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Group => "group",
        }
    }
}

impl fmt::Display for ChatKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 外部 IM 调用来源描述，在路由、提示词上下文与工具执行之间传递。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImCallerOrigin {
    pub connector_id: String,
    pub platform: ConnectorPlatform,
    pub chat_kind: ChatKind,
    pub chat_id: String,
    pub sender_id: String,
}

fn default_trigger_prefixes() -> Vec<String> {
    vec!["!claw".to_string(), "!bot".to_string()]
}

pub(crate) fn default_telegram_api_base_url() -> String {
    "https://api.telegram.org".to_string()
}

/// 单个外部 IM 连接器实例配置（对应 `[[im_connectors]]`）
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ImConnectorConfig {
    /// 全局唯一连接器 ID（ASCII 字母、数字、`-`、`_`，禁止 `:` 或空白）
    pub id: String,
    /// 目标平台类型
    pub platform: ConnectorPlatform,
    /// 是否启用该连接器实例
    #[serde(default)]
    pub enabled: bool,
    /// 是否允许 `send_message` 工具主动向 `allowed_chats` 发消息（默认关闭，fail-closed）
    #[serde(default)]
    pub writable: bool,
    /// 允许入站/出站的会话 ID 白名单（全平台统一字符串）
    #[serde(default)]
    pub allowed_chats: Vec<String>,
    /// 允许入站的发送者 ID 白名单（全平台统一字符串）
    #[serde(default)]
    pub allowed_users: Vec<String>,
    /// 群聊触发前缀（私聊或显式 @bot 无需前缀）
    #[serde(default = "default_trigger_prefixes")]
    pub trigger_prefixes: Vec<String>,
    /// 该连接器调用者默认映射的 `acl.toml` `server_group_ids`
    #[serde(default)]
    pub acl_groups: Vec<u32>,
    /// 受信任发送者 ID 列表，命中时额外叠加 `trusted_acl_groups`
    #[serde(default)]
    pub trusted_users: Vec<String>,
    /// `trusted_users` 额外叠加的 `acl.toml` `server_group_ids`
    #[serde(default)]
    pub trusted_acl_groups: Vec<u32>,
    /// Telegram Bot Token（`platform = "telegram"` 启用时必填）
    #[serde(default)]
    pub bot_token: String,
    /// Telegram Bot API 基地址（默认 `https://api.telegram.org`）
    #[serde(default = "default_telegram_api_base_url")]
    pub api_base_url: String,
    /// Satori v1 协议基地址（例如 `http://127.0.0.1:5500/v1`，`platform = "satori"` 启用时必填）
    #[serde(default)]
    pub endpoint: String,
    /// Satori 访问令牌（`platform = "satori"` 启用时必填）
    #[serde(default)]
    pub token: String,
    /// Satori 上游平台过滤与出站路由头（例如 `qq` / `discord`；空则自动取 `READY` 首个登录态）
    #[serde(default)]
    pub satori_platform: String,
    /// Satori 机器人账号 ID 过滤与出站路由头（空则自动取 `READY` 首个登录态）
    #[serde(default)]
    pub satori_self_id: String,
}

impl ImConnectorConfig {
    /// 构造默认禁用示例配置，便于测试与 schema 完整性校验。
    #[cfg(test)]
    pub(crate) fn test_telegram(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            platform: ConnectorPlatform::Telegram,
            enabled: false,
            writable: false,
            allowed_chats: Vec::new(),
            allowed_users: Vec::new(),
            trigger_prefixes: default_trigger_prefixes(),
            acl_groups: Vec::new(),
            trusted_users: Vec::new(),
            trusted_acl_groups: Vec::new(),
            bot_token: String::new(),
            api_base_url: default_telegram_api_base_url(),
            endpoint: String::new(),
            token: String::new(),
            satori_platform: String::new(),
            satori_self_id: String::new(),
        }
    }

    /// 构造 Satori 测试配置。
    #[cfg(test)]
    pub(crate) fn test_satori(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            platform: ConnectorPlatform::Satori,
            enabled: false,
            writable: false,
            allowed_chats: Vec::new(),
            allowed_users: Vec::new(),
            trigger_prefixes: default_trigger_prefixes(),
            acl_groups: Vec::new(),
            trusted_users: Vec::new(),
            trusted_acl_groups: Vec::new(),
            bot_token: String::new(),
            api_base_url: default_telegram_api_base_url(),
            endpoint: "http://127.0.0.1:5500/v1".to_string(),
            token: String::new(),
            satori_platform: String::new(),
            satori_self_id: String::new(),
        }
    }

    /// 计算调用者在该连接器下映射到 `acl.toml` 的 `server_group_ids` 集合。
    pub fn resolve_acl_groups(&self, sender_id: &str) -> Vec<u32> {
        let mut groups = self.acl_groups.clone();
        if self.trusted_users.iter().any(|user| user == sender_id) {
            groups.extend(self.trusted_acl_groups.iter().copied());
        }
        groups.sort_unstable();
        groups.dedup();
        groups
    }
}

fn validate_connector_id(id: &str) -> Result<()> {
    if id.is_empty() {
        anyhow::bail!("im_connectors[].id must not be empty");
    }
    if !id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        anyhow::bail!("im_connectors[{id}].id must contain only ASCII letters, digits, '-' or '_'");
    }
    Ok(())
}

fn validate_http_url(connector_id: &str, field: &str, raw: &str) -> Result<()> {
    let parsed = url::Url::parse(raw)
        .with_context(|| format!("im_connectors[{connector_id}].{field} must be a valid URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        anyhow::bail!("im_connectors[{connector_id}].{field} must use http or https");
    }
    if parsed.host_str().is_none() {
        anyhow::bail!("im_connectors[{connector_id}].{field} must include a host");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        anyhow::bail!("im_connectors[{connector_id}].{field} must not embed URL credentials");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        anyhow::bail!(
            "im_connectors[{connector_id}].{field} must be a base URL without query or fragment"
        );
    }
    Ok(())
}

fn validate_trimmed_entries(connector_id: &str, field: &str, items: &[String]) -> Result<()> {
    if items
        .iter()
        .any(|item| item.trim().is_empty() || item.trim() != item)
    {
        anyhow::bail!(
            "im_connectors[{connector_id}].{field} must not contain blank or whitespace-padded entries"
        );
    }
    Ok(())
}

/// 校验全部 `[[im_connectors]]` 实例：ID 格式与唯一性、白名单条目、凭据与 URL 合法性。
pub(crate) fn validate_connectors(connectors: &[ImConnectorConfig]) -> Result<()> {
    let mut seen_ids = BTreeSet::new();
    for connector in connectors {
        validate_connector_id(&connector.id)?;
        if !seen_ids.insert(connector.id.as_str()) {
            anyhow::bail!("duplicate im_connectors id '{}'", connector.id);
        }
        validate_trimmed_entries(&connector.id, "allowed_chats", &connector.allowed_chats)?;
        validate_trimmed_entries(&connector.id, "allowed_users", &connector.allowed_users)?;
        validate_trimmed_entries(&connector.id, "trusted_users", &connector.trusted_users)?;
        validate_trimmed_entries(
            &connector.id,
            "trigger_prefixes",
            &connector.trigger_prefixes,
        )?;

        if connector.enabled && connector.writable && connector.allowed_chats.is_empty() {
            anyhow::bail!(
                "im_connectors[{}]: writable = true requires non-empty allowed_chats",
                connector.id
            );
        }

        match connector.platform {
            ConnectorPlatform::Telegram => {
                if !connector.api_base_url.trim().is_empty() {
                    validate_http_url(&connector.id, "api_base_url", &connector.api_base_url)?;
                }
                if connector.enabled {
                    if connector.bot_token.trim().is_empty() {
                        anyhow::bail!(
                            "im_connectors[{}].bot_token is required when telegram connector is enabled",
                            connector.id
                        );
                    }
                    if connector.api_base_url.trim().is_empty() {
                        anyhow::bail!(
                            "im_connectors[{}].api_base_url must not be empty when telegram connector is enabled",
                            connector.id
                        );
                    }
                }
            }
            ConnectorPlatform::Satori => {
                if !connector.endpoint.trim().is_empty() {
                    validate_http_url(&connector.id, "endpoint", &connector.endpoint)?;
                }
                if connector.enabled {
                    if connector.endpoint.trim().is_empty() {
                        anyhow::bail!(
                            "im_connectors[{}].endpoint is required when satori connector is enabled",
                            connector.id
                        );
                    }
                    if connector.token.trim().is_empty() {
                        anyhow::bail!(
                            "im_connectors[{}].token is required when satori connector is enabled",
                            connector.id
                        );
                    }
                }
            }
            ConnectorPlatform::Feishu => {
                if connector.enabled {
                    anyhow::bail!(
                        "im_connectors[{}]: platform 'feishu' is not yet supported",
                        connector.id
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    #[test]
    fn rejects_duplicate_and_invalid_connector_ids() {
        let mut first = ImConnectorConfig::test_telegram("tg-main");
        first.enabled = false;
        let second = ImConnectorConfig::test_satori("tg-main");
        let err = validate_connectors(&[first, second]).unwrap_err();
        assert!(err.to_string().contains("duplicate im_connectors id"));

        for bad_id in ["", "tg:main", "tg main", "tg/main"] {
            let cfg = ImConnectorConfig::test_telegram(bad_id);
            assert!(
                validate_connectors(&[cfg]).is_err(),
                "id '{bad_id}' must be rejected"
            );
        }
    }

    #[test]
    fn rejects_missing_credentials_and_invalid_urls_when_enabled() {
        let mut tg = ImConnectorConfig::test_telegram("tg-1");
        tg.enabled = true;
        assert!(validate_connectors(&[tg.clone()])
            .unwrap_err()
            .to_string()
            .contains("bot_token"));

        tg.bot_token = "123:secret".to_string();
        tg.api_base_url = "ftp://api.telegram.org".to_string();
        assert!(validate_connectors(&[tg.clone()])
            .unwrap_err()
            .to_string()
            .contains("http or https"));

        tg.api_base_url = "https://user:pass@api.telegram.org".to_string();
        assert!(validate_connectors(&[tg.clone()])
            .unwrap_err()
            .to_string()
            .contains("credentials"));

        tg.api_base_url = "https://api.telegram.org".to_string();
        validate_connectors(&[tg]).unwrap();

        let mut satori = ImConnectorConfig::test_satori("sat-1");
        satori.enabled = true;
        satori.endpoint = String::new();
        assert!(validate_connectors(&[satori.clone()])
            .unwrap_err()
            .to_string()
            .contains("endpoint"));

        satori.endpoint = "ws://127.0.0.1:5500/v1".to_string();
        satori.token = "tok".to_string();
        assert!(validate_connectors(&[satori.clone()])
            .unwrap_err()
            .to_string()
            .contains("http or https"));

        satori.endpoint = "http://127.0.0.1:5500/v1".to_string();
        satori.token = "   ".to_string();
        assert!(validate_connectors(&[satori.clone()])
            .unwrap_err()
            .to_string()
            .contains("token"));

        satori.token = "tok".to_string();
        validate_connectors(&[satori]).unwrap();
    }

    #[test]
    fn rejects_enabled_writable_connector_without_allowed_chats() {
        let mut tg = ImConnectorConfig::test_telegram("tg-writable");
        tg.enabled = true;
        tg.bot_token = "123:secret".to_string();
        tg.writable = true;
        let err = validate_connectors(&[tg.clone()]).unwrap_err();
        assert!(err.to_string().contains("allowed_chats"));

        tg.allowed_chats = vec!["-10012345".to_string()];
        validate_connectors(&[tg]).unwrap();
    }

    #[test]
    fn feishu_platform_deserializes_and_fails_fast_when_enabled() {
        let cfg: AppConfig = toml::from_str(
            r#"
[[im_connectors]]
id = "lark-1"
platform = "feishu"
enabled = false
"#,
        )
        .unwrap();
        assert_eq!(cfg.im_connectors.len(), 1);
        assert_eq!(cfg.im_connectors[0].platform, ConnectorPlatform::Feishu);
        cfg.validate().unwrap();

        let mut enabled_cfg = cfg;
        enabled_cfg.im_connectors[0].enabled = true;
        let err = enabled_cfg.validate().unwrap_err();
        assert!(err.to_string().contains("feishu"));
    }

    #[test]
    fn resolve_acl_groups_merges_base_and_trusted_user_groups() {
        let mut cfg = ImConnectorConfig::test_telegram("tg-acl");
        cfg.acl_groups = vec![8, 7];
        cfg.trusted_users = vec!["u-admin".to_string()];
        cfg.trusted_acl_groups = vec![6, 7];

        assert_eq!(cfg.resolve_acl_groups("u-guest"), vec![7, 8]);
        assert_eq!(cfg.resolve_acl_groups("u-admin"), vec![6, 7, 8]);
    }

    #[test]
    fn rejects_blank_padded_lists_empty_trigger_prefix_and_url_query_or_fragment() {
        let mut cfg = ImConnectorConfig::test_telegram("tg-bad-lists");
        cfg.allowed_chats = vec![" -1001 ".to_string()];
        assert!(validate_connectors(&[cfg.clone()]).is_err());

        cfg.allowed_chats = vec!["-1001".to_string()];
        cfg.allowed_users = vec!["".to_string()];
        assert!(validate_connectors(&[cfg.clone()]).is_err());

        cfg.allowed_users.clear();
        cfg.trusted_users = vec!["  ".to_string()];
        assert!(validate_connectors(&[cfg.clone()]).is_err());

        cfg.trusted_users.clear();
        cfg.trigger_prefixes = vec!["".to_string()];
        assert!(validate_connectors(&[cfg.clone()]).is_err());

        cfg.trigger_prefixes = vec!["!bot".to_string()];
        cfg.api_base_url = "https://api.telegram.org?foo=1".to_string();
        assert!(validate_connectors(&[cfg.clone()]).is_err());

        cfg.api_base_url = "https://api.telegram.org#frag".to_string();
        assert!(validate_connectors(&[cfg]).is_err());
    }
}
