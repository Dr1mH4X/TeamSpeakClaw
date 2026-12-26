use std::collections::BTreeSet;
use std::sync::{PoisonError, RwLock};

use anyhow::{bail, Result};
use tracing::{debug, error, info, warn};

use crate::config::acl::{GroupMatcher, DEFAULT_CHANNEL_ADMIN_ALIAS};
use crate::config::AclConfig;

const MAX_MCP_SERVER_NAME_LEN: usize = 32;

/// Default regular built-in tools open to everyone (still gated by `settings.toml` feature flags).
pub const DEFAULT_REGULAR_TOOLS: &[&str] = &[
    "get_client_info",
    "music_control",
    "web_search",
    "web_fetch",
    "send_message",
    "memory",
    "schedule",
];

/// Default restricted built-in capabilities (default deny unless granted by `[admin]`,
/// `[default].extra_tools`, or `[[roles]].allow_tools`).
pub const DEFAULT_RESTRICTED_TOOLS: &[&str] = &[
    "kick_client",
    "ban_client",
    "move_client",
    "poke_client",
    "voice_replay",
    "memory:bind",
    "schedule:tts",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpAclRule<'a> {
    All,
    ServerAll(&'a str),
    ServerTool(&'a str, &'a str),
}

fn is_valid_mcp_server_name(server: &str) -> bool {
    !server.is_empty()
        && server.len() <= MAX_MCP_SERVER_NAME_LEN
        && server
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse_mcp_acl_rule(rule: &str) -> Option<McpAclRule<'_>> {
    let rest = rule.strip_prefix("mcp:")?;
    if rest == "*" {
        return Some(McpAclRule::All);
    }
    let (server, tool) = rest.split_once(':')?;
    if !is_valid_mcp_server_name(server) || tool.is_empty() || tool.trim() != tool {
        return None;
    }
    if tool == "*" {
        Some(McpAclRule::ServerAll(server))
    } else {
        Some(McpAclRule::ServerTool(server, tool))
    }
}

/// Returns true if `name` is one of the canonical built-in tools or sub-permissions.
pub fn is_known_builtin_tool(name: &str) -> bool {
    DEFAULT_REGULAR_TOOLS.contains(&name) || DEFAULT_RESTRICTED_TOOLS.contains(&name)
}

/// Statically validate a single tool entry in `acl.toml`.
pub fn validate_acl_tool_entry(entry: &str) -> Result<()> {
    if entry.is_empty() || entry.trim() != entry {
        bail!("tool entry must not be empty or whitespace-padded");
    }
    if entry == "*" {
        bail!(
            "bare '*' is not allowed in acl.toml; regular tools are enabled by default, [admin] grants all built-in tools, and MCP must be granted explicitly via 'mcp:*', 'mcp:<server>:*', or 'mcp:<server>:<raw_tool>'"
        );
    }
    if entry == "mcp_tools" {
        bail!(
            "bare 'mcp_tools' is not allowed in acl.toml; grant MCP access via 'mcp:*', 'mcp:<server>:*', or 'mcp:<server>:<raw_tool>'"
        );
    }
    if is_known_builtin_tool(entry) {
        return Ok(());
    }
    if entry.starts_with("mcp:") {
        if parse_mcp_acl_rule(entry).is_some() {
            return Ok(());
        }
        bail!(
            "invalid MCP ACL pattern '{entry}'; expected 'mcp:*', 'mcp:<server>:*', or 'mcp:<server>:<raw_tool>'"
        );
    }
    bail!(
        "unknown tool '{entry}'; expected a built-in tool ({}, {}) or an MCP pattern ('mcp:*', 'mcp:<server>:*', 'mcp:<server>:<raw_tool>')",
        DEFAULT_REGULAR_TOOLS.join(", "),
        DEFAULT_RESTRICTED_TOOLS.join(", ")
    );
}

/// 校验调用者是否被授权访问指定 MCP 服务器上的原始工具名。
pub fn is_mcp_tool_allowed(server: &str, raw_tool: &str, allowed_tools: &[String]) -> bool {
    if !is_valid_mcp_server_name(server) || raw_tool.is_empty() {
        return false;
    }
    allowed_tools
        .iter()
        .any(|rule| match parse_mcp_acl_rule(rule) {
            Some(McpAclRule::All) => true,
            Some(McpAclRule::ServerAll(s)) => s == server,
            Some(McpAclRule::ServerTool(s, t)) => s == server && t == raw_tool,
            None => false,
        })
}

/// 校验调用者是否拥有任意 MCP 授权（`mcp:*` 或有效的 `mcp:<server>:<tool_or_star>`）。
/// 裸写的 `"mcp_tools"` 和 `"*"` 均不构成有效 MCP 授权。
pub fn has_any_mcp_permission(allowed_tools: &[String]) -> bool {
    allowed_tools
        .iter()
        .any(|rule| parse_mcp_acl_rule(rule).is_some())
}

/// 校验调用者是否可见指定 MCP 服务器（`mcp:*` 或该服务器上至少一条有效工具授权）。
pub fn is_mcp_server_visible(server: &str, allowed_tools: &[String]) -> bool {
    if !is_valid_mcp_server_name(server) {
        return false;
    }
    allowed_tools
        .iter()
        .any(|rule| match parse_mcp_acl_rule(rule) {
            Some(McpAclRule::All) => true,
            Some(McpAclRule::ServerAll(s) | McpAclRule::ServerTool(s, _)) => s == server,
            None => false,
        })
}

/// 校验调用者是否被授权使用 `memory` 工具（`memory` 或 `memory:bind`）。
pub fn is_memory_allowed(allowed_tools: &[String]) -> bool {
    allowed_tools
        .iter()
        .any(|rule| matches!(rule.as_str(), "memory" | "memory:bind"))
}

/// 校验调用者是否被授权执行跨平台身份绑定（`memory:bind`）。
pub fn can_bind_memory_identity(allowed_tools: &[String]) -> bool {
    allowed_tools.iter().any(|rule| rule == "memory:bind")
}

/// 校验调用者是否被授权使用 `schedule` 工具（`schedule` 或 `schedule:tts`）。
pub fn is_schedule_allowed(allowed_tools: &[String]) -> bool {
    allowed_tools
        .iter()
        .any(|rule| matches!(rule.as_str(), "schedule" | "schedule:tts"))
}

/// 校验调用者是否被授权创建带 TTS 播报的定时提醒（`schedule:tts`）。
pub fn can_schedule_tts(allowed_tools: &[String]) -> bool {
    allowed_tools.iter().any(|rule| rule == "schedule:tts")
}

/// Caller identity passed into `PermissionGate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallerIdentity<'a> {
    TeamSpeak {
        uid: &'a str,
        server_groups: &'a [u32],
        channel_group_id: u32,
    },
    Im {
        /// `None` for regular admitted IM users (`[default]`);
        /// `Some(role)` for `trusted_users` (`"admin"` or `[[roles]].name`).
        role: Option<&'a str>,
    },
}

