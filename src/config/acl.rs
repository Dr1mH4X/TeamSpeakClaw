use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tracing::info;

use crate::permission::{validate_acl_tool_entry, DEFAULT_REGULAR_TOOLS, DEFAULT_RESTRICTED_TOOLS};

/// Built-in alias resolved from `initserver`'s `virtualserver_default_channel_admin_group`.
pub const DEFAULT_CHANNEL_ADMIN_ALIAS: &str = "@default_channel_admin";

const LEGACY_ACL_MIGRATION_EXAMPLE: &str = r#"[default]
deny_tools = []
extra_tools = []

[admin]
server_groups = ["Server Admin"]
channel_groups = []
uids = []
extra_tools = []

[[roles]]
name = "channel_admin"
channel_groups = ["@default_channel_admin"]
allow_tools = ["kick_client", "move_client", "schedule:tts"]"#;

/// TeamSpeak group matcher accepted in `[admin]` and `[[roles]]`.
///
/// Accepts positive integer IDs (`u32 > 0`), positive numeric strings (`"6"` -> `Id(6)`),
/// Regular group names (case-insensitive matching), or `"@default_channel_admin"`
/// (valid only inside `channel_groups`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GroupMatcher {
    Id(u32),
    Name(String),
    DefaultChannelAdmin,
}

impl fmt::Display for GroupMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => write!(f, "{id}"),
            Self::Name(name) => f.write_str(name),
            Self::DefaultChannelAdmin => f.write_str(DEFAULT_CHANNEL_ADMIN_ALIAS),
        }
    }
}

impl Serialize for GroupMatcher {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Id(id) => serializer.serialize_u32(*id),
            Self::Name(name) => serializer.serialize_str(name),
            Self::DefaultChannelAdmin => serializer.serialize_str(DEFAULT_CHANNEL_ADMIN_ALIAS),
        }
    }
}

impl<'de> Deserialize<'de> for GroupMatcher {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct GroupMatcherVisitor;

        impl Visitor<'_> for GroupMatcherVisitor {
            type Value = GroupMatcher;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(
                    "a positive integer group ID (> 0), a group name string, or '@default_channel_admin'",
                )
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Self::Value, E> {
                if value <= 0 {
                    return Err(E::custom(format!(
                        "group ID must be a positive integer (> 0), got {value}"
                    )));
                }
                let id = u32::try_from(value)
                    .map_err(|_| E::custom(format!("group ID out of range: {value}")))?;
                Ok(GroupMatcher::Id(id))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Self::Value, E> {
                if value == 0 {
                    return Err(E::custom(
                        "group ID must be a positive integer (> 0), got 0",
                    ));
                }
                let id = u32::try_from(value)
                    .map_err(|_| E::custom(format!("group ID out of range: {value}")))?;
                Ok(GroupMatcher::Id(id))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Self::Value, E> {
                if value.is_empty() || value.trim() != value {
                    return Err(E::custom(
                        "group matcher string must not be empty or whitespace-padded",
                    ));
                }
                if value.starts_with('@') {
                    if value == DEFAULT_CHANNEL_ADMIN_ALIAS {
                        return Ok(GroupMatcher::DefaultChannelAdmin);
                    }
                    return Err(E::custom(format!(
                        "unknown group alias '{value}'; supported alias for channel_groups is '{DEFAULT_CHANNEL_ADMIN_ALIAS}'"
                    )));
                }
                if value.bytes().all(|b| b.is_ascii_digit()) {
                    let id = value.parse::<u32>().map_err(|_| {
                        E::custom(format!("numeric group ID out of range: '{value}'"))
                    })?;
                    if id == 0 {
                        return Err(E::custom(
                            "group ID must be a positive integer (> 0), got \"0\"",
                        ));
                    }
                    return Ok(GroupMatcher::Id(id));
                }
                Ok(GroupMatcher::Name(value.to_string()))
            }
        }

        deserializer.deserialize_any(GroupMatcherVisitor)
    }
}

fn default_admin_server_groups() -> Vec<GroupMatcher> {
    vec![GroupMatcher::Name("Server Admin".to_string())]
}

