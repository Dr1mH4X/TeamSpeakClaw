pub mod communication;
pub mod information;
pub mod mcp;
pub mod memory;
pub mod moderation;
pub mod music;
pub mod schedule;
pub mod voice_audio;
pub mod voice_replay;
pub mod web_fetch;
pub mod web_search;

mod http;

use crate::adapter::headless::{convert_server_groups, TsAdapter};
use crate::adapter::im::ConnectorRegistry;
use crate::config::im::ConnectorPlatform;
pub use crate::config::im::ImCallerOrigin;
use crate::config::AppConfig;
use crate::config::MusicBackendConfig;
use crate::llm::ToolCall;
use crate::mcp::{McpCallError, McpManager};
use crate::memory::MemoryStore;
use crate::permission::{
    has_any_mcp_permission, is_mcp_tool_allowed, is_memory_allowed, is_schedule_allowed,
    CallerIdentity, PermissionGate,
};
use crate::schedule::ScheduleStore;
use anyhow::Result;
use async_trait::async_trait;
use dashmap::DashMap;
use serde_json::Value;
use std::sync::{Arc, Mutex, PoisonError};
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

pub use voice_audio::VoiceAudioHandles;

/// 工具返回给模型的统一 UTF-8 字符预算上限。
const MAX_TOOL_OUTPUT_CHARS: usize = 20_000;
const TOOL_OUTPUT_TRUNCATION_NOTICE: &str = "\n\n[Output truncated to 20000 chars. Narrow the query or lower limit/max_items to inspect specific items.]";

pub(crate) fn required_u32(args: &Value, name: &str) -> Result<u32> {
    let value = args
        .get(name)
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("Parameter '{}' must be a non-negative integer", name))?;
    u32::try_from(value)
        .map_err(|_| anyhow::anyhow!("Parameter '{}' exceeds the supported range", name))
}

pub(crate) fn is_tool_allowed(name: &str, allowed_tools: &[String]) -> bool {
    match name {
        "mcp_tools" => has_any_mcp_permission(allowed_tools),
        "memory" => is_memory_allowed(allowed_tools),
        "schedule" => is_schedule_allowed(allowed_tools),
        _ => allowed_tools.iter().any(|allowed| allowed == name),
    }
}

/// 按 UTF-8 字符边界截断文本；超过 `max_chars` 时取前 `max_chars` 个字符并追加省略号。
pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut truncated = text.chars().take(max_chars).collect::<String>();
    truncated.push('…');
    truncated
}

/// 将文本截断到 `max_chars` 以内，超限时按 UTF-8 字符边界保留前缀并追加 `suffix`。
pub(crate) fn truncate_with_suffix(text: &str, max_chars: usize, suffix: &str) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let suffix_chars = suffix.chars().count();
    if max_chars <= suffix_chars + 1 {
        return truncate_chars(text, max_chars.saturating_sub(1));
    }
    let head_cap = max_chars - suffix_chars - 1;
    format!("{}{}", truncate_chars(text, head_cap), suffix)
}

/// 统一上下文中取 TS 适配器（跨平台 IM 分支共用）
pub(crate) fn unified_ts_adapter(ctx: &UnifiedExecutionContext) -> Result<Arc<TsAdapter>> {
    ctx.ts_adapter
        .clone()
        .ok_or_else(|| anyhow::anyhow!("TeamSpeak adapter not available"))
}

/// 按 clid 在 TS 在线列表中解析目标客户端及其服务器组（跨平台 IM 分支共用）
pub(crate) async fn resolve_ts_client(
    ctx: &UnifiedExecutionContext,
    clid: u32,
) -> Result<(tsclient_rs::ClientInfo, Vec<u32>)> {
    let ts_adapter = unified_ts_adapter(ctx)?;
    let clients = ts_adapter.list_clients().await?;
    let client = clients
        .into_iter()
        .find(|c| u32::try_from(c.id).ok() == Some(clid))
        .ok_or_else(|| anyhow::anyhow!("Client {} is not online or does not exist", clid))?;
    let groups = convert_server_groups(client.server_groups.as_deref());
    Ok((client, groups))
}

// ─────────────────────────────────────────────
// 平台类型枚举
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    TeamSpeak,
    Im(ConnectorPlatform),
}

// ─────────────────────────────────────────────
// 统一执行上下文
// ─────────────────────────────────────────────

pub struct UnifiedExecutionContext {
    pub platform: Platform,
    pub ts_adapter: Option<Arc<TsAdapter>>,
    pub connectors: Option<Arc<ConnectorRegistry>>,
    pub caller_id: u32,
    pub caller_uid: String,
    pub caller_name: String,
    pub caller_groups: Vec<u32>,
    pub caller_channel_group_id: u32,
    pub caller_im_role: Option<String>,
    pub reply_target_mode: u8,
    pub im_origin: Option<ImCallerOrigin>,
    pub gate: Arc<PermissionGate>,
    pub config: Arc<AppConfig>,
}

/// TeamSpeak 调用者信息
pub struct TsCaller {
    pub adapter: Arc<TsAdapter>,
    pub caller_id: u32,
    pub caller_uid: String,
    pub caller_name: String,
    pub caller_groups: Vec<u32>,
    pub caller_channel_group_id: u32,
    pub reply_target_mode: u8,
    pub connectors: Option<Arc<ConnectorRegistry>>,
}

/// 外部 IM 连接器调用者信息
pub struct ImCaller {
    pub connectors: Arc<ConnectorRegistry>,
    pub origin: ImCallerOrigin,
    pub caller_name: String,
    pub caller_role: Option<String>,
    pub ts_adapter: Option<Arc<TsAdapter>>,
}

impl UnifiedExecutionContext {
    pub fn for_ts(caller: TsCaller, gate: Arc<PermissionGate>, config: Arc<AppConfig>) -> Self {
        Self {
            platform: Platform::TeamSpeak,
            ts_adapter: Some(caller.adapter),
            connectors: caller.connectors,
            caller_id: caller.caller_id,
            caller_uid: caller.caller_uid,
            caller_name: caller.caller_name,
            caller_groups: caller.caller_groups,
            caller_channel_group_id: caller.caller_channel_group_id,
            caller_im_role: None,
            reply_target_mode: caller.reply_target_mode,
            im_origin: None,
            gate,
            config,
        }
    }

    pub fn for_im(caller: ImCaller, gate: Arc<PermissionGate>, config: Arc<AppConfig>) -> Self {
        Self {
            platform: Platform::Im(caller.origin.platform),
            ts_adapter: caller.ts_adapter,
            connectors: Some(caller.connectors),
            caller_id: 0,
            caller_uid: String::new(),
            caller_name: caller.caller_name,
            caller_groups: Vec::new(),
            caller_channel_group_id: 0,
            caller_im_role: caller.caller_role,
            reply_target_mode: 0,
            im_origin: Some(caller.origin),
            gate,
            config,
        }
    }

    /// 构造供 `PermissionGate` 评估使用的统一调用者身份。
    pub fn caller_identity(&self) -> CallerIdentity<'_> {
        match self.platform {
            Platform::TeamSpeak => CallerIdentity::TeamSpeak {
                uid: &self.caller_uid,
                server_groups: &self.caller_groups,
                channel_group_id: self.caller_channel_group_id,
            },
            Platform::Im(_) => CallerIdentity::Im {
                role: self.caller_im_role.as_deref(),
            },
        }
    }
}

// ─────────────────────────────────────────────
// ToolContext：工具构造依赖的统一来源
// ─────────────────────────────────────────────

pub struct ToolContext {
    pub config: Arc<AppConfig>,
    pub voice_audio: VoiceAudioHandles,
    pub mcp: Option<Arc<McpManager>>,
    pub memory: Option<Arc<MemoryStore>>,
    pub schedule: Option<Arc<ScheduleStore>>,
}

impl ToolContext {
    pub fn music_backend_config(&self) -> Option<&MusicBackendConfig> {
        self.config.music_backend.as_ref()
    }
}

/// Tool 工厂函数类型
pub type ToolFactory = fn(&ToolContext) -> Box<dyn Tool>;

// ─────────────────────────────────────────────
// Tool trait
// ─────────────────────────────────────────────

#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn parameters(&self) -> Value;

    async fn execute(&self, args: Value, ctx: &UnifiedExecutionContext) -> Result<Value>;

    /// 是否应该注册此工具，默认 true。覆盖返回 false 可阻止注册。
    fn should_register(&self) -> bool {
        true
    }
}

// ─────────────────────────────────────────────
// TurnToolState & ToolRegistry
// ─────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoadedMcpTool {
    pub(crate) public_name: String,
    pub(crate) server_name: String,
    pub(crate) raw_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LoadedTurnTool {
    Music(music::MusicModule),
    Mcp(LoadedMcpTool),
}

struct LoadedMusicModules {
    newly_loaded: Vec<music::MusicModule>,
    already_loaded: Vec<music::MusicModule>,
    active: Vec<music::MusicModule>,
}

pub(crate) struct LoadedMcpTools {
    pub(crate) newly_loaded: Vec<String>,
    pub(crate) already_loaded: Vec<String>,
    pub(crate) active: Vec<String>,
}

/// 单回合内按需加载的子工具状态；随回合执行器结束自动释放，不跨回合残留。
#[derive(Default)]
pub struct TurnToolState {
    loaded_tools: Mutex<Vec<LoadedTurnTool>>,
}

impl TurnToolState {
    fn load_music_modules(&self, requested: &[music::MusicModule]) -> LoadedMusicModules {
        let mut loaded = self
            .loaded_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut newly_loaded = Vec::new();
        let mut already_loaded = Vec::new();
        for &module in requested {
            if loaded
                .iter()
                .any(|entry| matches!(entry, LoadedTurnTool::Music(m) if *m == module))
            {
                already_loaded.push(module);
            } else {
                loaded.push(LoadedTurnTool::Music(module));
                newly_loaded.push(module);
            }
        }
        let active = loaded
            .iter()
            .filter_map(|entry| match entry {
                LoadedTurnTool::Music(m) => Some(*m),
                LoadedTurnTool::Mcp(_) => None,
            })
            .collect();
        LoadedMusicModules {
            newly_loaded,
            already_loaded,
            active,
        }
    }