/// Target identity for TeamSpeak moderation target-protection checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TsTargetIdentity<'a> {
    pub uid: &'a str,
    pub server_groups: &'a [u32],
    pub channel_group_id: u32,
}

/// Single TeamSpeak group metadata item stored in `TsGroupCatalog`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsGroupEntry {
    pub id: u32,
    pub name: String,
    pub group_type: i32,
}

/// Live TeamSpeak group catalog synced from `initserver` / `ViewStore` / group list RPCs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TsGroupCatalog {
    pub server_groups: Vec<TsGroupEntry>,
    pub channel_groups: Vec<TsGroupEntry>,
    pub default_channel_admin_group_id: Option<u32>,
}

impl TsGroupCatalog {
    pub fn from_ts_groups(
        server_groups: &[tsclient_rs::ServerGroup],
        channel_groups: &[tsclient_rs::ChannelGroup],
        default_channel_admin_group_id: Option<u32>,
    ) -> Self {
        let server_groups = server_groups
            .iter()
            .filter_map(|g| {
                let id = u32::try_from(g.id).ok().filter(|&id| id > 0)?;
                Some(TsGroupEntry {
                    id,
                    name: g.name.clone(),
                    group_type: g.group_type,
                })
            })
            .collect();
        let channel_groups = channel_groups
            .iter()
            .filter_map(|g| {
                let id = u32::try_from(g.id).ok().filter(|&id| id > 0)?;
                Some(TsGroupEntry {
                    id,
                    name: g.name.clone(),
                    group_type: g.group_type,
                })
            })
            .collect();
        Self {
            server_groups,
            channel_groups,
            default_channel_admin_group_id: default_channel_admin_group_id.filter(|&id| id > 0),
        }
    }
}

#[derive(Debug, Clone)]
struct ResolvedGroupRule {
    has_server_groups: bool,
    server_group_ids: Vec<u32>,
    has_channel_groups: bool,
    channel_group_ids: Vec<u32>,
    resolution_incomplete: bool,
}

#[derive(Debug, Clone)]
struct ResolvedTsCatalog {
    admin: ResolvedGroupRule,
    roles: Vec<ResolvedGroupRule>,
}

#[derive(Debug, Clone, Default)]
struct TsCatalogState {
    active_session: Option<u64>,
    cleared_through_session: u64,
    catalog: Option<ResolvedTsCatalog>,
}

pub struct PermissionGate {
    config: AclConfig,
    resolved: RwLock<TsCatalogState>,
}

impl PermissionGate {
    pub fn new(config: AclConfig) -> Self {
        Self {
            config,
            resolved: RwLock::new(TsCatalogState::default()),
        }
    }

    /// Sync the live TeamSpeak group catalog for the given `session` (`0` in unsessioned tests)
    /// and pre-resolve all configured group matchers (Regular groups only, duplicate names fail-closed).
    /// Returns `false` and ignores the update if `session` was already cleared by a racing disconnect
    /// or superseded by a newer session.
    pub fn sync_ts_groups_for_session(&self, session: u64, catalog: TsGroupCatalog) -> bool {
        let regular_type = tsclient_rs::GroupType::Regular as i32;
        let regular_sgs: Vec<&TsGroupEntry> = catalog
            .server_groups
            .iter()
            .filter(|g| g.group_type == regular_type)
            .collect();
        let regular_cgs: Vec<&TsGroupEntry> = catalog
            .channel_groups
            .iter()
            .filter(|g| g.group_type == regular_type)
            .collect();

        let admin_resolved = resolve_group_rule(
            "[admin]",
            &self.config.admin.server_groups,
            &self.config.admin.channel_groups,
            &regular_sgs,
            &regular_cgs,
            catalog.default_channel_admin_group_id,
        );

        let mut roles_resolved = Vec::with_capacity(self.config.roles.len());
        let mut role_summary = Vec::with_capacity(self.config.roles.len());
        for role in &self.config.roles {
            let owner = format!("roles[{}]", role.name);
            let resolved_rule = resolve_group_rule(
                &owner,
                &role.server_groups,
                &role.channel_groups,
                &regular_sgs,
                &regular_cgs,
                catalog.default_channel_admin_group_id,
            );
            role_summary.push(format!(
                "{}(sg={:?}, cg={:?}, uids={})",
                role.name,
                resolved_rule.server_group_ids,
                resolved_rule.channel_group_ids,
                role.uids.len()
            ));
            roles_resolved.push(resolved_rule);
        }

        let mut guard = self
            .resolved
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if session > 0
            && (session <= guard.cleared_through_session
                || guard.active_session.is_some_and(|active| session < active))
        {
            debug!(
                session,
                active_session = ?guard.active_session,
                cleared_through_session = guard.cleared_through_session,
                "Ignoring stale TeamSpeak group catalog sync for disconnected or superseded session"
            );
            return false;
        }

        info!(
            session,
            regular_server_groups = %format_regular_groups(&regular_sgs),
            regular_channel_groups = %format_regular_groups(&regular_cgs),
            default_channel_admin_group_id = ?catalog.default_channel_admin_group_id,
            admin_server_group_ids = ?admin_resolved.server_group_ids,
            admin_channel_group_ids = ?admin_resolved.channel_group_ids,
            admin_resolution_incomplete = admin_resolved.resolution_incomplete,
            admin_uids = self.config.admin.uids.len(),
            roles = ?role_summary,
            "Synced TeamSpeak group catalog into ACL PermissionGate"
        );

        guard.active_session = Some(session);
        guard.catalog = Some(ResolvedTsCatalog {
            admin: admin_resolved,
            roles: roles_resolved,
        });
        true
    }