/// `[default]` section: adjusts the baseline permissions open to every caller.
#[derive(Debug, Deserialize, Serialize, Clone, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct DefaultAclConfig {
    /// Tools subtracted ONLY from the default regular tool set (never blocks `[admin]` or `[[roles]]`).
    pub deny_tools: Vec<String>,
    /// Extra restricted built-in or MCP capabilities granted to every caller.
    pub extra_tools: Vec<String>,
}

/// `[admin]` section: matches administrators who receive all built-in tools, admin override,
/// and target protection. MCP tools are strictly isolated and require explicit grant in `extra_tools`.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct AdminAclConfig {
    #[serde(default = "default_admin_server_groups")]
    pub server_groups: Vec<GroupMatcher>,
    #[serde(default)]
    pub channel_groups: Vec<GroupMatcher>,
    #[serde(default)]
    pub uids: Vec<String>,
    #[serde(default)]
    pub extra_tools: Vec<String>,
}

impl Default for AdminAclConfig {
    fn default() -> Self {
        Self {
            server_groups: default_admin_server_groups(),
            channel_groups: Vec::new(),
            uids: Vec::new(),
            extra_tools: Vec::new(),
        }
    }
}

/// `[[roles]]` entry: custom named role for TeamSpeak groups/UIDs and IM `trusted_role`.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AclRoleConfig {
    pub name: String,
    #[serde(default)]
    pub server_groups: Vec<GroupMatcher>,
    #[serde(default)]
    pub channel_groups: Vec<GroupMatcher>,
    #[serde(default)]
    pub uids: Vec<String>,
    #[serde(default)]
    pub allow_tools: Vec<String>,
    #[serde(default)]
    pub can_target_admins: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct AclConfig {
    pub default: DefaultAclConfig,
    pub admin: AdminAclConfig,
    pub roles: Vec<AclRoleConfig>,
    #[serde(skip)]
    pub default_fallback: bool,
}

impl AclConfig {
    /// Load `acl.toml` if present; if missing (`NotFound`), fall back to built-in safe defaults.
    /// Any I/O error, TOML syntax error, legacy key, unknown field, or invalid entry fails fast.
    pub fn load_optional<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref();
        let content = match std::fs::read_to_string(path) {
            Ok(content) => content,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    default_fallback: true,
                    ..Self::default()
                });
            }
            Err(err) => {
                return Err(anyhow::Error::new(err).context(format!(
                    "Failed to read ACL config file: {}",
                    path.display()
                )));
            }
        };
        Self::parse_str(&content)
            .with_context(|| format!("Invalid ACL config file: {}", path.display()))
    }

    /// Parse and statically validate an `acl.toml` document.
    pub fn parse_str(content: &str) -> Result<Self> {
        let raw: toml::Value =
            toml::from_str(content).context("Invalid TOML syntax in acl.toml")?;
        reject_legacy_acl_keys(&raw)?;
        let config: Self = toml::from_str(content)?;
        config.validate()?;
        Ok(config)
    }

    /// Statically validate role names, group matcher placement, UIDs, and all tool entries.
    pub fn validate(&self) -> Result<()> {
        validate_tool_list("[default].deny_tools", &self.default.deny_tools)?;
        validate_tool_list("[default].extra_tools", &self.default.extra_tools)?;

        validate_server_group_matchers("[admin].server_groups", &self.admin.server_groups)?;
        validate_uids("[admin].uids", &self.admin.uids)?;
        validate_tool_list("[admin].extra_tools", &self.admin.extra_tools)?;

        let mut seen_roles = BTreeSet::new();
        for (idx, role) in self.roles.iter().enumerate() {
            validate_role_name(idx, &role.name)?;
            let normalized = role.name.to_ascii_lowercase();
            if !seen_roles.insert(normalized) {
                bail!(
                    "roles[{idx}].name: duplicate role name '{}' (role names must be unique)",
                    role.name
                );
            }
            let prefix = format!("roles[{}]", role.name);
            validate_server_group_matchers(
                &format!("{prefix}.server_groups"),
                &role.server_groups,
            )?;
            validate_uids(&format!("{prefix}.uids"), &role.uids)?;
            validate_tool_list(&format!("{prefix}.allow_tools"), &role.allow_tools)?;
        }

        Ok(())
    }

    /// Emit startup ACL summary after tracing is initialized.
    pub fn log_startup_summary(&self) {
        if self.default_fallback {
            info!(
                regular_tools = ?DEFAULT_REGULAR_TOOLS,
                restricted_tools = ?DEFAULT_RESTRICTED_TOOLS,
                admin_server_groups = ?self.admin.server_groups,
                "config/acl.toml not found; active built-in safe default ACL policy (regular tools enabled, [admin] = Server Admin, restricted tools and MCP disabled by default)"
            );
        } else {
            let role_names: Vec<&str> = self.roles.iter().map(|r| r.name.as_str()).collect();
            info!(
                deny_tools = ?self.default.deny_tools,
                default_extra_tools = ?self.default.extra_tools,
                admin_server_groups = ?self.admin.server_groups,
                admin_channel_groups = ?self.admin.channel_groups,
                admin_uids = self.admin.uids.len(),
                admin_extra_tools = ?self.admin.extra_tools,
                roles = ?role_names,
                "Loaded ACL policy from config/acl.toml"
            );
        }
    }
}