    fn is_music_module_loaded(&self, module: music::MusicModule) -> bool {
        self.loaded_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|entry| matches!(entry, LoadedTurnTool::Music(m) if *m == module))
    }

    #[cfg(test)]
    fn loaded_music_modules(&self) -> Vec<music::MusicModule> {
        self.loaded_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(|entry| match entry {
                LoadedTurnTool::Music(m) => Some(*m),
                LoadedTurnTool::Mcp(_) => None,
            })
            .collect()
    }

    pub(crate) fn load_mcp_tools(&self, requested: &[LoadedMcpTool]) -> LoadedMcpTools {
        let mut loaded = self
            .loaded_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut newly_loaded = Vec::new();
        let mut already_loaded = Vec::new();
        for tool in requested {
            if loaded
                .iter()
                .any(|entry| matches!(entry, LoadedTurnTool::Mcp(m) if m.public_name == tool.public_name))
            {
                already_loaded.push(tool.public_name.clone());
            } else {
                loaded.push(LoadedTurnTool::Mcp(tool.clone()));
                newly_loaded.push(tool.public_name.clone());
            }
        }
        let active = loaded
            .iter()
            .filter_map(|entry| match entry {
                LoadedTurnTool::Mcp(m) => Some(m.public_name.clone()),
                LoadedTurnTool::Music(_) => None,
            })
            .collect();
        LoadedMcpTools {
            newly_loaded,
            already_loaded,
            active,
        }
    }

    fn get_loaded_mcp_tool(&self, public_name: &str) -> Option<LoadedMcpTool> {
        self.loaded_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find_map(|entry| match entry {
                LoadedTurnTool::Mcp(m) if m.public_name == public_name => Some(m.clone()),
                _ => None,
            })
    }

    pub(crate) fn loaded_mcp_tool_names(&self) -> Vec<String> {
        self.loaded_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(|entry| match entry {
                LoadedTurnTool::Mcp(m) => Some(m.public_name.clone()),
                LoadedTurnTool::Music(_) => None,
            })
            .collect()
    }

    fn loaded_tools_snapshot(&self) -> Vec<LoadedTurnTool> {
        self.loaded_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[derive(Default)]
pub struct ToolRegistry {
    tools: DashMap<String, Box<dyn Tool>>,
    mcp: Option<Arc<McpManager>>,
}

impl ToolRegistry {
    pub fn with_defaults(
        config: Arc<AppConfig>,
        voice_audio: VoiceAudioHandles,
        mcp: Option<Arc<McpManager>>,
        memory: Option<Arc<MemoryStore>>,
        schedule: Option<Arc<ScheduleStore>>,
    ) -> Self {
        let ctx = ToolContext {
            config,
            voice_audio,
            mcp: mcp.clone(),
            memory,
            schedule,
        };
        let reg = Self {
            tools: DashMap::new(),
            mcp,
        };
        for (_, factory) in DEFAULT_TOOLS.iter() {
            reg.register(factory(&ctx));
        }
        info!("Tools registered: {:?}", reg.list_tools());
        reg
    }

    pub fn register(&self, tool: Box<dyn Tool>) {
        if !tool.should_register() {
            info!("Tool '{}' disabled, skipping", tool.name());
            return;
        }
        self.tools.insert(tool.name().to_string(), tool);
    }

    pub fn get(&self, name: &str) -> Option<impl std::ops::Deref<Target = Box<dyn Tool>> + '_> {
        self.tools.get(name)
    }

    pub fn list_tools(&self) -> Vec<String> {
        let mut tools: Vec<_> = self.tools.iter().map(|tool| tool.key().clone()).collect();
        tools.sort_unstable();
        tools
    }

    /// 单次无回合状态的便捷执行入口（供测试使用）。
    #[cfg(test)]
    pub async fn execute_tool(
        &self,
        call: &ToolCall,
        ctx: UnifiedExecutionContext,
        allowed_tools: &[String],
    ) -> String {
        self.execute_tool_in_turn(
            call,
            ctx,
            allowed_tools,
            &TurnToolState::default(),
            &CancellationToken::new(),
        )
        .await
    }

    /// 回合内工具执行入口：维护本回合按需加载的进阶音乐子工具与外部 MCP 工具，并实施 ACL、取消传播与输出字符预算门禁。
    pub async fn execute_tool_in_turn(
        &self,
        call: &ToolCall,
        ctx: UnifiedExecutionContext,
        allowed_tools: &[String],
        state: &TurnToolState,
        cancel: &CancellationToken,
    ) -> String {
        if let Some(module) = music::MusicModule::from_tool_name(&call.name) {
            if !is_tool_allowed("music_control", allowed_tools) {
                warn!(
                    tool = %call.name,
                    platform = ?ctx.platform,
                    "Music subtool execution denied by ACL"
                );
                return "Tool execution denied".to_string();
            }
            if !self.tools.contains_key("music_control")
                || !music::is_tsbot_backend(ctx.config.music_backend.as_ref())
            {
                warn!(tool = %call.name, platform = ?ctx.platform, "Tool not found");
                return "Tool not found".to_string();
            }
            if !state.is_music_module_loaded(module) {
                warn!(
                    tool = %call.name,
                    platform = ?ctx.platform,
                    "Music subtool called before load_modules"
                );
                return format!(
                    "Tool '{}' is not loaded in this turn. Call music_control with {{\"action\":\"load_modules\",\"modules\":[\"{}\"]}} first.",
                    call.name, call.name
                );
            }
            let outcome = module.execute(call.arguments.clone(), &ctx).await;
            return finish_tool_result(&call.name, ctx.platform, &ctx.caller_name, outcome);
        }

        if call.name.starts_with("mcp__") {
            return self
                .execute_mcp_tool_in_turn(call, &ctx, allowed_tools, state, cancel)
                .await;
        }

        if !is_tool_allowed(&call.name, allowed_tools) {
            warn!(tool = %call.name, platform = ?ctx.platform, "Tool execution denied by ACL");
            return "Tool execution denied".to_string();
        }

        if call.name == "mcp_tools" {
            if !self.tools.contains_key("mcp_tools") {
                warn!(tool = %call.name, platform = ?ctx.platform, "Tool not found");
                return "Tool not found".to_string();
            }
            let Some(mcp) = self.mcp.as_ref().filter(|m| m.has_enabled_servers()) else {
                warn!(tool = %call.name, platform = ?ctx.platform, "Tool not found");
                return "Tool not found".to_string();
            };
            let outcome = mcp::execute_in_turn(mcp, &call.arguments, allowed_tools, state);
            return finish_tool_result(&call.name, ctx.platform, &ctx.caller_name, outcome);
        }

        if call.name == "music_control"
            && call.arguments.get("action").and_then(Value::as_str)
                == Some(music::LOAD_MODULES_ACTION)
            && self.tools.contains_key("music_control")
            && music::is_tsbot_backend(ctx.config.music_backend.as_ref())
        {
            return match music::parse_load_modules_args(&call.arguments) {
                Ok(requested) => {
                    let result = state.load_music_modules(&requested);
                    let loaded_names: Vec<&str> =
                        result.newly_loaded.iter().map(|m| m.tool_name()).collect();
                    let already_names: Vec<&str> = result
                        .already_loaded
                        .iter()
                        .map(|m| m.tool_name())
                        .collect();
                    let active_names: Vec<&str> =
                        result.active.iter().map(|m| m.tool_name()).collect();
                    info!(
                        tool = "music_control",
                        action = "load_modules",
                        platform = ?ctx.platform,
                        caller = %ctx.caller_name,
                        loaded = ?loaded_names,
                        "Music modules loaded for turn"
                    );
                    format_tool_value(
                        serde_json::json!({
                            "ok": true,
                            "loaded": loaded_names,
                            "already_loaded": already_names,
                            "active_modules": active_names,
                        }),
                        MAX_TOOL_OUTPUT_CHARS,
                    )
                }
                Err(e) => {
                    error!(tool = %call.name, platform = ?ctx.platform, error = %e, "Tool failed");
                    format_tool_error(&e, MAX_TOOL_OUTPUT_CHARS)
                }
            };
        }

        if let Some(tool) = self.get(&call.name) {
            let outcome = tool.execute(call.arguments.clone(), &ctx).await;
            finish_tool_result(&call.name, ctx.platform, &ctx.caller_name, outcome)
        } else {
            warn!(tool = %call.name, platform = ?ctx.platform, "Tool not found");
            "Tool not found".to_string()
        }
    }

    async fn execute_mcp_tool_in_turn(
        &self,
        call: &ToolCall,
        ctx: &UnifiedExecutionContext,
        allowed_tools: &[String],
        state: &TurnToolState,
        cancel: &CancellationToken,
    ) -> String {
        if let Some(loaded) = state.get_loaded_mcp_tool(&call.name) {
            if !is_mcp_tool_allowed(&loaded.server_name, &loaded.raw_name, allowed_tools) {
                warn!(
                    tool = %call.name,
                    platform = ?ctx.platform,
                    "MCP tool execution denied by ACL"
                );
                return "Tool execution denied".to_string();
            }
            let Some(mcp) = self.mcp.as_ref().filter(|m| m.has_enabled_servers()) else {
                warn!(tool = %call.name, platform = ?ctx.platform, "Tool not found");
                return "Tool not found".to_string();
            };
            if let Some(current) = mcp.get_tool(&call.name) {
                if !is_mcp_tool_allowed(&current.server_name, &current.raw_name, allowed_tools) {
                    warn!(
                        tool = %call.name,
                        platform = ?ctx.platform,
                        "MCP tool execution denied by ACL after catalog update"
                    );
                    return "Tool execution denied".to_string();
                }
            }
            return match mcp
                .call_tool(&call.name, call.arguments.clone(), cancel)
                .await
            {
                Ok(output) => finish_tool_result(
                    &call.name,
                    ctx.platform,
                    &ctx.caller_name,
                    Ok(output.into_untrusted_envelope()),
                ),
                Err(McpCallError::Cancelled { .. }) => {
                    info!(
                        tool = %call.name,
                        platform = ?ctx.platform,
                        caller = %ctx.caller_name,
                        "MCP tool execution cancelled"
                    );
                    "Tool execution cancelled".to_string()
                }
                Err(err) => {
                    finish_tool_result(&call.name, ctx.platform, &ctx.caller_name, Err(err.into()))
                }
            };
        }

        let Some(mcp) = self.mcp.as_ref().filter(|m| m.has_enabled_servers()) else {
            warn!(tool = %call.name, platform = ?ctx.platform, "Tool not found");
            return "Tool not found".to_string();
        };
        if let Some(info) = mcp.get_tool(&call.name) {
            if !is_mcp_tool_allowed(&info.server_name, &info.raw_name, allowed_tools) {
                warn!(
                    tool = %call.name,
                    platform = ?ctx.platform,
                    "MCP tool execution denied by ACL"
                );
                return "Tool execution denied".to_string();
            }
            warn!(
                tool = %call.name,
                platform = ?ctx.platform,
                "MCP tool called before mcp_tools load"
            );
            format!(
                "Tool '{}' is not loaded in this turn. Call mcp_tools with {{\"action\":\"load\",\"tools\":[\"{}\"]}} first.",
                call.name, call.name
            )
        } else if !has_any_mcp_permission(allowed_tools) {
            warn!(
                tool = %call.name,
                platform = ?ctx.platform,
                "MCP tool execution denied by ACL"
            );
            "Tool execution denied".to_string()
        } else {
            warn!(
                tool = %call.name,
                platform = ?ctx.platform,
                "Unknown or unavailable MCP tool called before load"
            );
            format!(
                "Tool '{}' is not loaded or unavailable in this turn. Call mcp_tools with {{\"action\":\"list\"}} to see available tools.",
                call.name
            )
        }
    }

    pub fn to_tool_schemas(&self, allowed_tools: &[String]) -> Vec<Value> {
        let mut schemas: Vec<_> = self
            .tools
            .iter()
            .filter(|tool| is_tool_allowed(tool.key(), allowed_tools))
            .map(|tool| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": tool.name(),
                        "description": tool.description(),
                        "parameters": tool.parameters()
                    }
                })
            })
            .collect();
        schemas.sort_unstable_by(|left, right| {
            left["function"]["name"]
                .as_str()
                .cmp(&right["function"]["name"].as_str())
        });
        schemas
    }

    /// 导出当前回合步骤的有效工具 schema：常驻工具保持稳定前缀顺序，本回合按需加载的子工具按确定性顺序追加在末尾。
    pub fn to_tool_schemas_for_turn(
        &self,
        allowed_tools: &[String],
        state: &TurnToolState,
    ) -> Vec<Value> {
        let mut schemas = self.to_tool_schemas(allowed_tools);
        let music_ready = is_tool_allowed("music_control", allowed_tools)
            && self.tools.contains_key("music_control");
        for entry in state.loaded_tools_snapshot() {
            match entry {
                LoadedTurnTool::Music(module) => {
                    if music_ready {
                        schemas.push(module.schema());
                    }
                }
                LoadedTurnTool::Mcp(loaded) => {
                    if let Some(info) = self
                        .mcp
                        .as_ref()
                        .and_then(|mcp| mcp.get_tool(&loaded.public_name))
                    {
                        if info.server_name == loaded.server_name
                            && info.raw_name == loaded.raw_name
                            && is_mcp_tool_allowed(&info.server_name, &info.raw_name, allowed_tools)
                        {
                            schemas.push(info.to_openai_schema());
                        }
                    }
                }
            }
        }
        schemas
    }
}

