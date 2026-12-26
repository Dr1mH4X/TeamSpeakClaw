use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::mcp::{McpManager, McpServerState, McpToolInfo};
use crate::permission::{is_mcp_server_visible, is_mcp_tool_allowed};
use crate::tools::{
    truncate_chars, truncate_with_suffix, LoadedMcpTool, Tool, TurnToolState,
    UnifiedExecutionContext,
};

const MAX_SERVER_DESCRIPTION_CHARS: usize = 160;
const MAX_SERVER_ERROR_CHARS: usize = 200;

/// 常驻 MCP 目录与按需加载入口工具（`mcp_tools`）。
pub struct McpTools {
    mcp: Option<Arc<McpManager>>,
}

impl McpTools {
    pub fn new(mcp: Option<Arc<McpManager>>) -> Self {
        Self { mcp }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum McpToolsAction {
    List,
    Load,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct McpToolsArgs {
    action: McpToolsAction,
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    tools: Option<Vec<String>>,
}

#[async_trait]
impl Tool for McpTools {
    fn name(&self) -> &'static str {
        "mcp_tools"
    }

    fn should_register(&self) -> bool {
        self.mcp.as_ref().is_some_and(|m| m.has_enabled_servers())
    }

    fn description(&self) -> &'static str {
        "Discover and load authorized external MCP tools for this turn. Call action='list' to browse tools and server status, then action='load' with public tool names before calling them."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "load"],
                    "description": "'list' browses authorized tools and server status; 'load' enables tools for this turn."
                },
                "server": {
                    "type": "string",
                    "description": "Exact MCP server name filter for 'list'."
                },
                "query": {
                    "type": "string",
                    "description": "Case-insensitive substring filter for 'list'."
                },
                "tools": {
                    "type": "array",
                    "minItems": 1,
                    "items": { "type": "string" },
                    "description": "Non-empty public tool names from 'list' (required for 'load')."
                }
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, _args: Value, _ctx: &UnifiedExecutionContext) -> Result<Value> {
        anyhow::bail!("Tool 'mcp_tools' requires a turn tool session and cannot execute standalone")
    }
}

/// 在回合作用域内执行 `mcp_tools` 的 `list` 与 `load` 动作，强制实施 ACL 过滤与原子加载校验。
pub(crate) fn execute_in_turn(
    mcp: &McpManager,
    args: &Value,
    allowed_tools: &[String],
    state: &TurnToolState,
) -> Result<Value> {
    let parsed: McpToolsArgs = serde_json::from_value(args.clone()).map_err(|err| {
        anyhow::anyhow!(
            "Invalid arguments for 'mcp_tools': {err}. Expected action='list' (optional server/query) or action='load' (non-empty tools array)."
        )
    })?;

    match parsed.action {
        McpToolsAction::List => {
            if parsed.tools.is_some() {
                anyhow::bail!("Parameter 'tools' is only valid for action='load'");
            }
            Ok(execute_list(
                mcp,
                parsed.server.as_deref(),
                parsed.query.as_deref(),
                allowed_tools,
                state,
            ))
        }
        McpToolsAction::Load => {
            if parsed.server.is_some() || parsed.query.is_some() {
                anyhow::bail!("Parameters 'server' and 'query' are only valid for action='list'");
            }
            let tools = parsed.tools.ok_or_else(|| {
                anyhow::anyhow!(
                    "Missing required parameter 'tools' for action='load'. Provide a non-empty array of public MCP tool names from action='list'."
                )
            })?;
            execute_load(mcp, &tools, allowed_tools, state)
        }
    }
}