fn reject_legacy_acl_keys(raw: &toml::Value) -> Result<()> {
    let Some(table) = raw.as_table() else {
        return Ok(());
    };
    let mut legacy = Vec::new();
    if table.contains_key("rules") {
        legacy.push("[[rules]]");
    }
    if let Some(acl_val) = table.get("acl") {
        if acl_val
            .as_table()
            .is_some_and(|t| t.contains_key("protected_group_ids"))
        {
            legacy.push("[acl].protected_group_ids");
        } else {
            legacy.push("[acl]");
        }
    }
    if table.contains_key("protected_group_ids") {
        legacy.push("protected_group_ids");
    }
    if !legacy.is_empty() {
        bail!(
            "Legacy acl.toml format detected ({}). TeamSpeakClaw now uses [default], [admin], and [[roles]] instead of [[rules]] and protected_group_ids. Delete config/acl.toml to use built-in safe defaults, or migrate to:\n\n{LEGACY_ACL_MIGRATION_EXAMPLE}",
            legacy.join(", ")
        );
    }
    Ok(())
}

fn validate_role_name(idx: usize, name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("roles[{idx}].name must not be empty");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        bail!("roles[{idx}].name ('{name}') must contain only ASCII letters, digits, '_' or '-'");
    }
    if name.eq_ignore_ascii_case("admin") || name.eq_ignore_ascii_case("default") {
        bail!("roles[{idx}].name ('{name}') is reserved and cannot be 'admin' or 'default'");
    }
    Ok(())
}

fn validate_server_group_matchers(field: &str, matchers: &[GroupMatcher]) -> Result<()> {
    if matchers.contains(&GroupMatcher::DefaultChannelAdmin) {
        bail!(
            "{field}: alias '{DEFAULT_CHANNEL_ADMIN_ALIAS}' is only valid in channel_groups, not server_groups"
        );
    }
    Ok(())
}

fn validate_uids(field: &str, uids: &[String]) -> Result<()> {
    for uid in uids {
        if uid.is_empty() || uid.trim() != uid {
            bail!("{field}: UID entries must not be empty or whitespace-padded");
        }
    }
    Ok(())
}