fn finish_tool_result(
    tool_name: &str,
    platform: Platform,
    caller_name: &str,
    outcome: Result<Value>,
) -> String {
    match outcome {
        Ok(val) => {
            info!(
                tool = %tool_name,
                platform = ?platform,
                caller = %caller_name,
                "Tool executed"
            );
            format_tool_value(val, MAX_TOOL_OUTPUT_CHARS)
        }
        Err(e) => {
            error!(tool = %tool_name, platform = ?platform, error = %e, "Tool failed");
            format_tool_error(&e, MAX_TOOL_OUTPUT_CHARS)
        }
    }
}

fn format_tool_value(val: Value, max_chars: usize) -> String {
    let rendered = val.to_string();
    if rendered.chars().count() <= max_chars {
        return rendered;
    }
    if let Value::Object(obj) = val {
        if let Some(fitted) = fit_truncated_result_envelope(obj, max_chars) {
            return fitted;
        }
    }
    truncate_tool_text(&rendered, max_chars)
}

fn format_tool_error(err: &anyhow::Error, max_chars: usize) -> String {
    truncate_tool_text(&format!("Tool execution failed: {err}"), max_chars)
}

fn truncate_tool_text(text: &str, max_chars: usize) -> String {
    truncate_with_suffix(text, max_chars, TOOL_OUTPUT_TRUNCATION_NOTICE)
}

