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
}