fn validate_tool_list(field: &str, entries: &[String]) -> Result<()> {
    for entry in entries {
        validate_acl_tool_entry(entry).with_context(|| format!("invalid entry in {field}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn default_acl_config_has_safe_baseline_and_server_admin() {
        let cfg = AclConfig::default();
        assert!(!cfg.default_fallback);
        assert!(cfg.default.deny_tools.is_empty());
        assert!(cfg.default.extra_tools.is_empty());
        assert_eq!(
            cfg.admin.server_groups,
            vec![GroupMatcher::Name("Server Admin".to_string())]
        );
        assert!(cfg.admin.channel_groups.is_empty());
        assert!(cfg.admin.uids.is_empty());
        assert!(cfg.admin.extra_tools.is_empty());
        assert!(cfg.roles.is_empty());
        cfg.validate().unwrap();
    }

    #[test]
    fn group_matcher_parses_positive_ids_numeric_strings_names_and_alias() {
        let cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = [6, "7", "Server Admin"]
channel_groups = [5, "10", "Channel Admin", "@default_channel_admin"]
"#,
        )
        .unwrap();
        assert_eq!(
            cfg.admin.server_groups,
            vec![
                GroupMatcher::Id(6),
                GroupMatcher::Id(7),
                GroupMatcher::Name("Server Admin".to_string()),
            ]
        );
        assert_eq!(
            cfg.admin.channel_groups,
            vec![
                GroupMatcher::Id(5),
                GroupMatcher::Id(10),
                GroupMatcher::Name("Channel Admin".to_string()),
                GroupMatcher::DefaultChannelAdmin,
            ]
        );
    }

    #[test]
    fn group_matcher_rejects_zero_negative_blank_padded_unknown_alias_and_server_alias() {
        for bad in [
            "[admin]\nserver_groups = [0]\n",
            "[admin]\nserver_groups = [-1]\n",
            "[admin]\nserver_groups = [\"0\"]\n",
            "[admin]\nserver_groups = [\"\"]\n",
            "[admin]\nserver_groups = [\"  \"]\n",
            "[admin]\nserver_groups = [\" Server Admin \"]\n",
            "[admin]\nchannel_groups = [\"@unknown_alias\"]\n",
            "[admin]\nserver_groups = [\"@default_channel_admin\"]\n",
            "[[roles]]\nname = \"mod\"\nserver_groups = [\"@default_channel_admin\"]\n",
        ] {
            assert!(
                AclConfig::parse_str(bad).is_err(),
                "expected error for:\n{bad}"
            );
        }
    }

    #[test]
    fn admin_section_preserves_default_server_admin_unless_overridden() {
        let with_extra = AclConfig::parse_str(
            r#"
[admin]
extra_tools = ["mcp:docs:*"]
"#,
        )
        .unwrap();
        assert_eq!(
            with_extra.admin.server_groups,
            vec![GroupMatcher::Name("Server Admin".to_string())]
        );
        assert_eq!(with_extra.admin.extra_tools, vec!["mcp:docs:*"]);

        let cleared = AclConfig::parse_str(
            r#"
[admin]
server_groups = []
uids = ["admin-uid="]
"#,
        )
        .unwrap();
        assert!(cleared.admin.server_groups.is_empty());
        assert_eq!(cleared.admin.uids, vec!["admin-uid="]);
    }

    #[test]
    fn rejects_legacy_acl_format_with_migration_guidance() {
        for legacy in [
            r#"
[[rules]]
server_group_ids = [6]
channel_group_ids = []
allowed_tools = ["*"]
can_target_admins = true

[acl]
protected_group_ids = [6, 7, 8]
"#,
            r#"
[acl]
protected_group_ids = [6]
"#,
            r#"
protected_group_ids = [6]
"#,
        ] {
            let err = AclConfig::parse_str(legacy).unwrap_err().to_string();
            assert!(err.contains("Legacy acl.toml format"), "{err}");
            assert!(err.contains("[admin]"), "{err}");
            assert!(err.contains("[[roles]]"), "{err}");
        }
    }

    #[test]
    fn rejects_unknown_fields_in_all_acl_sections() {
        for unknown in [
            "mystery = 1\n",
            "[default]\nunknown_key = []\n",
            "[admin]\nunknown_key = []\n",
            "[[roles]]\nname = \"mod\"\nallowed_skills = [\"kick_client\"]\n",
            "[[roles]]\nname = \"mod\"\nallowed_tools = [\"kick_client\"]\n",
        ] {
            assert!(
                AclConfig::parse_str(unknown).is_err(),
                "unknown field must be rejected:\n{unknown}"
            );
        }
    }

    #[test]
    fn validates_role_names_uniqueness_and_reserved_names() {
        for bad in [
            "[[roles]]\nname = \"\"\n",
            "[[roles]]\nname = \"bad role\"\n",
            "[[roles]]\nname = \"mod:1\"\n",
            "[[roles]]\nname = \"admin\"\n",
            "[[roles]]\nname = \"Admin\"\n",
            "[[roles]]\nname = \"default\"\n",
            "[[roles]]\nname = \"DEFAULT\"\n",
            "[[roles]]\nname = \"mod\"\n[[roles]]\nname = \"mod\"\n",
            "[[roles]]\nname = \"Mod\"\n[[roles]]\nname = \"mod\"\n",
        ] {
            assert!(
                AclConfig::parse_str(bad).is_err(),
                "invalid role config must fail:\n{bad}"
            );
        }

        let valid = AclConfig::parse_str(
            r#"
[[roles]]
name = "channel_admin-1"
channel_groups = ["@default_channel_admin"]
allow_tools = ["kick_client", "move_client", "schedule:tts"]
"#,
        )
        .unwrap();
        assert_eq!(valid.roles.len(), 1);
        assert_eq!(valid.roles[0].name, "channel_admin-1");
        assert!(!valid.roles[0].can_target_admins);
    }

    #[test]
    fn static_tool_validation_accepts_known_tools_and_mcp_patterns_and_rejects_typos() {
        let valid = AclConfig::parse_str(
            r#"
[default]
deny_tools = ["web_search", "web_fetch"]
extra_tools = ["voice_replay", "mcp:docs:search"]

[admin]
extra_tools = ["mcp:*"]

[[roles]]
name = "ops"
server_groups = ["Ops"]
allow_tools = [
  "get_client_info",
  "music_control",
  "web_search",
  "web_fetch",
  "send_message",
  "memory",
  "memory:bind",
  "schedule",
  "schedule:tts",
  "kick_client",
  "ban_client",
  "move_client",
  "poke_client",
  "voice_replay",
  "mcp:ops:*",
  "mcp:ops:deploy.v1"
]
"#,
        )
        .unwrap();
        assert_eq!(valid.roles[0].allow_tools.len(), 16);

        for bad_tool in [
            "",
            " ",
            " web_search ",
            "*",
            "mcp_tools",
            "kick_clinet",
            "unknown_tool",
            "memory:*",
            "schedule:*",
            "mcp:",
            "mcp:docs",
            "mcp:docs:",
            "mcp::*",
            "mcp:*:*",
            "mcp:bad name:tool",
            "mcp:docs.v1:tool",
        ] {
            for snippet in [
                format!("[default]\ndeny_tools = [{bad_tool:?}]\n"),
                format!("[default]\nextra_tools = [{bad_tool:?}]\n"),
                format!("[admin]\nextra_tools = [{bad_tool:?}]\n"),
                format!("[[roles]]\nname = \"r\"\nallow_tools = [{bad_tool:?}]\n"),
            ] {
                assert!(
                    AclConfig::parse_str(&snippet).is_err(),
                    "invalid tool {bad_tool:?} must fail in:\n{snippet}"
                );
            }
        }
    }

    #[test]
    fn load_optional_returns_default_on_not_found_and_fails_fast_on_errors() {
        let root = std::env::temp_dir().join(format!("tsc-acl-load-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        // 1. Missing file -> built-in default with default_fallback = true
        let missing = root.join("acl.toml");
        let loaded = AclConfig::load_optional(&missing).unwrap();
        assert!(loaded.default_fallback);
        assert_eq!(
            loaded.admin.server_groups,
            vec![GroupMatcher::Name("Server Admin".to_string())]
        );

        // 2. Existing valid file -> default_fallback = false
        let valid_path = root.join("valid.toml");
        std::fs::write(&valid_path, "[default]\ndeny_tools = [\"web_search\"]\n").unwrap();
        let loaded = AclConfig::load_optional(&valid_path).unwrap();
        assert!(!loaded.default_fallback);
        assert_eq!(loaded.default.deny_tools, vec!["web_search"]);

        // 3. Existing malformed TOML -> fail fast
        let bad_toml = root.join("bad.toml");
        std::fs::write(&bad_toml, "[admin\nserver_groups = [").unwrap();
        assert!(AclConfig::load_optional(&bad_toml).is_err());

        // 4. Existing legacy format -> fail fast with migration message
        let legacy_path = root.join("legacy.toml");
        std::fs::write(
            &legacy_path,
            "[[rules]]\nserver_group_ids = [6]\nchannel_group_ids = []\nallowed_tools = [\"*\"]\ncan_target_admins = true\n",
        )
        .unwrap();
        let err = AclConfig::load_optional(&legacy_path)
            .unwrap_err()
            .to_string();
        assert!(err.contains("Invalid ACL config file"), "{err}");

        // 5. Non-NotFound I/O error (directory instead of file) -> fail fast
        let dir_path = root.join("acl_dir");
        std::fs::create_dir_all(&dir_path).unwrap();
        assert!(AclConfig::load_optional(&dir_path).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn example_acl_config_parses_and_validates() {
        let raw = include_str!("../../examples/config/acl.toml");
        let config = AclConfig::parse_str(raw).unwrap();
        assert!(!config.default_fallback);
        assert!(!config.roles.is_empty());
    }
}