    #[cfg(test)]
    pub fn sync_ts_groups(&self, catalog: TsGroupCatalog) {
        self.sync_ts_groups_for_session(0, catalog);
    }

    /// Clear the live TeamSpeak group catalog for `session` on disconnect / shutdown so stale
    /// group mappings are never reused or re-installed by a racing in-flight sync.
    pub fn clear_ts_groups_for_session(&self, session: u64) {
        let mut guard = self
            .resolved
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        guard.cleared_through_session = guard
            .cleared_through_session
            .max(session)
            .max(guard.active_session.unwrap_or(0));
        guard.active_session = None;
        guard.catalog = None;
    }

    #[cfg(test)]
    pub fn clear_ts_groups(&self) {
        self.clear_ts_groups_for_session(0);
    }

    /// Compute effective allowed tools for `caller`:
    /// `(DEFAULT_REGULAR_TOOLS - [default].deny_tools) ∪ [default].extra_tools
    ///   ∪ (matched [admin] built-in full set + [admin].extra_tools)
    ///   ∪ (matched [[roles]].allow_tools)`.
    pub fn get_allowed_tools(&self, caller: CallerIdentity<'_>) -> Vec<String> {
        let mut effective = BTreeSet::new();

        for &tool in DEFAULT_REGULAR_TOOLS {
            if !self.config.default.deny_tools.iter().any(|d| d == tool) {
                effective.insert(tool.to_string());
            }
        }
        for tool in &self.config.default.extra_tools {
            effective.insert(tool.clone());
        }

        let resolved_guard = self.resolved.read().unwrap_or_else(PoisonError::into_inner);
        let resolved = resolved_guard.catalog.as_ref();

        if self.matches_admin(caller, resolved) {
            for &tool in DEFAULT_REGULAR_TOOLS {
                effective.insert(tool.to_string());
            }
            for &tool in DEFAULT_RESTRICTED_TOOLS {
                effective.insert(tool.to_string());
            }
            for tool in &self.config.admin.extra_tools {
                effective.insert(tool.clone());
            }
        }

        for (idx, role) in self.config.roles.iter().enumerate() {
            if self.matches_role(idx, role, caller, resolved) {
                for tool in &role.allow_tools {
                    effective.insert(tool.clone());
                }
            }
        }

        effective.into_iter().collect()
    }

    /// Returns true when `caller` matches `[admin]`.
    pub fn has_admin_override(&self, caller: CallerIdentity<'_>) -> bool {
        let resolved_guard = self.resolved.read().unwrap_or_else(PoisonError::into_inner);
        self.matches_admin(caller, resolved_guard.catalog.as_ref())
    }

    /// Returns true if `caller` is allowed to perform moderation actions on `target`.
    /// Any target matching `[admin]` is protected unless `caller` matches `[admin]`
    /// or a `[[roles]]` entry with `can_target_admins = true`.
    pub fn can_target(&self, caller: CallerIdentity<'_>, target: TsTargetIdentity<'_>) -> bool {
        let resolved_guard = self.resolved.read().unwrap_or_else(PoisonError::into_inner);
        let resolved = resolved_guard.catalog.as_ref();

        let is_protected = self.is_target_protected(target, resolved);
        if !is_protected {
            return true;
        }

        if self.matches_admin(caller, resolved) {
            return true;
        }

        self.config.roles.iter().enumerate().any(|(idx, role)| {
            role.can_target_admins && self.matches_role(idx, role, caller, resolved)
        })
    }

    fn is_target_protected(
        &self,
        target: TsTargetIdentity<'_>,
        resolved: Option<&ResolvedTsCatalog>,
    ) -> bool {
        let admin = &self.config.admin;
        let has_group_rules = !admin.server_groups.is_empty() || !admin.channel_groups.is_empty();
        if admin.uids.is_empty() && !has_group_rules {
            return false;
        }
        if !target.uid.is_empty() && admin.uids.iter().any(|u| u == target.uid) {
            return true;
        }
        if !has_group_rules {
            return false;
        }
        // Fail-closed: if [admin] relies on TS groups and catalog is not ready or any
        // [admin] group matcher failed to resolve (missing list, unmatched name, duplicate
        // collision, or missing @default_channel_admin), treat targets as protected rather
        // than failing open.
        let Some(resolved_catalog) = resolved else {
            return true;
        };
        if resolved_catalog.admin.resolution_incomplete {
            return true;
        }
        matches_resolved_groups(
            &resolved_catalog.admin,
            target.server_groups,
            target.channel_group_id,
        )
    }

    fn matches_admin(
        &self,
        caller: CallerIdentity<'_>,
        resolved: Option<&ResolvedTsCatalog>,
    ) -> bool {
        match caller {
            CallerIdentity::Im { role } => role == Some("admin"),
            CallerIdentity::TeamSpeak {
                uid,
                server_groups,
                channel_group_id,
            } => matches_ts_entry(
                &self.config.admin.uids,
                !self.config.admin.server_groups.is_empty(),
                !self.config.admin.channel_groups.is_empty(),
                resolved.map(|c| &c.admin),
                uid,
                server_groups,
                channel_group_id,
            ),
        }
    }

    fn matches_role(
        &self,
        idx: usize,
        role: &crate::config::acl::AclRoleConfig,
        caller: CallerIdentity<'_>,
        resolved: Option<&ResolvedTsCatalog>,
    ) -> bool {
        match caller {
            CallerIdentity::Im { role: im_role } => im_role == Some(role.name.as_str()),
            CallerIdentity::TeamSpeak {
                uid,
                server_groups,
                channel_group_id,
            } => matches_ts_entry(
                &role.uids,
                !role.server_groups.is_empty(),
                !role.channel_groups.is_empty(),
                resolved.and_then(|c| c.roles.get(idx)),
                uid,
                server_groups,
                channel_group_id,
            ),
        }
    }
}