/// 对 `web_fetch` / `web_search` 与外部 MCP 工具的 `untrusted_external` JSON 信封，在超出总字符预算时优先收缩
/// `result` 字段，保持外层 JSON 合法：`web_fetch` 保留其显式声明的 `TRUNCATION_FOOTER`，
/// 其余信封剥离可能因二次截断而失真的来源条数尾注并改挂统一截断提示。
fn fit_truncated_result_envelope(
    mut obj: serde_json::Map<String, Value>,
    max_chars: usize,
) -> Option<String> {
    if obj.get("trust").and_then(Value::as_str) != Some("untrusted_external") {
        return None;
    }
    let was_truncated = obj.get("truncated")?.as_bool()?;
    let result = obj.get("result")?.as_str()?.to_string();
    obj.insert("truncated".to_string(), Value::Bool(true));

    let (body, suffix): (&str, &str) = if was_truncated {
        if let Some(head) = result.strip_suffix(web_fetch::TRUNCATION_FOOTER) {
            (head, web_fetch::TRUNCATION_FOOTER)
        } else {
            (
                web_search::render::strip_search_truncation_footer(&result),
                TOOL_OUTPUT_TRUNCATION_NOTICE,
            )
        }
    } else {
        (result.as_str(), TOOL_OUTPUT_TRUNCATION_NOTICE)
    };

    let body_chars: Vec<char> = body.chars().collect();
    let render_prefix = |obj: &mut serde_json::Map<String, Value>, count: usize| -> String {
        let mut candidate: String = body_chars[..count].iter().collect();
        if count < body_chars.len() && !candidate.ends_with('…') {
            candidate.push('…');
        }
        candidate.push_str(suffix);
        obj.insert("result".to_string(), Value::String(candidate));
        Value::Object(obj.clone()).to_string()
    };

    if render_prefix(&mut obj, 0).chars().count() > max_chars {
        return None;
    }

    let mut lo = 0usize;
    let mut hi = body_chars.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if render_prefix(&mut obj, mid).chars().count() <= max_chars {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    Some(render_prefix(&mut obj, lo))
}

// ─────────────────────────────────────────────
// 声明式工厂表：新增工具 = 加一行
// ─────────────────────────────────────────────

static DEFAULT_TOOLS: &[(&str, ToolFactory)] = &[
    ("poke_client", |_| {
        Box::new(communication::PokeClient) as Box<dyn Tool>
    }),
    ("send_message", |ctx| {
        Box::new(communication::SendMessage::new(&ctx.config.im_connectors)) as Box<dyn Tool>
    }),
    ("kick_client", |_| {
        Box::new(moderation::KickClient) as Box<dyn Tool>
    }),
    ("ban_client", |_| {
        Box::new(moderation::BanClient) as Box<dyn Tool>
    }),
    ("move_client", |_| {
        Box::new(moderation::MoveClient) as Box<dyn Tool>
    }),
    ("get_client_info", |_| {
        Box::new(information::GetClientInfo) as Box<dyn Tool>
    }),
    ("web_search", |ctx| {
        Box::new(web_search::WebSearch::new(ctx.config.web_search.provider)) as Box<dyn Tool>
    }),
    ("web_fetch", |_| {
        Box::new(web_fetch::WebFetch) as Box<dyn Tool>
    }),
    ("music_control", |ctx| {
        Box::new(music::MusicControl::new(ctx.music_backend_config())) as Box<dyn Tool>
    }),
    ("voice_replay", |ctx| {
        Box::new(voice_replay::VoiceReplay::new(
            ctx.config.clone(),
            ctx.voice_audio.clone(),
        )) as Box<dyn Tool>
    }),
    ("mcp_tools", |ctx| {
        Box::new(mcp::McpTools::new(ctx.mcp.clone())) as Box<dyn Tool>
    }),
    ("memory", |ctx| {
        Box::new(memory::MemoryTool::new(ctx.memory.clone())) as Box<dyn Tool>
    }),
    ("schedule", |ctx| {
        Box::new(schedule::ScheduleTool::new(
            ctx.schedule.clone(),
            &ctx.config.im_connectors,
            ctx.config.headless.tts.enabled,
        )) as Box<dyn Tool>
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AclConfig;
    use serde_json::json;

    struct TestTool(&'static str);

    #[async_trait]
    impl Tool for TestTool {
        fn name(&self) -> &'static str {
            self.0
        }

        fn description(&self) -> &'static str {
            "test"
        }

        fn parameters(&self) -> Value {
            json!({"type": "object"})
        }

        async fn execute(&self, _args: Value, _ctx: &UnifiedExecutionContext) -> Result<Value> {
            Ok(json!("ts"))
        }
    }

    fn all_tools_with_mcp() -> Vec<String> {
        let mut tools: Vec<String> = crate::permission::DEFAULT_REGULAR_TOOLS
            .iter()
            .chain(crate::permission::DEFAULT_RESTRICTED_TOOLS.iter())
            .map(|s| (*s).to_string())
            .collect();
        tools.push("mcp:*".to_string());
        tools
    }

    fn unified_context(platform: Platform) -> UnifiedExecutionContext {
        UnifiedExecutionContext {
            platform,
            ts_adapter: None,
            connectors: None,
            caller_id: 1,
            caller_uid: String::new(),
            caller_name: "test".to_string(),
            caller_groups: vec![],
            caller_channel_group_id: 0,
            caller_im_role: None,
            reply_target_mode: 2,
            im_origin: None,
            gate: Arc::new(PermissionGate::new(AclConfig::default())),
            config: Arc::new(AppConfig::default()),
        }
    }

    #[test]
    fn required_u32_rejects_overflow() {
        let args = json!({"id": u64::from(u32::MAX) + 1});
        assert!(required_u32(&args, "id").is_err());
    }

    #[test]
    fn tool_schemas_are_filtered_and_sorted() {
        let registry = ToolRegistry::default();
        registry.register(Box::new(TestTool("zeta")));
        registry.register(Box::new(TestTool("alpha")));

        let schemas = registry.to_tool_schemas(&["zeta".to_string(), "alpha".to_string()]);
        let names: Vec<_> = schemas
            .iter()
            .map(|schema| schema["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["alpha", "zeta"]);

        // Bare "*" does not grant tools
        assert!(registry.to_tool_schemas(&["*".to_string()]).is_empty());

        let schemas = registry.to_tool_schemas(&["zeta".to_string()]);
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0]["function"]["name"], "zeta");
        assert!(is_tool_allowed("zeta", &["zeta".to_string()]));
        assert!(!is_tool_allowed("alpha", &["zeta".to_string()]));
    }

    #[tokio::test]
    async fn tool_execution_receives_unified_context() {
        let tool = TestTool("test");

        let ts_ok = tool
            .execute(json!({}), &unified_context(Platform::TeamSpeak))
            .await
            .unwrap();
        assert_eq!(ts_ok, json!("ts"));

        let im_ok = tool
            .execute(
                json!({}),
                &unified_context(Platform::Im(ConnectorPlatform::Telegram)),
            )
            .await
            .unwrap();
        assert_eq!(im_ok, json!("ts"));
    }

    #[test]
    fn unified_ts_adapter_missing_is_error() {
        let ctx = unified_context(Platform::TeamSpeak);
        assert!(unified_ts_adapter(&ctx).is_err());
    }

    #[test]
    fn default_tools_match_factory_names_acl_and_bilingual_docs() {
        let ctx = ToolContext {
            config: Arc::new(AppConfig {
                music_backend: Some(MusicBackendConfig {
                    backend: "ts3audiobot".to_string(),
                    base_url: String::new(),
                    musicbot_name: "TS3AudioBot".to_string(),
                }),
                ..AppConfig::default()
            }),
            voice_audio: VoiceAudioHandles::default(),
            mcp: None,
            memory: None,
            schedule: None,
        };
        let acl_example = include_str!("../examples/config/acl.toml");
        let zh_config_doc = include_str!("../website/docs/configuration.md");
        let en_config_doc = include_str!(
            "../website/i18n/en/docusaurus-plugin-content-docs/current/configuration.md"
        );
        let zh_skill_table = zh_config_doc
            .split("### 可用技能名称")
            .nth(1)
            .and_then(|rest| rest.split("\n### ").next())
            .expect("website/docs/configuration.md missing '### 可用技能名称' section");
        let en_skill_table = en_config_doc
            .split("### Available Skill Names")
            .nth(1)
            .and_then(|rest| rest.split("\n### ").next())
            .expect("English configuration.md missing '### Available Skill Names' section");

        let mut seen = std::collections::BTreeSet::new();
        for (key, factory) in DEFAULT_TOOLS {
            assert!(
                seen.insert(*key),
                "duplicate tool key '{key}' in DEFAULT_TOOLS"
            );
            let tool = factory(&ctx);
            assert_eq!(
                *key,
                tool.name(),
                "DEFAULT_TOOLS key '{key}' must match Tool::name()"
            );
            assert!(
                !tool.description().trim().is_empty(),
                "Tool '{key}' must provide a non-empty description"
            );
            assert_eq!(
                tool.parameters().get("type").and_then(Value::as_str),
                Some("object"),
                "Tool '{key}' parameters schema root must have type=\"object\""
            );
            assert!(
                acl_example.contains(key),
                "examples/config/acl.toml must document tool '{key}'"
            );
            let table_cell = format!("| `{key}` |");
            assert!(
                zh_skill_table.contains(&table_cell),
                "website/docs/configuration.md '可用技能名称' table missing `{key}`"
            );
            assert!(
                en_skill_table.contains(&table_cell),
                "English configuration.md 'Available Skill Names' table missing `{key}`"
            );
        }
    }

    fn tsbot_context(base_url: &str) -> UnifiedExecutionContext {
        UnifiedExecutionContext {
            platform: Platform::TeamSpeak,
            ts_adapter: None,
            connectors: None,
            caller_id: 1,
            caller_uid: String::new(),
            caller_name: "tester".to_string(),
            caller_groups: vec![],
            caller_channel_group_id: 0,
            caller_im_role: None,
            reply_target_mode: 2,
            im_origin: None,
            gate: Arc::new(PermissionGate::new(AclConfig::default())),
            config: Arc::new(AppConfig {
                music_backend: Some(MusicBackendConfig {
                    backend: "tsbot_backend".to_string(),
                    base_url: base_url.to_string(),
                    musicbot_name: "TSBot".to_string(),
                }),
                ..AppConfig::default()
            }),
        }
    }

    fn registry_with_music_backend(backend: &str, base_url: &str) -> ToolRegistry {
        let config = Arc::new(AppConfig {
            music_backend: Some(MusicBackendConfig {
                backend: backend.to_string(),
                base_url: base_url.to_string(),
                musicbot_name: "TSBot".to_string(),
            }),
            ..AppConfig::default()
        });
        ToolRegistry::with_defaults(config, VoiceAudioHandles::default(), None, None, None)
    }

    #[tokio::test]
    async fn music_subtools_enforce_acl_backend_and_turn_load_order() {
        let registry = registry_with_music_backend("tsbot_backend", "http://127.0.0.1:1");
        let state = TurnToolState::default();
        let allow_music = vec!["music_control".to_string()];
        let cancel = CancellationToken::new();

        // 未加载前直接调用子工具被拒绝
        let before_load = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "c1".to_string(),
                    name: "music_queue".to_string(),
                    arguments: json!({"action": "queue_list"}),
                },
                tsbot_context("http://127.0.0.1:1"),
                &allow_music,
                &state,
                &cancel,
            )
            .await;
        assert!(
            before_load.contains("not loaded") && before_load.contains("load_modules"),
            "{before_load}"
        );

        // 无 music_control ACL 时，即便白名单写了子工具名，也同时拒绝加载与调用
        let no_music_acl = vec!["music_queue".to_string(), "web_search".to_string()];
        let denied_load = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "c2".to_string(),
                    name: "music_control".to_string(),
                    arguments: json!({"action": "load_modules", "modules": ["music_queue"]}),
                },
                tsbot_context("http://127.0.0.1:1"),
                &no_music_acl,
                &state,
                &cancel,
            )
            .await;
        assert_eq!(denied_load, "Tool execution denied");
        let denied_subtool = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "c3".to_string(),
                    name: "music_queue".to_string(),
                    arguments: json!({"action": "queue_list"}),
                },
                tsbot_context("http://127.0.0.1:1"),
                &no_music_acl,
                &state,
                &cancel,
            )
            .await;
        assert_eq!(denied_subtool, "Tool execution denied");

        // 正常按需加载后，子工具按确定性顺序追加在初始工具之后，保护既有前缀顺序
        let all_acl = all_tools_with_mcp();
        let base_names: Vec<String> = registry
            .to_tool_schemas(&all_acl)
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap().to_string())
            .collect();
        assert!(!base_names.contains(&"music_queue".to_string()));

        let load_res = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "c4".to_string(),
                    name: "music_control".to_string(),
                    arguments: json!({
                        "action": "load_modules",
                        "modules": ["music_extras", "music_queue", "music_extras"]
                    }),
                },
                tsbot_context("http://127.0.0.1:1"),
                &all_acl,
                &state,
                &cancel,
            )
            .await;
        let parsed: Value = serde_json::from_str(&load_res).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["loaded"], json!(["music_queue", "music_extras"]));

        let after_first_load: Vec<String> = registry
            .to_tool_schemas_for_turn(&all_acl, &state)
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(&after_first_load[..base_names.len()], base_names.as_slice());
        assert_eq!(
            &after_first_load[base_names.len()..],
            &["music_queue".to_string(), "music_extras".to_string()]
        );

        // 二次加载新模块仅追加到末尾，不破坏前一步已加载的顺序
        let second_load = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "c5".to_string(),
                    name: "music_control".to_string(),
                    arguments: json!({
                        "action": "load_modules",
                        "modules": ["music_sources", "music_queue"]
                    }),
                },
                tsbot_context("http://127.0.0.1:1"),
                &all_acl,
                &state,
                &cancel,
            )
            .await;
        let parsed: Value = serde_json::from_str(&second_load).unwrap();
        assert_eq!(parsed["loaded"], json!(["music_sources"]));
        assert_eq!(parsed["already_loaded"], json!(["music_queue"]));

        let after_second_load: Vec<String> = registry
            .to_tool_schemas_for_turn(&all_acl, &state)
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            &after_second_load[base_names.len()..],
            &[
                "music_queue".to_string(),
                "music_extras".to_string(),
                "music_sources".to_string(),
            ]
        );

        // 非 tsbot_backend（例如 ts3audiobot）禁止加载或调用子工具，且不污染 TurnToolState
        let legacy_reg = registry_with_music_backend("ts3audiobot", "");
        let legacy_state = TurnToolState::default();
        let make_legacy_ctx = || UnifiedExecutionContext {
            config: Arc::new(AppConfig {
                music_backend: Some(MusicBackendConfig {
                    backend: "ts3audiobot".to_string(),
                    base_url: String::new(),
                    musicbot_name: "TS3AudioBot".to_string(),
                }),
                ..AppConfig::default()
            }),
            ..unified_context(Platform::TeamSpeak)
        };
        let legacy_load = legacy_reg
            .execute_tool_in_turn(
                &ToolCall {
                    id: "c6a".to_string(),
                    name: "music_control".to_string(),
                    arguments: json!({"action": "load_modules", "modules": ["music_queue"]}),
                },
                make_legacy_ctx(),
                &allow_music,
                &legacy_state,
                &cancel,
            )
            .await;
        assert!(
            legacy_load.starts_with("Tool execution failed:"),
            "legacy backend must reject load_modules, got: {legacy_load}"
        );
        assert!(
            legacy_state.loaded_music_modules().is_empty(),
            "rejected load_modules on legacy backend must not mutate TurnToolState"
        );
        let legacy_schemas = legacy_reg.to_tool_schemas_for_turn(&allow_music, &legacy_state);
        assert_eq!(legacy_schemas.len(), 1);
        assert_eq!(legacy_schemas[0]["function"]["name"], "music_control");

        let legacy_sub = legacy_reg
            .execute_tool_in_turn(
                &ToolCall {
                    id: "c6".to_string(),
                    name: "music_queue".to_string(),
                    arguments: json!({"action": "queue_list"}),
                },
                make_legacy_ctx(),
                &allow_music,
                &legacy_state,
                &cancel,
            )
            .await;
        assert_eq!(legacy_sub, "Tool not found");
    }

    #[tokio::test]
    async fn unified_tool_output_truncation_handles_multibyte_json_errors_and_web_envelopes() {
        struct LargeOutputTool {
            name: &'static str,
            payload: Result<Value, String>,
        }

        #[async_trait]
        impl Tool for LargeOutputTool {
            fn name(&self) -> &'static str {
                self.name
            }
            fn description(&self) -> &'static str {
                "large output test tool"
            }
            fn parameters(&self) -> Value {
                json!({"type": "object"})
            }
            async fn execute(&self, _args: Value, _ctx: &UnifiedExecutionContext) -> Result<Value> {
                match &self.payload {
                    Ok(v) => Ok(v.clone()),
                    Err(msg) => Err(anyhow::anyhow!("{msg}")),
                }
            }
        }

        let registry = ToolRegistry::default();
        registry.register(Box::new(LargeOutputTool {
            name: "big_json",
            payload: Ok(json!({"lyrics": "歌词🎵".repeat(MAX_TOOL_OUTPUT_CHARS)})),
        }));
        registry.register(Box::new(LargeOutputTool {
            name: "big_err",
            payload: Err("错误💥".repeat(MAX_TOOL_OUTPUT_CHARS)),
        }));
        let fetch_footer =
            "\n\n(Content truncated. Fetch a more specific URL or section for the full text.)";
        registry.register(Box::new(LargeOutputTool {
            name: "web_like_truncated",
            payload: Ok(json!({
                "status": "ok",
                "trust": "untrusted_external",
                "url": "https://example.com/long",
                "http_status": 200,
                "truncated": true,
                "result": format!("Fetched https://example.com/long\n\n{}{}", "正文\n".repeat(12_000), fetch_footer),
            })),
        }));

        let allowed = vec![
            "big_json".to_string(),
            "big_err".to_string(),
            "web_like_truncated".to_string(),
        ];

        // 超长多字节 JSON 输出安全截断并附带缩小范围提示
        let json_out = registry
            .execute_tool(
                &ToolCall {
                    id: "1".to_string(),
                    name: "big_json".to_string(),
                    arguments: json!({}),
                },
                unified_context(Platform::TeamSpeak),
                &allowed,
            )
            .await;
        assert!(json_out.chars().count() <= MAX_TOOL_OUTPUT_CHARS);
        assert!(json_out.ends_with(TOOL_OUTPUT_TRUNCATION_NOTICE));
        assert!(json_out.contains("歌词"));

        // 超长错误字符串安全截断
        let err_out = registry
            .execute_tool(
                &ToolCall {
                    id: "2".to_string(),
                    name: "big_err".to_string(),
                    arguments: json!({}),
                },
                unified_context(Platform::TeamSpeak),
                &allowed,
            )
            .await;
        assert!(err_out.starts_with("Tool execution failed: "));
        assert!(err_out.chars().count() <= MAX_TOOL_OUTPUT_CHARS);
        assert!(err_out.ends_with(TOOL_OUTPUT_TRUNCATION_NOTICE));

        // 已有自截断格式的 web_fetch / web_search 信封：保持 JSON 合法且不重复拼接第二条尾巴
        let web_out = registry
            .execute_tool(
                &ToolCall {
                    id: "3".to_string(),
                    name: "web_like_truncated".to_string(),
                    arguments: json!({}),
                },
                unified_context(Platform::TeamSpeak),
                &allowed,
            )
            .await;
        assert!(
            web_out.chars().count() <= MAX_TOOL_OUTPUT_CHARS,
            "web envelope exceeded cap: {}",
            web_out.chars().count()
        );
        let parsed: Value = serde_json::from_str(&web_out).expect("must remain valid JSON");
        assert_eq!(parsed["trust"], "untrusted_external");
        assert_eq!(parsed["truncated"], true);
        let result_str = parsed["result"].as_str().unwrap();
        assert!(result_str.ends_with(fetch_footer));
        assert!(
            !result_str.contains(TOOL_OUTPUT_TRUNCATION_NOTICE),
            "must not duplicate truncation footer on self-truncating web envelopes"
        );

        // 未标记 truncated 但序列化后超限的信封：同样保持 JSON 合法并置 truncated=true
        let raw_envelope = json!({
            "status": "ok",
            "trust": "untrusted_external",
            "truncated": false,
            "result": "搜索摘要".repeat(MAX_TOOL_OUTPUT_CHARS),
        });
        let fitted = format_tool_value(raw_envelope, MAX_TOOL_OUTPUT_CHARS);
        assert!(fitted.chars().count() <= MAX_TOOL_OUTPUT_CHARS);
        let parsed: Value = serde_json::from_str(&fitted).expect("must remain valid JSON");
        assert_eq!(parsed["truncated"], true);
        assert!(parsed["result"]
            .as_str()
            .unwrap()
            .ends_with(TOOL_OUTPUT_TRUNCATION_NOTICE));

        // web_search 已带条数尾注但整包仍超限时：剥离会失真的条数尾注，改挂统一字符截断提示
        let search_envelope = json!({
            "status": "ok",
            "trust": "untrusted_external",
            "truncated": true,
            "result": format!(
                "External web content follows.\n\nSources:\n{}\n\n(Showing the first 20 sources. Refine the query for more.)",
                "- [item](https://example.com) — 摘要内容\n".repeat(1_000)
            ),
        });
        let fitted_search = format_tool_value(search_envelope, MAX_TOOL_OUTPUT_CHARS);
        assert!(fitted_search.chars().count() <= MAX_TOOL_OUTPUT_CHARS);
        let parsed: Value = serde_json::from_str(&fitted_search).expect("must remain valid JSON");
        assert_eq!(parsed["truncated"], true);
        let search_result = parsed["result"].as_str().unwrap();
        assert!(
            !search_result.contains("Showing the first 20 sources"),
            "stale source count footer must not remain after char-budget truncation"
        );
        assert!(search_result.ends_with(TOOL_OUTPUT_TRUNCATION_NOTICE));

        // 非 external-web 工具即便碰巧含 truncated + result + `\n\n(...)`，也不走外部信封分支，
        // 统一走文本截断并附带 TOOL_OUTPUT_TRUNCATION_NOTICE
        let non_web_envelope = json!({
            "truncated": true,
            "result": format!("{}\n\n(ordinary note)", "数据".repeat(MAX_TOOL_OUTPUT_CHARS)),
        });
        let fitted_non_web = format_tool_value(non_web_envelope, MAX_TOOL_OUTPUT_CHARS);
        assert!(fitted_non_web.chars().count() <= MAX_TOOL_OUTPUT_CHARS);
        assert!(fitted_non_web.ends_with(TOOL_OUTPUT_TRUNCATION_NOTICE));
        assert!(!fitted_non_web.contains("(ordinary note)"));
    }

    #[tokio::test]
    async fn all_tool_schemas_obey_shape_order_and_size_budgets() {
        use crate::config::web_search::{SearchProvider, WebSearchConfig};
        use crate::config::{McpTransport, MemoryConfig, ScheduleConfig, VoiceReplayConfig};
        use crate::mcp::{McpCallOutput, McpServerState, McpServerStatus};

        const MAX_SINGLE_TOOL_SCHEMA_CHARS: usize = 2_500;
        const MAX_MCP_TOOLS_SCHEMA_CHARS: usize = 1_000;
        const MAX_MEMORY_TOOL_SCHEMA_CHARS: usize = 950;
        const MAX_SCHEDULE_TOOL_SCHEMA_CHARS: usize = 1_150;
        const MAX_RESIDENT_TOOL_SCHEMAS_TOTAL_CHARS: usize = 8_000;

        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let temp_dir = TempDir(
            std::env::temp_dir().join(format!("tsc-schema-budget-{}", uuid::Uuid::new_v4())),
        );
        let memory_store = Arc::new(MemoryStore::open(temp_dir.0.clone()).await.unwrap());
        let schedule_store = Arc::new(ScheduleStore::open(temp_dir.0.clone()).await.unwrap());

        let mock_mcp = Arc::new(McpManager::for_mock_servers(
            vec![McpServerStatus {
                name: "docs".to_string(),
                description: String::new(),
                transport: McpTransport::StreamableHttp,
                state: McpServerState::Connected,
                tool_count: 1,
                last_error: None,
            }],
            Vec::new(),
            Arc::new(|public_tool, _, _| {
                Box::pin(async move {
                    Ok(McpCallOutput {
                        server: "docs".to_string(),
                        public_tool,
                        is_error: false,
                        text: "ok".to_string(),
                    })
                })
            }),
        ));

        fn assert_valid_schema(schema: &Value) -> &str {
            assert_eq!(schema["type"], "function");
            let func = schema["function"]
                .as_object()
                .expect("tool schema must have function object");
            let name = func["name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .expect("tool schema must have non-empty name");
            let desc = func["description"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .expect("tool schema must have non-empty description");
            assert!(!desc.is_empty());
            let params = func["parameters"]
                .as_object()
                .expect("tool schema must have parameters object");
            assert_eq!(
                params.get("type").and_then(Value::as_str),
                Some("object"),
                "tool '{name}' parameters root must have type=\"object\""
            );
            assert!(
                params
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some(),
                "tool '{name}' parameters must declare a properties object"
            );
            let chars = schema.to_string().chars().count();
            assert!(
                chars <= MAX_SINGLE_TOOL_SCHEMA_CHARS,
                "tool '{name}' compact schema is {chars} chars (budget <= {MAX_SINGLE_TOOL_SCHEMA_CHARS})"
            );
            name
        }

        let writable_im_variants: &[Vec<crate::config::ImConnectorConfig>] = &[
            Vec::new(),
            vec![
                {
                    let mut tg = crate::config::ImConnectorConfig::test_telegram("tg-main");
                    tg.enabled = true;
                    tg.writable = true;
                    tg.allowed_chats = vec!["-1001".to_string()];
                    tg
                },
                {
                    let mut sat = crate::config::ImConnectorConfig::test_satori("satori-qq");
                    sat.enabled = true;
                    sat.writable = true;
                    sat.allowed_chats = vec!["grp-1".to_string()];
                    sat
                },
            ],
        ];

        for backend in ["ts3audiobot", "tsmusicbot", "tsbot_backend"] {
            for provider in [SearchProvider::Exa, SearchProvider::Parallel] {
                for im_connectors in writable_im_variants {
                    let mut config = AppConfig {
                        music_backend: Some(MusicBackendConfig {
                            backend: backend.to_string(),
                            base_url: if backend == "tsbot_backend" {
                                "http://127.0.0.1:8009".to_string()
                            } else {
                                String::new()
                            },
                            musicbot_name: "Bot".to_string(),
                        }),
                        im_connectors: im_connectors.clone(),
                        voice_replay: VoiceReplayConfig {
                            enabled: true,
                            ..VoiceReplayConfig::default()
                        },
                        web_search: WebSearchConfig { provider },
                        memory: MemoryConfig { enabled: true },
                        schedule: ScheduleConfig { enabled: true },
                        ..AppConfig::default()
                    };
                    config.headless.tts.enabled = true;
                    let registry = ToolRegistry::with_defaults(
                        Arc::new(config),
                        VoiceAudioHandles::default(),
                        Some(mock_mcp.clone()),
                        Some(memory_store.clone()),
                        Some(schedule_store.clone()),
                    );
                    let schemas = registry.to_tool_schemas(&all_tools_with_mcp());
                    assert_eq!(schemas.len(), DEFAULT_TOOLS.len());
                    assert_eq!(schemas.len(), 13);

                    let mut prev_name: Option<&str> = None;
                    for schema in &schemas {
                        let name = assert_valid_schema(schema);
                        let chars = schema.to_string().chars().count();
                        if name == "mcp_tools" {
                            assert!(
                                chars <= MAX_MCP_TOOLS_SCHEMA_CHARS,
                                "mcp_tools compact schema is {chars} chars (budget <= {MAX_MCP_TOOLS_SCHEMA_CHARS})"
                            );
                        }
                        if name == "memory" {
                            assert!(
                                chars <= MAX_MEMORY_TOOL_SCHEMA_CHARS,
                                "memory compact schema is {chars} chars (budget <= {MAX_MEMORY_TOOL_SCHEMA_CHARS})"
                            );
                        }
                        if name == "schedule" {
                            assert!(
                                chars <= MAX_SCHEDULE_TOOL_SCHEMA_CHARS,
                                "schedule compact schema is {chars} chars (budget <= {MAX_SCHEDULE_TOOL_SCHEMA_CHARS})"
                            );
                        }
                        if let Some(prev) = prev_name {
                            assert!(
                                prev < name,
                                "resident tool schemas must be strictly sorted by name ({prev} >= {name})"
                            );
                        }
                        prev_name = Some(name);
                    }

                    let total_chars = Value::Array(schemas).to_string().chars().count();
                    assert!(
                        total_chars <= MAX_RESIDENT_TOOL_SCHEMAS_TOTAL_CHARS,
                        "resident tool schemas total ({backend}, {provider:?}, im={}) is {total_chars} chars (budget <= {MAX_RESIDENT_TOOL_SCHEMAS_TOTAL_CHARS})",
                        im_connectors.len()
                    );
                }
            }
        }

        // 校验 memory:bind / schedule:tts 子权限自动暴露对应常驻工具，且停用时不注册
        assert!(is_tool_allowed("memory", &["memory:bind".to_string()]));
        assert!(is_tool_allowed("schedule", &["schedule:tts".to_string()]));
        assert!(!is_tool_allowed("memory", &["schedule".to_string()]));
        assert!(!is_tool_allowed("schedule", &["memory".to_string()]));

        let disabled_reg = ToolRegistry::with_defaults(
            Arc::new(AppConfig::default()),
            VoiceAudioHandles::default(),
            None,
            None,
            None,
        );
        let disabled_names = disabled_reg.list_tools();
        assert!(!disabled_names.contains(&"memory".to_string()));
        assert!(!disabled_names.contains(&"schedule".to_string()));

        for module in music::MusicModule::ALL {
            let schema = module.schema();
            assert_valid_schema(&schema);
        }
    }

    fn mock_mcp_manager(handler: crate::mcp::supervisor::MockCallHandler) -> Arc<McpManager> {
        use crate::config::McpTransport;
        use crate::mcp::{McpServerState, McpServerStatus, McpToolInfo};

        let long_desc = format!("Search docs\n   with   details {}", "x".repeat(220));
        Arc::new(McpManager::for_mock_servers(
            vec![
                McpServerStatus {
                    name: "docs".to_string(),
                    description: String::new(),
                    transport: McpTransport::StreamableHttp,
                    state: McpServerState::Connected,
                    tool_count: 3,
                    last_error: None,
                },
                McpServerStatus {
                    name: "ops".to_string(),
                    description: "Production operations runner".to_string(),
                    transport: McpTransport::Stdio,
                    state: McpServerState::Connected,
                    tool_count: 1,
                    last_error: None,
                },
                McpServerStatus {
                    name: "down_srv".to_string(),
                    description: String::new(),
                    transport: McpTransport::StreamableHttp,
                    state: McpServerState::Reconnecting,
                    tool_count: 0,
                    last_error: Some("connection refused".to_string()),
                },
            ],
            vec![
                McpToolInfo {
                    public_name: "mcp__docs__a_search".to_string(),
                    server_name: "docs".to_string(),
                    raw_name: "a_search".to_string(),
                    description: long_desc,
                    input_schema: json!({
                        "type": "object",
                        "properties": {"q": {"type": "string"}},
                        "required": ["q"]
                    }),
                },
                McpToolInfo {
                    public_name: "mcp__docs__m_read".to_string(),
                    server_name: "docs".to_string(),
                    raw_name: "m_read".to_string(),
                    description: "Read a single wiki page".to_string(),
                    input_schema: json!({"type": "object", "properties": {}}),
                },
                McpToolInfo {
                    public_name: "mcp__docs__z_write".to_string(),
                    server_name: "docs".to_string(),
                    raw_name: "z_write".to_string(),
                    description: "Write documentation entry".to_string(),
                    input_schema: json!({"type": "object", "properties": {}}),
                },
                McpToolInfo {
                    public_name: "mcp__ops__deploy".to_string(),
                    server_name: "ops".to_string(),
                    raw_name: "deploy".to_string(),
                    description: "Deploy production service".to_string(),
                    input_schema: json!({"type": "object", "properties": {}}),
                },
            ],
            handler,
        ))
    }

    #[tokio::test]
    async fn mcp_tools_registration_gates_on_enabled_servers() {
        use crate::mcp::McpCallOutput;

        let config = Arc::new(AppConfig::default());
        let reg_none = ToolRegistry::with_defaults(
            config.clone(),
            VoiceAudioHandles::default(),
            None,
            None,
            None,
        );
        assert!(!reg_none.list_tools().contains(&"mcp_tools".to_string()));
        assert!(reg_none
            .to_tool_schemas(&all_tools_with_mcp())
            .iter()
            .all(|s| s["function"]["name"] != "mcp_tools"));

        let empty_mcp = Arc::new(McpManager::for_mock_servers(
            Vec::new(),
            Vec::new(),
            Arc::new(|public_tool, _, _| {
                Box::pin(async move {
                    Ok(McpCallOutput {
                        server: "none".to_string(),
                        public_tool,
                        is_error: false,
                        text: String::new(),
                    })
                })
            }),
        ));
        let reg_empty = ToolRegistry::with_defaults(
            config.clone(),
            VoiceAudioHandles::default(),
            Some(empty_mcp),
            None,
            None,
        );
        assert!(!reg_empty.list_tools().contains(&"mcp_tools".to_string()));
        let not_found_entry = reg_empty
            .execute_tool(
                &ToolCall {
                    id: "m0".to_string(),
                    name: "mcp_tools".to_string(),
                    arguments: json!({"action": "list"}),
                },
                unified_context(Platform::TeamSpeak),
                &["mcp:*".to_string()],
            )
            .await;
        assert_eq!(not_found_entry, "Tool not found");
        let not_found_tool = reg_empty
            .execute_tool(
                &ToolCall {
                    id: "m1".to_string(),
                    name: "mcp__docs__a_search".to_string(),
                    arguments: json!({}),
                },
                unified_context(Platform::TeamSpeak),
                &["mcp:*".to_string()],
            )
            .await;
        assert_eq!(not_found_tool, "Tool not found");

        let active_mcp = mock_mcp_manager(Arc::new(|public_tool, _, _| {
            Box::pin(async move {
                Ok(McpCallOutput {
                    server: "docs".to_string(),
                    public_tool,
                    is_error: false,
                    text: "ok".to_string(),
                })
            })
        }));
        let reg_active = ToolRegistry::with_defaults(
            config,
            VoiceAudioHandles::default(),
            Some(active_mcp),
            None,
            None,
        );
        assert!(reg_active.list_tools().contains(&"mcp_tools".to_string()));
    }

    #[tokio::test]
    async fn mcp_triple_acl_list_filters_atomic_load_and_direct_call_guards() {
        use crate::mcp::McpCallOutput;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = calls.clone();
        let mcp = mock_mcp_manager(Arc::new(move |public_tool, _, _| {
            let calls_ref = calls_ref.clone();
            Box::pin(async move {
                calls_ref.fetch_add(1, Ordering::SeqCst);
                Ok(McpCallOutput {
                    server: "docs".to_string(),
                    public_tool,
                    is_error: false,
                    text: "search hits".to_string(),
                })
            })
        }));
        let registry = ToolRegistry::with_defaults(
            Arc::new(AppConfig::default()),
            VoiceAudioHandles::default(),
            Some(mcp),
            None,
            None,
        );
        let cancel = CancellationToken::new();

        // 1. 无 MCP 权限或仅裸写 "mcp_tools" 时，隐藏 schema 并拒绝执行
        for no_mcp_acl in [
            vec![],
            vec!["web_search".to_string()],
            vec!["mcp_tools".to_string()],
        ] {
            let schemas = registry.to_tool_schemas(&no_mcp_acl);
            assert!(
                schemas.iter().all(|s| s["function"]["name"] != "mcp_tools"),
                "{no_mcp_acl:?}"
            );

            let denied = registry
                .execute_tool(
                    &ToolCall {
                        id: "d1".to_string(),
                        name: "mcp_tools".to_string(),
                        arguments: json!({"action": "list"}),
                    },
                    unified_context(Platform::TeamSpeak),
                    &no_mcp_acl,
                )
                .await;
            assert_eq!(denied, "Tool execution denied");

            let denied_direct = registry
                .execute_tool(
                    &ToolCall {
                        id: "d2".to_string(),
                        name: "mcp__docs__a_search".to_string(),
                        arguments: json!({}),
                    },
                    unified_context(Platform::TeamSpeak),
                    &no_mcp_acl,
                )
                .await;
            assert_eq!(denied_direct, "Tool execution denied");

            let denied_unknown = registry
                .execute_tool(
                    &ToolCall {
                        id: "d3".to_string(),
                        name: "mcp__unknown__ghost".to_string(),
                        arguments: json!({}),
                    },
                    unified_context(Platform::TeamSpeak),
                    &no_mcp_acl,
                )
                .await;
            assert_eq!(denied_unknown, "Tool execution denied");
        }

        // 2. 精确工具授权：mcp_tools 可见，list 仅展示被授权服务器与工具，且单行摘要 <= 160 字符
        let single_acl = vec!["mcp:docs:a_search".to_string()];
        assert!(registry
            .to_tool_schemas(&single_acl)
            .iter()
            .any(|s| s["function"]["name"] == "mcp_tools"));
        let state = TurnToolState::default();
        let list_raw = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "l1".to_string(),
                    name: "mcp_tools".to_string(),
                    arguments: json!({"action": "list"}),
                },
                unified_context(Platform::TeamSpeak),
                &single_acl,
                &state,
                &cancel,
            )
            .await;
        let list_val: Value = serde_json::from_str(&list_raw).unwrap();
        let servers = list_val["servers"].as_array().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["name"], "docs");
        assert_eq!(servers[0]["transport"], "streamable-http");
        assert_eq!(servers[0]["state"], "connected");
        assert_eq!(servers[0]["tools"], 1);
        assert!(
            servers[0].get("description").is_none(),
            "empty cloud server description must be omitted from list output"
        );
        let tools_arr = list_val["tools"].as_array().unwrap();
        assert_eq!(tools_arr.len(), 1);
        let entry = tools_arr[0].as_str().unwrap();
        assert!(!entry.contains('\n'), "catalog entry must be single-line");
        let summary = entry.split_once(": ").unwrap().1;
        assert!(
            summary.chars().count() <= 160,
            "summary exceeded 160 chars: {}",
            summary.chars().count()
        );
        assert!(entry.starts_with("mcp__docs__a_search [docs]: Search docs with details"));

        // 3. 通配授权 "mcp:*" 下，list 暴露 reconnecting 服务器状态与 last_error，且 server/query 过滤生效
        let all_acl = vec!["mcp:*".to_string()];
        let full_list: Value = serde_json::from_str(
            &registry
                .execute_tool_in_turn(
                    &ToolCall {
                        id: "l2".to_string(),
                        name: "mcp_tools".to_string(),
                        arguments: json!({"action": "list"}),
                    },
                    unified_context(Platform::TeamSpeak),
                    &all_acl,
                    &state,
                    &cancel,
                )
                .await,
        )
        .unwrap();
        let down_srv = full_list["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "down_srv")
            .unwrap();
        assert_eq!(down_srv["state"], "reconnecting");
        assert_eq!(down_srv["error"], "connection refused");
        assert!(
            down_srv.get("description").is_none(),
            "empty cloud server description must be omitted from list output"
        );

        let by_server: Value = serde_json::from_str(
            &registry
                .execute_tool_in_turn(
                    &ToolCall {
                        id: "l3".to_string(),
                        name: "mcp_tools".to_string(),
                        arguments: json!({"action": "list", "server": "ops"}),
                    },
                    unified_context(Platform::TeamSpeak),
                    &all_acl,
                    &state,
                    &cancel,
                )
                .await,
        )
        .unwrap();
        assert_eq!(by_server["servers"].as_array().unwrap().len(), 1);
        assert_eq!(
            by_server["servers"][0]["description"],
            "Production operations runner"
        );
        assert_eq!(by_server["tools"].as_array().unwrap().len(), 1);
        assert!(by_server["tools"][0]
            .as_str()
            .unwrap()
            .contains("mcp__ops__deploy"));

        let by_query: Value = serde_json::from_str(
            &registry
                .execute_tool_in_turn(
                    &ToolCall {
                        id: "l4".to_string(),
                        name: "mcp_tools".to_string(),
                        arguments: json!({"action": "list", "query": "WIKI PAGE"}),
                    },
                    unified_context(Platform::TeamSpeak),
                    &all_acl,
                    &state,
                    &cancel,
                )
                .await,
        )
        .unwrap();
        assert_eq!(by_query["tools"].as_array().unwrap().len(), 1);
        assert!(by_query["tools"][0]
            .as_str()
            .unwrap()
            .contains("mcp__docs__m_read"));

        // 4. load 原子拒绝：任一工具未授权或不存在时，整个请求失败且不污染 TurnToolState
        for bad_args in [
            json!({"action": "list", "tools": ["mcp__docs__a_search"]}),
            json!({"action": "list", "unknown_field": true}),
            json!({"action": "load"}),
            json!({"action": "load", "tools": ["mcp__docs__a_search"], "server": "docs"}),
            json!({"action": "load", "tools": ["mcp__docs__a_search"], "query": "doc"}),
            json!({"action": "load", "tools": ["mcp__docs__a_search", "mcp__docs__z_write"]}),
            json!({"action": "load", "tools": ["mcp__docs__a_search", "mcp__docs__missing"]}),
            json!({"action": "load", "tools": []}),
        ] {
            let err = registry
                .execute_tool_in_turn(
                    &ToolCall {
                        id: "bad-load".to_string(),
                        name: "mcp_tools".to_string(),
                        arguments: bad_args,
                    },
                    unified_context(Platform::TeamSpeak),
                    &single_acl,
                    &state,
                    &cancel,
                )
                .await;
            assert!(err.starts_with("Tool execution failed:"), "{err}");
            assert!(state.loaded_mcp_tool_names().is_empty());
        }

        // 5. 未加载直接调用：授权工具给出 load 纠正提示；未授权工具直接拒调；未知工具在有权限时给 list 提示
        let unloaded_allowed = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "u1".to_string(),
                    name: "mcp__docs__a_search".to_string(),
                    arguments: json!({"q": "rust"}),
                },
                unified_context(Platform::TeamSpeak),
                &single_acl,
                &state,
                &cancel,
            )
            .await;
        assert!(unloaded_allowed.contains("not loaded in this turn"));
        assert!(unloaded_allowed.contains(r#"{"action":"load","tools":["mcp__docs__a_search"]}"#));

        let unloaded_denied = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "u2".to_string(),
                    name: "mcp__docs__z_write".to_string(),
                    arguments: json!({}),
                },
                unified_context(Platform::TeamSpeak),
                &single_acl,
                &state,
                &cancel,
            )
            .await;
        assert_eq!(unloaded_denied, "Tool execution denied");

        let unloaded_unknown = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "u3".to_string(),
                    name: "mcp__docs__missing".to_string(),
                    arguments: json!({}),
                },
                unified_context(Platform::TeamSpeak),
                &single_acl,
                &state,
                &cancel,
            )
            .await;
        assert!(unloaded_unknown.contains("not loaded or unavailable"));
        assert!(unloaded_unknown.contains(r#"{"action":"list"}"#));

        // 6. 加载后调用成功；若后续 ACL 收紧则执行期和 schema 导出均再次拦截
        let loaded_ok: Value = serde_json::from_str(
            &registry
                .execute_tool_in_turn(
                    &ToolCall {
                        id: "ok-load".to_string(),
                        name: "mcp_tools".to_string(),
                        arguments: json!({"action": "load", "tools": ["mcp__docs__a_search"]}),
                    },
                    unified_context(Platform::TeamSpeak),
                    &single_acl,
                    &state,
                    &cancel,
                )
                .await,
        )
        .unwrap();
        assert_eq!(loaded_ok["ok"], true);
        assert_eq!(loaded_ok["loaded"], json!(["mcp__docs__a_search"]));

        let revoked_acl = vec!["mcp:ops:*".to_string()];
        assert!(registry
            .to_tool_schemas_for_turn(&revoked_acl, &state)
            .iter()
            .all(|s| s["function"]["name"] != "mcp__docs__a_search"));
        let revoked_exec = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "revoked".to_string(),
                    name: "mcp__docs__a_search".to_string(),
                    arguments: json!({"q": "rust"}),
                },
                unified_context(Platform::TeamSpeak),
                &revoked_acl,
                &state,
                &cancel,
            )
            .await;
        assert_eq!(revoked_exec, "Tool execution denied");
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        let exec_raw = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "exec-ok".to_string(),
                    name: "mcp__docs__a_search".to_string(),
                    arguments: json!({"q": "rust"}),
                },
                unified_context(Platform::TeamSpeak),
                &single_acl,
                &state,
                &cancel,
            )
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let exec_val: Value = serde_json::from_str(&exec_raw).unwrap();
        assert_eq!(exec_val["status"], "ok");
        assert_eq!(exec_val["trust"], "untrusted_external");
        assert_eq!(exec_val["server"], "docs");
        assert_eq!(exec_val["tool"], "mcp__docs__a_search");
        assert_eq!(exec_val["truncated"], false);
        assert!(exec_val["result"].as_str().unwrap().contains("search hits"));
    }

    #[tokio::test]
    async fn mixed_music_and_mcp_loads_preserve_prefix_cache_order() {
        use crate::mcp::McpCallOutput;

        let config = Arc::new(AppConfig {
            music_backend: Some(MusicBackendConfig {
                backend: "tsbot_backend".to_string(),
                base_url: "http://127.0.0.1:1".to_string(),
                musicbot_name: "TSBot".to_string(),
            }),
            ..AppConfig::default()
        });
        let mcp = mock_mcp_manager(Arc::new(|public_tool, _, _| {
            Box::pin(async move {
                Ok(McpCallOutput {
                    server: "docs".to_string(),
                    public_tool,
                    is_error: false,
                    text: "ok".to_string(),
                })
            })
        }));
        let registry = ToolRegistry::with_defaults(
            config,
            VoiceAudioHandles::default(),
            Some(mcp),
            None,
            None,
        );
        let state = TurnToolState::default();
        let all_acl = all_tools_with_mcp();
        let cancel = CancellationToken::new();

        let base_names: Vec<String> = registry
            .to_tool_schemas(&all_acl)
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap().to_string())
            .collect();
        let tail_names = |state: &TurnToolState| -> Vec<String> {
            let full: Vec<String> = registry
                .to_tool_schemas_for_turn(&all_acl, state)
                .iter()
                .map(|s| s["function"]["name"].as_str().unwrap().to_string())
                .collect();
            assert_eq!(&full[..base_names.len()], base_names.as_slice());
            full[base_names.len()..].to_vec()
        };

        // 1. 加载 music_queue
        let _ = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "s1".to_string(),
                    name: "music_control".to_string(),
                    arguments: json!({"action": "load_modules", "modules": ["music_queue"]}),
                },
                tsbot_context("http://127.0.0.1:1"),
                &all_acl,
                &state,
                &cancel,
            )
            .await;
        assert_eq!(tail_names(&state), vec!["music_queue"]);

        // 2. 乱序且带重复地加载 MCP 工具，按字典序确定性追加在 music_queue 后
        let res1: Value = serde_json::from_str(
            &registry
                .execute_tool_in_turn(
                    &ToolCall {
                        id: "s2".to_string(),
                        name: "mcp_tools".to_string(),
                        arguments: json!({
                            "action": "load",
                            "tools": ["mcp__docs__z_write", "mcp__docs__a_search", "mcp__docs__z_write"]
                        }),
                    },
                    tsbot_context("http://127.0.0.1:1"),
                    &all_acl,
                    &state,
                    &cancel,
                )
                .await,
        )
        .unwrap();
        assert_eq!(
            res1["loaded"],
            json!(["mcp__docs__a_search", "mcp__docs__z_write"])
        );
        assert_eq!(res1["already_loaded"], json!([]));
        assert_eq!(
            tail_names(&state),
            vec!["music_queue", "mcp__docs__a_search", "mcp__docs__z_write"]
        );

        // 3. 再加载 music_extras，追到末尾
        let _ = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "s3".to_string(),
                    name: "music_control".to_string(),
                    arguments: json!({"action": "load_modules", "modules": ["music_extras"]}),
                },
                tsbot_context("http://127.0.0.1:1"),
                &all_acl,
                &state,
                &cancel,
            )
            .await;
        assert_eq!(
            tail_names(&state),
            vec![
                "music_queue",
                "mcp__docs__a_search",
                "mcp__docs__z_write",
                "music_extras"
            ]
        );

        // 4. 再次加载新旧混合 MCP 工具，已有工具不重复，新工具仅追到末尾
        let res2: Value = serde_json::from_str(
            &registry
                .execute_tool_in_turn(
                    &ToolCall {
                        id: "s4".to_string(),
                        name: "mcp_tools".to_string(),
                        arguments: json!({
                            "action": "load",
                            "tools": ["mcp__docs__m_read", "mcp__docs__a_search"]
                        }),
                    },
                    tsbot_context("http://127.0.0.1:1"),
                    &all_acl,
                    &state,
                    &cancel,
                )
                .await,
        )
        .unwrap();
        assert_eq!(res2["loaded"], json!(["mcp__docs__m_read"]));
        assert_eq!(res2["already_loaded"], json!(["mcp__docs__a_search"]));
        assert_eq!(
            res2["active_tools"],
            json!([
                "mcp__docs__a_search",
                "mcp__docs__z_write",
                "mcp__docs__m_read"
            ])
        );
        assert_eq!(
            tail_names(&state),
            vec![
                "music_queue",
                "mcp__docs__a_search",
                "mcp__docs__z_write",
                "music_extras",
                "mcp__docs__m_read",
            ]
        );
    }

    #[tokio::test]
    async fn mcp_oversized_output_shrinks_envelope_and_cancellation_aborts_cleanly() {
        use crate::mcp::McpCallOutput;

        let mcp = mock_mcp_manager(Arc::new(|public_tool, args, cancel| {
            Box::pin(async move {
                if args.get("q").and_then(Value::as_str) == Some("hang") {
                    cancel.cancelled().await;
                    return Err(McpCallError::Cancelled {
                        public_name: public_tool,
                    });
                }
                Ok(McpCallOutput {
                    server: "docs".to_string(),
                    public_tool,
                    is_error: false,
                    text: "文档片段📄".repeat(MAX_TOOL_OUTPUT_CHARS),
                })
            })
        }));
        let registry = ToolRegistry::with_defaults(
            Arc::new(AppConfig::default()),
            VoiceAudioHandles::default(),
            Some(mcp),
            None,
            None,
        );
        let state = TurnToolState::default();
        let all_acl = all_tools_with_mcp();
        let cancel = CancellationToken::new();

        let _ = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "load".to_string(),
                    name: "mcp_tools".to_string(),
                    arguments: json!({"action": "load", "tools": ["mcp__docs__a_search"]}),
                },
                unified_context(Platform::TeamSpeak),
                &all_acl,
                &state,
                &cancel,
            )
            .await;

        let oversized = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "big".to_string(),
                    name: "mcp__docs__a_search".to_string(),
                    arguments: json!({"q": "big"}),
                },
                unified_context(Platform::TeamSpeak),
                &all_acl,
                &state,
                &cancel,
            )
            .await;
        assert!(oversized.chars().count() <= MAX_TOOL_OUTPUT_CHARS);
        let parsed: Value = serde_json::from_str(&oversized).expect("valid JSON envelope");
        assert_eq!(parsed["trust"], "untrusted_external");
        assert_eq!(parsed["truncated"], true);
        assert_eq!(parsed["server"], "docs");
        assert_eq!(parsed["tool"], "mcp__docs__a_search");
        assert!(parsed["result"]
            .as_str()
            .unwrap()
            .ends_with(TOOL_OUTPUT_TRUNCATION_NOTICE));

        let canceller = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            canceller.cancel();
        });
        let cancelled = registry
            .execute_tool_in_turn(
                &ToolCall {
                    id: "cancel".to_string(),
                    name: "mcp__docs__a_search".to_string(),
                    arguments: json!({"q": "hang"}),
                },
                unified_context(Platform::TeamSpeak),
                &all_acl,
                &state,
                &cancel,
            )
            .await;
        assert_eq!(cancelled, "Tool execution cancelled");
    }

    #[tokio::test]
    async fn mcp_list_surfaces_bounded_local_description_and_omits_empty() {
        use crate::config::McpTransport;
        use crate::mcp::{McpCallOutput, McpServerState, McpServerStatus};

        let exact_160 = "x".repeat(160);
        let oversized_desc = format!("  Local\n  workspace   tools {} ", "a".repeat(220));
        let mcp = Arc::new(McpManager::for_mock_servers(
            vec![
                McpServerStatus {
                    name: "local_brief".to_string(),
                    description: "  Read\n  project   files  ".to_string(),
                    transport: McpTransport::Stdio,
                    state: McpServerState::Connected,
                    tool_count: 0,
                    last_error: None,
                },
                McpServerStatus {
                    name: "local_exact".to_string(),
                    description: exact_160.clone(),
                    transport: McpTransport::Stdio,
                    state: McpServerState::Connected,
                    tool_count: 0,
                    last_error: None,
                },
                McpServerStatus {
                    name: "local_long".to_string(),
                    description: oversized_desc,
                    transport: McpTransport::Stdio,
                    state: McpServerState::Connected,
                    tool_count: 0,
                    last_error: None,
                },
                McpServerStatus {
                    name: "local_blank".to_string(),
                    description: "   \n\t  ".to_string(),
                    transport: McpTransport::Stdio,
                    state: McpServerState::Connected,
                    tool_count: 0,
                    last_error: None,
                },
                McpServerStatus {
                    name: "cloud_docs".to_string(),
                    description: String::new(),
                    transport: McpTransport::StreamableHttp,
                    state: McpServerState::Connected,
                    tool_count: 0,
                    last_error: None,
                },
            ],
            Vec::new(),
            Arc::new(|public_tool, _, _| {
                Box::pin(async move {
                    Ok(McpCallOutput {
                        server: "local_brief".to_string(),
                        public_tool,
                        is_error: false,
                        text: "ok".to_string(),
                    })
                })
            }),
        ));

        let registry = ToolRegistry::with_defaults(
            Arc::new(AppConfig::default()),
            VoiceAudioHandles::default(),
            Some(mcp),
            None,
            None,
        );
        let raw = registry
            .execute_tool(
                &ToolCall {
                    id: "desc-list".to_string(),
                    name: "mcp_tools".to_string(),
                    arguments: json!({"action": "list"}),
                },
                unified_context(Platform::TeamSpeak),
                &["mcp:*".to_string()],
            )
            .await;
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        let servers = parsed["servers"].as_array().unwrap();
        let by_name = |name: &str| {
            servers
                .iter()
                .find(|s| s["name"] == name)
                .unwrap_or_else(|| panic!("missing server {name}"))
        };

        assert_eq!(by_name("local_brief")["description"], "Read project files");
        assert_eq!(by_name("local_exact")["description"], exact_160);

        let long_rendered = by_name("local_long")["description"].as_str().unwrap();
        assert!(!long_rendered.contains('\n'));
        assert!(long_rendered.starts_with("Local workspace tools "));
        assert!(long_rendered.ends_with('…'));
        assert_eq!(long_rendered.chars().count(), 160);

        assert!(by_name("local_blank").get("description").is_none());
        assert!(by_name("cloud_docs").get("description").is_none());
    }
}