fn execute_list(
    mcp: &McpManager,
    server: Option<&str>,
    query: Option<&str>,
    allowed_tools: &[String],
    state: &TurnToolState,
) -> Value {
    let server_filter = server.map(str::trim).filter(|s| !s.is_empty());
    let query_filter = query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_lowercase);

    let authorized_tools: Vec<McpToolInfo> = mcp
        .list_tools()
        .into_iter()
        .filter(|t| is_mcp_tool_allowed(&t.server_name, &t.raw_name, allowed_tools))
        .collect();

    let mut authorized_per_server: BTreeMap<&str, usize> = BTreeMap::new();
    for tool in &authorized_tools {
        *authorized_per_server
            .entry(tool.server_name.as_str())
            .or_insert(0) += 1;
    }

    let servers: Vec<Value> = mcp
        .server_statuses()
        .into_iter()
        .filter(|status| is_mcp_server_visible(&status.name, allowed_tools))
        .filter(|status| server_filter.is_none_or(|f| status.name == f))
        .map(|status| {
            let visible_tool_count = if status.state == McpServerState::Connected {
                authorized_per_server
                    .get(status.name.as_str())
                    .copied()
                    .unwrap_or(0)
            } else {
                0
            };
            let mut entry = json!({
                "name": status.name,
                "transport": status.transport.as_str(),
                "state": status.state.as_str(),
                "tools": visible_tool_count,
            });
            let description = status
                .description
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !description.is_empty() {
                entry["description"] = json!(truncate_with_suffix(
                    &description,
                    MAX_SERVER_DESCRIPTION_CHARS,
                    ""
                ));
            }
            if let Some(err) = status.last_error.as_deref().filter(|s| !s.is_empty()) {
                entry["error"] = json!(truncate_chars(err, MAX_SERVER_ERROR_CHARS));
            }
            entry
        })
        .collect();

    let catalog: Vec<String> = authorized_tools
        .iter()
        .filter(|t| server_filter.is_none_or(|f| t.server_name == f))
        .filter(|t| {
            query_filter.as_deref().is_none_or(|q| {
                t.public_name.to_lowercase().contains(q)
                    || t.raw_name.to_lowercase().contains(q)
                    || t.server_name.to_lowercase().contains(q)
                    || t.description.to_lowercase().contains(q)
            })
        })
        .map(|t| {
            let summary = t.catalog_summary();
            if summary.is_empty() {
                format!("{} [{}]", t.public_name, t.server_name)
            } else {
                format!("{} [{}]: {}", t.public_name, t.server_name, summary)
            }
        })
        .collect();

    json!({
        "servers": servers,
        "tools": catalog,
        "loaded": state.loaded_mcp_tool_names(),
    })
}

fn execute_load(
    mcp: &McpManager,
    tools: &[String],
    allowed_tools: &[String],
    state: &TurnToolState,
) -> Result<Value> {
    if tools.is_empty() {
        anyhow::bail!(
            "Parameter 'tools' must contain at least one public MCP tool name from action='list'"
        );
    }

    let mut validated: BTreeMap<String, LoadedMcpTool> = BTreeMap::new();
    for name in tools {
        let Some(info) = mcp.get_tool(name) else {
            anyhow::bail!(
                "MCP tool '{name}' is not available or not authorized. Call mcp_tools with {{\"action\":\"list\"}} to see available tools."
            );
        };
        if !is_mcp_tool_allowed(&info.server_name, &info.raw_name, allowed_tools) {
            anyhow::bail!(
                "MCP tool '{name}' is not available or not authorized. Call mcp_tools with {{\"action\":\"list\"}} to see available tools."
            );
        }
        validated
            .entry(info.public_name.clone())
            .or_insert_with(|| LoadedMcpTool {
                public_name: info.public_name,
                server_name: info.server_name,
                raw_name: info.raw_name,
            });
    }

    let canonical: Vec<LoadedMcpTool> = validated.into_values().collect();
    let loaded = state.load_mcp_tools(&canonical);
    Ok(json!({
        "ok": true,
        "loaded": loaded.newly_loaded,
        "already_loaded": loaded.already_loaded,
        "active_tools": loaded.active,
    }))
}