fn matches_ts_entry(
    uids: &[String],
    has_server_groups: bool,
    has_channel_groups: bool,
    resolved: Option<&ResolvedGroupRule>,
    caller_uid: &str,
    caller_server_groups: &[u32],
    caller_channel_group_id: u32,
) -> bool {
    if uids.is_empty() && !has_server_groups && !has_channel_groups {
        return false;
    }
    if !caller_uid.is_empty() && uids.iter().any(|u| u == caller_uid) {
        return true;
    }
    if !has_server_groups && !has_channel_groups {
        return false;
    }
    let Some(resolved_rule) = resolved else {
        return false;
    };
    matches_resolved_groups(resolved_rule, caller_server_groups, caller_channel_group_id)
}

fn matches_resolved_groups(
    rule: &ResolvedGroupRule,
    caller_server_groups: &[u32],
    caller_channel_group_id: u32,
) -> bool {
    let sg_ok = !rule.has_server_groups
        || rule
            .server_group_ids
            .iter()
            .any(|id| caller_server_groups.contains(id));
    let cg_ok =
        !rule.has_channel_groups || rule.channel_group_ids.contains(&caller_channel_group_id);
    sg_ok && cg_ok
}

fn resolve_group_rule(
    owner: &str,
    server_matchers: &[GroupMatcher],
    channel_matchers: &[GroupMatcher],
    regular_sgs: &[&TsGroupEntry],
    regular_cgs: &[&TsGroupEntry],
    default_channel_admin_group_id: Option<u32>,
) -> ResolvedGroupRule {
    let (server_group_ids, sg_complete) =
        resolve_matcher_list(owner, "server", server_matchers, regular_sgs, None);
    let (channel_group_ids, cg_complete) = resolve_matcher_list(
        owner,
        "channel",
        channel_matchers,
        regular_cgs,
        default_channel_admin_group_id,
    );
    ResolvedGroupRule {
        has_server_groups: !server_matchers.is_empty(),
        server_group_ids,
        has_channel_groups: !channel_matchers.is_empty(),
        channel_group_ids,
        resolution_incomplete: !sg_complete || !cg_complete,
    }
}

