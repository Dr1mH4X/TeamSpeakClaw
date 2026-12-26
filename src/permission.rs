use crate::config::acl::AclRule;
use crate::config::AclConfig;

const MAX_MCP_SERVER_NAME_LEN: usize = 32;

fn is_valid_mcp_server_name(server: &str) -> bool {
    !server.is_empty()
        && server.len() <= MAX_MCP_SERVER_NAME_LEN
        && server
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse_mcp_acl_rule(rule: &str) -> Option<(&str, &str)> {
    let (server, tool) = rule.strip_prefix("mcp:")?.split_once(':')?;
    if !is_valid_mcp_server_name(server) || tool.is_empty() {
        return None;
    }
    Some((server, tool))
}

/// 校验调用者是否被授权访问指定 MCP 服务器上的原始工具名。
pub fn is_mcp_tool_allowed(server: &str, raw_tool: &str, allowed_tools: &[String]) -> bool {
    if !is_valid_mcp_server_name(server) || raw_tool.is_empty() {
        return false;
    }
    allowed_tools.iter().any(|rule| {
        rule == "*"
            || parse_mcp_acl_rule(rule)
                .is_some_and(|(s, t)| s == server && (t == "*" || t == raw_tool))
    })
}

/// 校验调用者是否拥有任意 MCP 授权（`*` 或有效的 `mcp:<server>:<tool_or_star>`）。
/// 裸写的 `"mcp_tools"` 不构成有效 MCP 授权。
pub fn has_any_mcp_permission(allowed_tools: &[String]) -> bool {
    allowed_tools
        .iter()
        .any(|rule| rule == "*" || parse_mcp_acl_rule(rule).is_some())
}

/// 校验调用者是否可见指定 MCP 服务器（`*` 或该服务器上至少一条有效工具授权）。
pub fn is_mcp_server_visible(server: &str, allowed_tools: &[String]) -> bool {
    if !is_valid_mcp_server_name(server) {
        return false;
    }
    allowed_tools
        .iter()
        .any(|rule| rule == "*" || parse_mcp_acl_rule(rule).is_some_and(|(s, _)| s == server))
}

/// 校验调用者是否被授权使用 `memory` 工具（`*`、`memory` 或 `memory:bind`）。
pub fn is_memory_allowed(allowed_tools: &[String]) -> bool {
    allowed_tools
        .iter()
        .any(|rule| matches!(rule.as_str(), "*" | "memory" | "memory:bind"))
}

/// 校验调用者是否被授权执行跨平台身份绑定（`*` 或 `memory:bind`）。
pub fn can_bind_memory_identity(allowed_tools: &[String]) -> bool {
    allowed_tools
        .iter()
        .any(|rule| matches!(rule.as_str(), "*" | "memory:bind"))
}

/// 校验调用者是否被授权使用 `schedule` 工具（`*`、`schedule` 或 `schedule:tts`）。
pub fn is_schedule_allowed(allowed_tools: &[String]) -> bool {
    allowed_tools
        .iter()
        .any(|rule| matches!(rule.as_str(), "*" | "schedule" | "schedule:tts"))
}

/// 校验调用者是否被授权创建带 TTS 播报的定时提醒（`*` 或 `schedule:tts`）。
pub fn can_schedule_tts(allowed_tools: &[String]) -> bool {
    allowed_tools
        .iter()
        .any(|rule| matches!(rule.as_str(), "*" | "schedule:tts"))
}

pub struct PermissionGate {
    config: AclConfig,
}

impl PermissionGate {
    pub fn new(config: AclConfig) -> Self {
        Self { config }
    }

    fn matches_rule(
        &self,
        rule: &AclRule,
        caller_groups: &[u32],
        caller_channel_group_id: u32,
    ) -> bool {
        let match_server_group = if rule.server_group_ids.is_empty() {
            true
        } else {
            rule.server_group_ids
                .iter()
                .any(|gid| caller_groups.contains(gid))
        };

        let match_channel_group = if rule.channel_group_ids.is_empty() {
            true
        } else {
            rule.channel_group_ids.contains(&caller_channel_group_id)
        };

        match_server_group && match_channel_group
    }

    pub fn get_allowed_tools(
        &self,
        caller_groups: &[u32],
        caller_channel_group_id: u32,
    ) -> Vec<String> {
        let mut tools = Vec::new();
        for rule in &self.config.rules {
            if self.matches_rule(rule, caller_groups, caller_channel_group_id) {
                if rule.allowed_tools.iter().any(|s| s == "*") {
                    return vec!["*".to_string()];
                }
                tools.extend(rule.allowed_tools.clone());
            }
        }
        tools.sort();
        tools.dedup();
        tools
    }

    pub fn can_target(
        &self,
        caller_groups: &[u32],
        caller_channel_group_id: u32,
        target_groups: &[u32],
    ) -> bool {
        let is_protected = target_groups
            .iter()
            .any(|gid| self.config.acl.protected_group_ids.contains(gid));
        if !is_protected {
            return true;
        }

        self.config.rules.iter().any(|rule| {
            rule.can_target_admins
                && self.matches_rule(rule, caller_groups, caller_channel_group_id)
        })
    }

    /// 校验调用者是否拥有管理员覆盖权限：命中任一 `can_target_admins == true` 或允许 `"*"` 的规则。
    pub fn has_admin_override(&self, caller_groups: &[u32], caller_channel_group_id: u32) -> bool {
        self.config.rules.iter().any(|rule| {
            self.matches_rule(rule, caller_groups, caller_channel_group_id)
                && (rule.can_target_admins || rule.allowed_tools.iter().any(|t| t == "*"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::acl::AclSettings;

    fn rule(server_group_ids: Vec<u32>, can_target_admins: bool) -> AclRule {
        AclRule {
            server_group_ids,
            channel_group_ids: Vec::new(),
            allowed_tools: Vec::new(),
            can_target_admins,
        }
    }

    #[test]
    fn target_permission_combines_all_matching_rules() {
        let gate = PermissionGate::new(AclConfig {
            rules: vec![rule(Vec::new(), false), rule(vec![6], true)],
            acl: AclSettings {
                protected_group_ids: vec![6],
            },
        });

        assert!(gate.can_target(&[6], 0, &[6]));
    }

    #[test]
    fn protected_target_is_denied_without_an_explicit_grant() {
        let gate = PermissionGate::new(AclConfig {
            rules: vec![rule(Vec::new(), false)],
            acl: AclSettings {
                protected_group_ids: vec![6],
            },
        });

        assert!(!gate.can_target(&[8], 0, &[6]));
    }

    #[test]
    fn nonzero_channel_group_controls_tools_and_protected_targets() {
        let gate = PermissionGate::new(AclConfig {
            rules: vec![AclRule {
                server_group_ids: Vec::new(),
                channel_group_ids: vec![42],
                allowed_tools: vec!["move_client".to_string()],
                can_target_admins: true,
            }],
            acl: AclSettings {
                protected_group_ids: vec![6],
            },
        });

        assert_eq!(
            gate.get_allowed_tools(&[], 42),
            vec!["move_client".to_string()]
        );
        assert!(gate.get_allowed_tools(&[], 0).is_empty());
        assert!(gate.can_target(&[], 42, &[6]));
        assert!(!gate.can_target(&[], 0, &[6]));
    }

    fn tools(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn mcp_acl_helpers_enforce_wildcard_server_and_tool_patterns() {
        let wildcard = tools(&["*"]);
        assert!(has_any_mcp_permission(&wildcard));
        assert!(is_mcp_server_visible("docs", &wildcard));
        assert!(is_mcp_tool_allowed("docs", "search", &wildcard));
        assert!(!is_mcp_server_visible("", &wildcard));
        assert!(!is_mcp_tool_allowed("", "search", &wildcard));
        assert!(!is_mcp_tool_allowed("docs", "", &wildcard));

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

        // 合法 32 字符边界（含字母、数字、'-'、'_'）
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
    fn mcp_acl_helpers_reject_bare_mcp_tools_and_malformed_patterns() {
        let too_long_server = "a".repeat(33);
        let too_long_rule = format!("mcp:{too_long_server}:*");
        for invalid in [
            tools(&[]),
            tools(&["web_search", "music_control"]),
            tools(&["mcp_tools"]),
            tools(&["mcp:"]),
            tools(&["mcp:docs"]),
            tools(&["mcp:docs:"]),
            tools(&["mcp::*"]),
            tools(&["mcp::search"]),
            tools(&["mcp:*"]),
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

        let mixed = tools(&[
            "mcp_tools",
            "mcp:docs:",
            "mcp:*:*",
            "mcp:bad name:tool",
            "mcp:ops:status",
        ]);
        assert!(has_any_mcp_permission(&mixed));
        assert!(!is_mcp_server_visible("docs", &mixed));
        assert!(is_mcp_server_visible("ops", &mixed));
        assert!(is_mcp_tool_allowed("ops", "status", &mixed));
        assert!(!is_mcp_tool_allowed("ops", "restart", &mixed));
    }

    #[test]
    fn memory_acl_helpers_distinguish_base_access_and_identity_binding() {
        let wildcard = tools(&["*"]);
        assert!(is_memory_allowed(&wildcard));
        assert!(can_bind_memory_identity(&wildcard));

        let base = tools(&["memory"]);
        assert!(is_memory_allowed(&base));
        assert!(!can_bind_memory_identity(&base));

        let bind = tools(&["memory:bind"]);
        assert!(is_memory_allowed(&bind));
        assert!(can_bind_memory_identity(&bind));

        let mixed = tools(&["web_search", "memory:bind"]);
        assert!(is_memory_allowed(&mixed));
        assert!(can_bind_memory_identity(&mixed));

        for denied in [
            tools(&[]),
            tools(&["web_search", "schedule"]),
            tools(&["memory:"]),
            tools(&["memory:*"]),
            tools(&["memory:read"]),
            tools(&["memory:bind:extra"]),
            tools(&["memory_bind"]),
        ] {
            assert!(
                !is_memory_allowed(&denied),
                "unexpected memory allow for {denied:?}"
            );
            assert!(
                !can_bind_memory_identity(&denied),
                "unexpected memory:bind allow for {denied:?}"
            );
        }
    }

    #[test]
    fn schedule_acl_helpers_distinguish_base_access_and_tts() {
        let wildcard = tools(&["*"]);
        assert!(is_schedule_allowed(&wildcard));
        assert!(can_schedule_tts(&wildcard));

        let base = tools(&["schedule"]);
        assert!(is_schedule_allowed(&base));
        assert!(!can_schedule_tts(&base));

        let tts = tools(&["schedule:tts"]);
        assert!(is_schedule_allowed(&tts));
        assert!(can_schedule_tts(&tts));

        let mixed = tools(&["poke_client", "schedule:tts"]);
        assert!(is_schedule_allowed(&mixed));
        assert!(can_schedule_tts(&mixed));

        for denied in [
            tools(&[]),
            tools(&["web_search", "memory"]),
            tools(&["schedule:"]),
            tools(&["schedule:*"]),
            tools(&["schedule:text"]),
            tools(&["schedule:tts:extra"]),
            tools(&["schedule_tts"]),
        ] {
            assert!(
                !is_schedule_allowed(&denied),
                "unexpected schedule allow for {denied:?}"
            );
            assert!(
                !can_schedule_tts(&denied),
                "unexpected schedule:tts allow for {denied:?}"
            );
        }
    }

    #[test]
    fn has_admin_override_checks_matching_can_target_admins_or_wildcard_rules() {
        let gate = PermissionGate::new(AclConfig {
            rules: vec![
                AclRule {
                    server_group_ids: vec![8],
                    channel_group_ids: Vec::new(),
                    allowed_tools: tools(&["memory", "schedule:tts"]),
                    can_target_admins: false,
                },
                AclRule {
                    server_group_ids: vec![6],
                    channel_group_ids: Vec::new(),
                    allowed_tools: tools(&["kick_client"]),
                    can_target_admins: true,
                },
                AclRule {
                    server_group_ids: vec![7],
                    channel_group_ids: Vec::new(),
                    allowed_tools: tools(&["*"]),
                    can_target_admins: false,
                },
                AclRule {
                    server_group_ids: vec![9],
                    channel_group_ids: vec![42],
                    allowed_tools: tools(&["*"]),
                    can_target_admins: false,
                },
                AclRule {
                    server_group_ids: Vec::new(),
                    channel_group_ids: vec![99],
                    allowed_tools: Vec::new(),
                    can_target_admins: true,
                },
            ],
            acl: AclSettings::default(),
        });

        // 普通组无管理员覆盖
        assert!(!gate.has_admin_override(&[8], 0));
        // 未命中任何规则无管理员覆盖
        assert!(!gate.has_admin_override(&[100], 0));
        // 命中 can_target_admins == true
        assert!(gate.has_admin_override(&[6], 0));
        // 命中 allowed_tools 含 "*"（即使 can_target_admins == false）
        assert!(gate.has_admin_override(&[7], 0));
        // 多组并集命中其一
        assert!(gate.has_admin_override(&[8, 7], 0));
        // 服务器组 + 频道组联合规则需同时匹配
        assert!(!gate.has_admin_override(&[9], 0));
        assert!(!gate.has_admin_override(&[8], 42));
        assert!(gate.has_admin_override(&[9], 42));
        // 仅频道组规则命中 can_target_admins == true
        assert!(gate.has_admin_override(&[], 99));

        // 空规则表默认拒绝
        let empty_gate = PermissionGate::new(AclConfig::default());
        assert!(!empty_gate.has_admin_override(&[6], 99));
    }
}