fn resolve_matcher_list(
    owner: &str,
    kind: &str,
    matchers: &[GroupMatcher],
    regular_groups: &[&TsGroupEntry],
    default_channel_admin_group_id: Option<u32>,
) -> (Vec<u32>, bool) {
    let mut ids = Vec::new();
    let mut complete = true;
    for matcher in matchers {
        match matcher {
            GroupMatcher::Id(id) => {
                if !ids.contains(id) {
                    ids.push(*id);
                }
            }
            GroupMatcher::Name(name) => {
                let target_lower = name.to_lowercase();
                let matched_ids: Vec<u32> = regular_groups
                    .iter()
                    .filter(|g| g.name.to_lowercase() == target_lower)
                    .map(|g| g.id)
                    .collect();
                match matched_ids.as_slice() {
                    [id] => {
                        if !ids.contains(id) {
                            ids.push(*id);
                        }
                    }
                    [] => {
                        complete = false;
                        warn!(
                            section = owner,
                            group_kind = kind,
                            group_name = %name,
                            available_groups = %format_regular_groups(regular_groups),
                            "ACL {kind} group name '{name}' in {owner} matched no Regular {kind} group on the server"
                        );
                    }
                    colliding => {
                        complete = false;
                        error!(
                            section = owner,
                            group_kind = kind,
                            group_name = %name,
                            colliding_ids = ?colliding,
                            "ACL {kind} group name '{name}' in {owner} matched multiple Regular {kind} groups ({colliding:?}); ignoring matcher (fail-closed). Use an explicit numeric group ID instead."
                        );
                    }
                }
            }
            GroupMatcher::DefaultChannelAdmin => match default_channel_admin_group_id {
                Some(id) => {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                None => {
                    complete = false;
                    warn!(
                        section = owner,
                        alias = DEFAULT_CHANNEL_ADMIN_ALIAS,
                        available_groups = %format_regular_groups(regular_groups),
                        "ACL alias '{DEFAULT_CHANNEL_ADMIN_ALIAS}' in {owner} could not be resolved because virtualserver_default_channel_admin_group was unavailable"
                    );
                }
            },
        }
    }
    (ids, complete)
}

fn format_regular_groups(groups: &[&TsGroupEntry]) -> String {
    if groups.is_empty() {
        return "<none>".to_string();
    }
    groups
        .iter()
        .map(|g| format!("{} ({})", g.name, g.id))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard_catalog() -> TsGroupCatalog {
        TsGroupCatalog {
            server_groups: vec![
                // Template & Query groups with identical names must be ignored
                TsGroupEntry {
                    id: 3,
                    name: "Server Admin".to_string(),
                    group_type: tsclient_rs::GroupType::Template as i32,
                },
                TsGroupEntry {
                    id: 2,
                    name: "Server Admin".to_string(),
                    group_type: tsclient_rs::GroupType::Query as i32,
                },
                TsGroupEntry {
                    id: 6,
                    name: "Server Admin".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
                TsGroupEntry {
                    id: 7,
                    name: "Normal".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
                TsGroupEntry {
                    id: 8,
                    name: "Guest".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
            ],
            channel_groups: vec![
                TsGroupEntry {
                    id: 1,
                    name: "Channel Admin".to_string(),
                    group_type: tsclient_rs::GroupType::Template as i32,
                },
                TsGroupEntry {
                    id: 5,
                    name: "Channel Admin".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
                TsGroupEntry {
                    id: 8,
                    name: "Guest".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
            ],
            default_channel_admin_group_id: Some(5),
        }
    }

    fn ts_caller<'a>(uid: &'a str, sgs: &'a [u32], cg: u32) -> CallerIdentity<'a> {
        CallerIdentity::TeamSpeak {
            uid,
            server_groups: sgs,
            channel_group_id: cg,
        }
    }

    fn tools(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn default_tiering_opens_regular_tools_and_keeps_restricted_and_mcp_denied() {
        let gate = PermissionGate::new(AclConfig::default());
        gate.sync_ts_groups(standard_catalog());

        let regular = gate.get_allowed_tools(ts_caller("guest-uid", &[8], 8));
        for tool in DEFAULT_REGULAR_TOOLS {
            assert!(
                regular.iter().any(|t| t == tool),
                "missing regular tool {tool}"
            );
        }
        for tool in DEFAULT_RESTRICTED_TOOLS {
            assert!(
                !regular.iter().any(|t| t == tool),
                "restricted tool {tool} must not be open by default"
            );
        }
        assert!(!has_any_mcp_permission(&regular));
        assert!(!gate.has_admin_override(ts_caller("guest-uid", &[8], 8)));
    }

    #[test]
    fn admin_grants_all_builtin_tools_and_strictly_isolates_mcp() {
        let gate = PermissionGate::new(AclConfig::default());
        gate.sync_ts_groups(standard_catalog());

        // Case-insensitive Regular match ignores Template(3) and Query(2)
        assert!(!gate.has_admin_override(ts_caller("tpl-uid", &[3], 0)));
        assert!(!gate.has_admin_override(ts_caller("qry-uid", &[2], 0)));
        assert!(gate.has_admin_override(ts_caller("adm-uid", &[6], 0)));

        let admin_tools = gate.get_allowed_tools(ts_caller("adm-uid", &[6], 0));
        for tool in DEFAULT_REGULAR_TOOLS {
            assert!(admin_tools.iter().any(|t| t == tool));
        }
        for tool in DEFAULT_RESTRICTED_TOOLS {
            assert!(admin_tools.iter().any(|t| t == tool));
        }
        // Strict MCP isolation: [admin] does NOT grant MCP unless explicitly added
        assert!(!has_any_mcp_permission(&admin_tools));
        assert!(!is_mcp_server_visible("docs", &admin_tools));
        assert!(!is_mcp_tool_allowed("docs", "search", &admin_tools));

        // Explicit [admin].extra_tools enables MCP
        let with_mcp = AclConfig::parse_str(
            r#"
[admin]
extra_tools = ["mcp:*"]
"#,
        )
        .unwrap();
        let gate_mcp = PermissionGate::new(with_mcp);
        gate_mcp.sync_ts_groups(standard_catalog());
        let admin_mcp_tools = gate_mcp.get_allowed_tools(ts_caller("adm-uid", &[6], 0));
        assert!(has_any_mcp_permission(&admin_mcp_tools));
        assert!(is_mcp_server_visible("docs", &admin_mcp_tools));
        assert!(is_mcp_tool_allowed("docs", "search", &admin_mcp_tools));
    }

    #[test]
    fn default_deny_tools_subtracts_only_default_layer_and_never_blocks_roles_or_admin() {
        let cfg = AclConfig::parse_str(
            r#"
[default]
deny_tools = ["web_search", "send_message"]
extra_tools = ["voice_replay"]

[admin]
server_groups = ["server admin"]

[[roles]]
name = "researcher"
server_groups = ["Normal"]
allow_tools = ["web_search", "mcp:docs:*"]
"#,
        )
        .unwrap();
        let gate = PermissionGate::new(cfg);
        gate.sync_ts_groups(standard_catalog());

        // Guest: default minus deny_tools + default extra_tools
        let guest = gate.get_allowed_tools(ts_caller("g", &[8], 0));
        assert!(!guest.contains(&"web_search".to_string()));
        assert!(!guest.contains(&"send_message".to_string()));
        assert!(guest.contains(&"music_control".to_string()));
        assert!(guest.contains(&"voice_replay".to_string()));

        // Role: regains web_search + gets mcp:docs:* (still doesn't have send_message)
        let researcher = gate.get_allowed_tools(ts_caller("r", &[7], 0));
        assert!(researcher.contains(&"web_search".to_string()));
        assert!(!researcher.contains(&"send_message".to_string()));
        assert!(researcher.contains(&"voice_replay".to_string()));
        assert!(is_mcp_tool_allowed("docs", "query", &researcher));
        assert!(!is_mcp_tool_allowed("ops", "deploy", &researcher));

        // Admin: regains ALL built-in tools including web_search and send_message
        let admin = gate.get_allowed_tools(ts_caller("a", &[6], 0));
        assert!(admin.contains(&"web_search".to_string()));
        assert!(admin.contains(&"send_message".to_string()));
        assert!(admin.contains(&"kick_client".to_string()));
        assert!(!has_any_mcp_permission(&admin));
    }

    #[test]
    fn duplicate_regular_group_name_fails_closed() {
        let cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = ["Server Admin"]

[[roles]]
name = "mod"
server_groups = ["DupGroup"]
allow_tools = ["kick_client"]
"#,
        )
        .unwrap();
        let gate = PermissionGate::new(cfg);
        gate.sync_ts_groups(TsGroupCatalog {
            server_groups: vec![
                TsGroupEntry {
                    id: 6,
                    name: "Server Admin".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
                TsGroupEntry {
                    id: 10,
                    name: "DupGroup".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
                TsGroupEntry {
                    id: 11,
                    name: "dupgroup".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
            ],
            channel_groups: Vec::new(),
            default_channel_admin_group_id: None,
        });

        // Neither colliding Regular ID matches "DupGroup"
        assert!(!gate
            .get_allowed_tools(ts_caller("u1", &[10], 0))
            .contains(&"kick_client".to_string()));
        assert!(!gate
            .get_allowed_tools(ts_caller("u2", &[11], 0))
            .contains(&"kick_client".to_string()));
        // Unrelated unique group still resolves normally
        assert!(gate.has_admin_override(ts_caller("adm", &[6], 0)));
    }

    #[test]
    fn sync_ts_groups_emits_error_on_duplicate_and_warn_with_available_groups_on_unmatched() {
        use std::sync::{Arc, Mutex};
        use tracing_subscriber::layer::SubscriberExt;

        #[derive(Clone, Default)]
        struct CaptureLayer(Arc<Mutex<Vec<(tracing::Level, String)>>>);

        struct FieldCollector(String);
        impl tracing::field::Visit for FieldCollector {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if !self.0.is_empty() {
                    self.0.push(' ');
                }
                self.0.push_str(&format!("{}={value:?}", field.name()));
            }
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                if !self.0.is_empty() {
                    self.0.push(' ');
                }
                self.0.push_str(&format!("{}={value}", field.name()));
            }
        }

        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CaptureLayer {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _ctx: tracing_subscriber::layer::Context<'_, S>,
            ) {
                let mut collector = FieldCollector(String::new());
                event.record(&mut collector);
                self.0
                    .lock()
                    .unwrap()
                    .push((*event.metadata().level(), collector.0));
            }
        }

        let cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = ["DupAdmin"]

[[roles]]
name = "missing_role"
server_groups = ["NoSuchServerGroup"]
channel_groups = ["NoSuchChannelGroup"]
allow_tools = ["kick_client"]
"#,
        )
        .unwrap();
        let gate = PermissionGate::new(cfg);

        let captured = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(CaptureLayer(Arc::clone(&captured)));
        let _guard = tracing::subscriber::set_default(subscriber);

        gate.sync_ts_groups(TsGroupCatalog {
            server_groups: vec![
                TsGroupEntry {
                    id: 6,
                    name: "DupAdmin".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
                TsGroupEntry {
                    id: 9,
                    name: "dupadmin".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
                TsGroupEntry {
                    id: 7,
                    name: "Normal".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
            ],
            channel_groups: vec![TsGroupEntry {
                id: 5,
                name: "Channel Admin".to_string(),
                group_type: tsclient_rs::GroupType::Regular as i32,
            }],
            default_channel_admin_group_id: Some(5),
        });

        let logs = captured.lock().unwrap();
        assert!(
            logs.iter().any(|(lvl, msg)| *lvl == tracing::Level::ERROR
                && msg.contains("DupAdmin")
                && msg.contains("6")
                && msg.contains("9")),
            "expected error log listing colliding Regular IDs, got: {logs:?}"
        );
        assert!(
            logs.iter().any(|(lvl, msg)| *lvl == tracing::Level::WARN
                && msg.contains("NoSuchServerGroup")
                && msg.contains("Normal (7)")),
            "expected warn log listing available Regular server groups, got: {logs:?}"
        );
        assert!(
            logs.iter().any(|(lvl, msg)| *lvl == tracing::Level::WARN
                && msg.contains("NoSuchChannelGroup")
                && msg.contains("Channel Admin (5)")),
            "expected warn log listing available Regular channel groups, got: {logs:?}"
        );
        assert!(
            logs.iter().any(|(lvl, msg)| *lvl == tracing::Level::INFO
                && msg.contains("Synced TeamSpeak group catalog")),
            "expected info summary log, got: {logs:?}"
        );
    }

    #[test]
    fn pre_connect_and_clear_ts_groups_fail_closed_for_groups_but_allow_uids() {
        let cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = [6, "Server Admin"]
uids = ["admin-uid="]

[[roles]]
name = "channel_admin"
channel_groups = ["@default_channel_admin"]
uids = ["mod-uid="]
allow_tools = ["kick_client"]
"#,
        )
        .unwrap();
        let gate = PermissionGate::new(cfg);

        // Pre-connect (catalog is None): group rules fail closed (both numeric ID & name & alias)
        assert!(!gate.has_admin_override(ts_caller("other", &[6], 0)));
        assert!(!gate
            .get_allowed_tools(ts_caller("other", &[6], 5))
            .contains(&"kick_client".to_string()));

        // Pre-connect: UID rules STILL match
        assert!(gate.has_admin_override(ts_caller("admin-uid=", &[], 0)));
        assert!(gate
            .get_allowed_tools(ts_caller("mod-uid=", &[], 0))
            .contains(&"kick_client".to_string()));

        // Pre-connect target protection fails closed when [admin] has group matchers
        let unknown_target = TsTargetIdentity {
            uid: "target-uid",
            server_groups: &[8],
            channel_group_id: 8,
        };
        assert!(!gate.can_target(ts_caller("mod-uid=", &[], 0), unknown_target));
        assert!(gate.can_target(ts_caller("admin-uid=", &[], 0), unknown_target));

        // Sync catalog -> group rules activate
        gate.sync_ts_groups(standard_catalog());
        assert!(gate.has_admin_override(ts_caller("other", &[6], 0)));
        assert!(gate
            .get_allowed_tools(ts_caller("other", &[], 5))
            .contains(&"kick_client".to_string()));
        assert!(gate.can_target(ts_caller("mod-uid=", &[], 0), unknown_target));

        // Clear catalog on disconnect -> group rules immediately fail closed again
        gate.clear_ts_groups();
        assert!(!gate.has_admin_override(ts_caller("other", &[6], 0)));
        assert!(!gate
            .get_allowed_tools(ts_caller("other", &[], 5))
            .contains(&"kick_client".to_string()));
        assert!(gate.has_admin_override(ts_caller("admin-uid=", &[], 0)));
    }

    #[test]
    fn matcher_semantics_handle_empty_uid_override_and_both_group_sides() {
        let cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = []
channel_groups = []
uids = []

[[roles]]
name = "empty_role"
allow_tools = ["ban_client"]

[[roles]]
name = "both_sides"
server_groups = ["Normal"]
channel_groups = ["@default_channel_admin"]
uids = ["vip-uid"]
allow_tools = ["kick_client"]
"#,
        )
        .unwrap();
        let gate = PermissionGate::new(cfg);
        gate.sync_ts_groups(standard_catalog());

        // Empty [admin] and empty [[roles]] match nobody
        assert!(!gate.has_admin_override(ts_caller("anyone", &[6, 7, 8], 5)));
        assert!(!gate
            .get_allowed_tools(ts_caller("anyone", &[6, 7, 8], 5))
            .contains(&"ban_client".to_string()));

        // Both server_groups and channel_groups specified -> must match both sides
        assert!(!gate
            .get_allowed_tools(ts_caller("u", &[7], 8))
            .contains(&"kick_client".to_string()));
        assert!(!gate
            .get_allowed_tools(ts_caller("u", &[8], 5))
            .contains(&"kick_client".to_string()));
        assert!(gate
            .get_allowed_tools(ts_caller("u", &[7], 5))
            .contains(&"kick_client".to_string()));

        // UID matches independently of groups
        assert!(gate
            .get_allowed_tools(ts_caller("vip-uid", &[], 0))
            .contains(&"kick_client".to_string()));

        // Empty caller UID never matches
        assert!(!gate
            .get_allowed_tools(ts_caller("", &[], 0))
            .contains(&"kick_client".to_string()));
    }

    #[test]
    fn target_protection_protects_admin_by_server_group_channel_group_and_uid() {
        let cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = ["Server Admin"]
uids = ["uid-admin"]

[[roles]]
name = "mod"
server_groups = ["Normal"]
allow_tools = ["kick_client"]
can_target_admins = false

[[roles]]
name = "super_mod"
uids = ["super-mod-uid"]
allow_tools = ["kick_client"]
can_target_admins = true
"#,
        )
        .unwrap();
        let gate = PermissionGate::new(cfg);
        gate.sync_ts_groups(standard_catalog());

        let normal_target = TsTargetIdentity {
            uid: "guest-uid",
            server_groups: &[8],
            channel_group_id: 8,
        };
        let sg_admin_target = TsTargetIdentity {
            uid: "sg-admin",
            server_groups: &[6],
            channel_group_id: 8,
        };
        let uid_admin_target = TsTargetIdentity {
            uid: "uid-admin",
            server_groups: &[8],
            channel_group_id: 8,
        };

        let regular_mod = ts_caller("mod-1", &[7], 8);
        let super_mod = ts_caller("super-mod-uid", &[8], 8);
        let admin = ts_caller("adm-1", &[6], 8);

        assert!(gate.can_target(regular_mod, normal_target));
        assert!(!gate.can_target(regular_mod, sg_admin_target));
        assert!(!gate.can_target(regular_mod, uid_admin_target));

        assert!(gate.can_target(super_mod, sg_admin_target));
        assert!(gate.can_target(super_mod, uid_admin_target));
        assert!(!gate.has_admin_override(super_mod));

        assert!(gate.can_target(admin, sg_admin_target));
        assert!(gate.can_target(admin, uid_admin_target));

        // Channel-group admin protection
        let cg_admin_cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = []
channel_groups = ["@default_channel_admin"]
"#,
        )
        .unwrap();
        let cg_gate = PermissionGate::new(cg_admin_cfg);
        cg_gate.sync_ts_groups(standard_catalog());
        let cg_admin_target = TsTargetIdentity {
            uid: "ch-adm",
            server_groups: &[8],
            channel_group_id: 5,
        };
        assert!(!cg_gate.can_target(regular_mod, cg_admin_target));
        assert!(cg_gate.can_target(ts_caller("other-ch-adm", &[8], 5), cg_admin_target));
    }

    #[test]
    fn im_identity_evaluates_default_admin_and_named_role() {
        let cfg = AclConfig::parse_str(
            r#"
[default]
deny_tools = ["web_fetch"]

[admin]
extra_tools = ["mcp:ops:*"]

[[roles]]
name = "helper"
allow_tools = ["web_fetch", "schedule:tts", "mcp:docs:search"]
"#,
        )
        .unwrap();
        let gate = PermissionGate::new(cfg);

        // Regular IM user: [default] only, works without TS catalog
        let guest = gate.get_allowed_tools(CallerIdentity::Im { role: None });
        assert!(!guest.contains(&"web_fetch".to_string()));
        assert!(guest.contains(&"send_message".to_string()));
        assert!(!guest.contains(&"kick_client".to_string()));
        assert!(!gate.has_admin_override(CallerIdentity::Im { role: None }));

        // Trusted IM user mapped to custom role
        let helper = gate.get_allowed_tools(CallerIdentity::Im {
            role: Some("helper"),
        });
        assert!(helper.contains(&"web_fetch".to_string()));
        assert!(can_schedule_tts(&helper));
        assert!(is_mcp_tool_allowed("docs", "search", &helper));
        assert!(!is_mcp_tool_allowed("ops", "deploy", &helper));
        assert!(!gate.has_admin_override(CallerIdentity::Im {
            role: Some("helper"),
        }));

        // Trusted IM user mapped to "admin"
        let admin = gate.get_allowed_tools(CallerIdentity::Im {
            role: Some("admin"),
        });
        assert!(admin.contains(&"web_fetch".to_string()));
        assert!(admin.contains(&"kick_client".to_string()));
        assert!(can_bind_memory_identity(&admin));
        assert!(can_schedule_tts(&admin));
        assert!(is_mcp_tool_allowed("ops", "deploy", &admin));
        assert!(gate.has_admin_override(CallerIdentity::Im {
            role: Some("admin"),
        }));
    }

    #[test]
    fn mcp_acl_helpers_enforce_mcp_wildcard_server_and_tool_patterns() {
        let all_mcp = tools(&["mcp:*"]);
        assert!(has_any_mcp_permission(&all_mcp));
        assert!(is_mcp_server_visible("docs", &all_mcp));
        assert!(is_mcp_tool_allowed("docs", "search", &all_mcp));
        assert!(!is_mcp_server_visible("", &all_mcp));
        assert!(!is_mcp_tool_allowed("", "search", &all_mcp));
        assert!(!is_mcp_tool_allowed("docs", "", &all_mcp));

        let server_wild = tools(&["mcp:docs:*"]);
        assert!(has_any_mcp_permission(&server_wild));
        assert!(is_mcp_server_visible("docs", &server_wild));
        assert!(!is_mcp_server_visible("ops", &server_wild));
        assert!(is_mcp_tool_allowed("docs", "search", &server_wild));
        assert!(is_mcp_tool_allowed("docs", "ns:read", &server_wild));
        assert!(!is_mcp_tool_allowed("ops", "search", &server_wild));

        let exact = tools(&["mcp:docs:search", "mcp:docs:ns:read"]);
        assert!(has_any_mcp_permission(&exact));
        assert!(is_mcp_server_visible("docs", &exact));
        assert!(!is_mcp_server_visible("ops", &exact));
        assert!(is_mcp_tool_allowed("docs", "search", &exact));
        assert!(is_mcp_tool_allowed("docs", "ns:read", &exact));
        assert!(!is_mcp_tool_allowed("docs", "write", &exact));
        assert!(!is_mcp_tool_allowed("ops", "search", &exact));

        // Valid 32-char boundary
        let max_len_server = format!("{}-_0", "a".repeat(29));
        assert_eq!(max_len_server.len(), 32);
        let max_len_rules = vec![format!("mcp:{max_len_server}:v1.search")];
        assert!(has_any_mcp_permission(&max_len_rules));
        assert!(is_mcp_server_visible(&max_len_server, &max_len_rules));
        assert!(is_mcp_tool_allowed(
            &max_len_server,
            "v1.search",
            &max_len_rules
        ));
    }

    #[test]
    fn mcp_acl_helpers_reject_bare_star_bare_mcp_tools_and_malformed_patterns() {
        let too_long_server = "a".repeat(33);
        let too_long_rule = format!("mcp:{too_long_server}:*");
        for invalid in [
            tools(&[]),
            tools(&["*"]),
            tools(&["web_search", "music_control"]),
            tools(&["mcp_tools"]),
            tools(&["mcp:"]),
            tools(&["mcp:docs"]),
            tools(&["mcp:docs:"]),
            tools(&["mcp:docs: "]),
            tools(&["mcp::*"]),
            tools(&["mcp::search"]),
            tools(&["mcp:*:*"]),
            tools(&["mcp:bad name:tool"]),
            tools(&["mcp:docs.v1:tool"]),
            tools(&["mcp::"]),
            vec![too_long_rule],
        ] {
            assert!(
                !has_any_mcp_permission(&invalid),
                "unexpected MCP permission for {invalid:?}"
            );
            assert!(
                !is_mcp_server_visible("docs", &invalid),
                "unexpected server visibility for {invalid:?}"
            );
            assert!(
                !is_mcp_server_visible(&too_long_server, &invalid),
                "unexpected oversized server visibility for {invalid:?}"
            );
            assert!(
                !is_mcp_tool_allowed("docs", "search", &invalid),
                "unexpected tool allow for {invalid:?}"
            );
            assert!(
                !is_mcp_tool_allowed("bad name", "tool", &invalid),
                "unexpected malformed server allow for {invalid:?}"
            );
        }
    }

    #[test]
    fn memory_and_schedule_acl_helpers_do_not_accept_bare_wildcard() {
        assert!(!is_memory_allowed(&tools(&["*"])));
        assert!(!can_bind_memory_identity(&tools(&["*"])));
        assert!(is_memory_allowed(&tools(&["memory"])));
        assert!(!can_bind_memory_identity(&tools(&["memory"])));
        assert!(is_memory_allowed(&tools(&["memory:bind"])));
        assert!(can_bind_memory_identity(&tools(&["memory:bind"])));

        assert!(!is_schedule_allowed(&tools(&["*"])));
        assert!(!can_schedule_tts(&tools(&["*"])));
        assert!(is_schedule_allowed(&tools(&["schedule"])));
        assert!(!can_schedule_tts(&tools(&["schedule"])));
        assert!(is_schedule_allowed(&tools(&["schedule:tts"])));
        assert!(can_schedule_tts(&tools(&["schedule:tts"])));
    }

    #[test]
    fn incomplete_admin_group_resolution_fails_closed_for_target_protection() {
        let cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = ["Server Admin"]
uids = ["uid-admin"]

[[roles]]
name = "mod"
server_groups = [7]
allow_tools = ["kick_client"]
can_target_admins = false

[[roles]]
name = "super_mod"
uids = ["super-mod"]
allow_tools = ["kick_client"]
can_target_admins = true
"#,
        )
        .unwrap();

        let target = TsTargetIdentity {
            uid: "maybe-admin",
            server_groups: &[6],
            channel_group_id: 8,
        };
        let regular_mod = ts_caller("mod-1", &[7], 8);
        let super_mod = ts_caller("super-mod", &[], 8);
        let uid_admin = ts_caller("uid-admin", &[], 8);

        // 1. Empty server_groups (e.g. non-fatal list_server_groups 2568 error): fail closed!
        let gate_empty = PermissionGate::new(cfg.clone());
        gate_empty.sync_ts_groups(TsGroupCatalog::default());
        assert!(!gate_empty.has_admin_override(ts_caller("other", &[6], 8)));
        assert!(!gate_empty.can_target(regular_mod, target));
        assert!(gate_empty.can_target(super_mod, target));
        assert!(gate_empty.can_target(uid_admin, target));

        // 2. Colliding duplicate Regular "Server Admin" group names: fail closed!
        let gate_dup = PermissionGate::new(cfg);
        gate_dup.sync_ts_groups(TsGroupCatalog {
            server_groups: vec![
                TsGroupEntry {
                    id: 6,
                    name: "Server Admin".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
                TsGroupEntry {
                    id: 12,
                    name: "server admin".to_string(),
                    group_type: tsclient_rs::GroupType::Regular as i32,
                },
            ],
            channel_groups: Vec::new(),
            default_channel_admin_group_id: None,
        });
        assert!(!gate_dup.has_admin_override(ts_caller("other", &[6], 8)));
        assert!(!gate_dup.can_target(regular_mod, target));

        // 3. Unresolved @default_channel_admin on [admin]: fail closed!
        let cg_cfg = AclConfig::parse_str(
            r#"
[admin]
server_groups = []
channel_groups = ["@default_channel_admin"]

[[roles]]
name = "mod"
server_groups = [7]
allow_tools = ["kick_client"]
can_target_admins = false
"#,
        )
        .unwrap();
        let gate_cg = PermissionGate::new(cg_cfg);
        gate_cg.sync_ts_groups(TsGroupCatalog {
            server_groups: Vec::new(),
            channel_groups: Vec::new(),
            default_channel_admin_group_id: None,
        });
        assert!(!gate_cg.can_target(regular_mod, target));
    }

    #[test]
    fn session_gated_sync_drops_stale_catalog_after_disconnect_clear() {
        let gate = PermissionGate::new(AclConfig::default());
        let admin_caller = ts_caller("u1", &[6], 0);

        // Session 3 syncs normally
        assert!(gate.sync_ts_groups_for_session(3, standard_catalog()));
        assert!(gate.has_admin_override(admin_caller));

        // Disconnect clears session 3
        gate.clear_ts_groups_for_session(3);
        assert!(!gate.has_admin_override(admin_caller));

        // Racing late sync for session 3 (or older session 2) is dropped under lock
        assert!(!gate.sync_ts_groups_for_session(3, standard_catalog()));
        assert!(!gate.sync_ts_groups_for_session(2, standard_catalog()));
        assert!(!gate.has_admin_override(admin_caller));

        // New reconnected session 4 installs cleanly
        assert!(gate.sync_ts_groups_for_session(4, standard_catalog()));
        assert!(gate.has_admin_override(admin_caller));
    }
}
