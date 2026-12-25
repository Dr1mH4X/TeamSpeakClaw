use crate::config::ImConnectorConfig;
use crate::tools::{required_u32, unified_ts_adapter, Platform, Tool, UnifiedExecutionContext};
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};

fn required_message<'a>(args: &'a Value, name: &str) -> Result<&'a str> {
    let message = args
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: {}", name))?;
    if message.trim().is_empty() {
        return Err(anyhow::anyhow!("{} cannot be empty", name));
    }
    Ok(message)
}

fn optional_non_empty_str<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub struct PokeClient;

#[async_trait]
impl Tool for PokeClient {
    fn name(&self) -> &'static str {
        "poke_client"
    }
    fn description(&self) -> &'static str {
        "Send a poke (notification) to a client."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "clid": { "type": "integer", "description": "The client ID to poke." },
                "msg": { "type": "string", "description": "The message to send." }
            },
            "required": ["clid", "msg"]
        })
    }

    async fn execute(&self, args: Value, ctx: &UnifiedExecutionContext) -> Result<Value> {
        let clid = required_u32(&args, "clid")?;
        let msg = required_message(&args, "msg")?;

        let ts_adapter = unified_ts_adapter(ctx)?;
        ts_adapter.poke(clid, msg).await?;

        if matches!(ctx.platform, Platform::Im(_)) {
            Ok(json!({
                "status": "ok",
                "message": format!("Poked user {} in TS", clid),
                "platform": "teamspeak",
                "routed_by": "unified"
            }))
        } else {
            Ok(json!({"status": "ok", "message": "Poke sent"}))
        }
    }
}

pub struct SendMessage {
    /// 已启用且 `writable == true` 的 IM 连接器 ID（按字典序固定），用于动态生成模型可见 schema。
    writable_connectors: Vec<String>,
}

impl SendMessage {
    pub fn new(connectors: &[ImConnectorConfig]) -> Self {
        let mut writable_connectors: Vec<String> = connectors
            .iter()
            .filter(|cfg| cfg.enabled && cfg.writable)
            .map(|cfg| cfg.id.clone())
            .collect();
        writable_connectors.sort();
        writable_connectors.dedup();
        Self {
            writable_connectors,
        }
    }
}

#[async_trait]
impl Tool for SendMessage {
    fn name(&self) -> &'static str {
        "send_message"
    }

    fn description(&self) -> &'static str {
        if self.writable_connectors.is_empty() {
            "Send a text message to TeamSpeak (private, channel, or server)."
        } else {
            "Send a text message to TeamSpeak (using mode) or a writable IM connector (using connector and chat_id)."
        }
    }

    fn parameters(&self) -> Value {
        if self.writable_connectors.is_empty() {
            return json!({
                "type": "object",
                "properties": {
                    "msg": {
                        "type": "string",
                        "description": "Non-empty message text to send."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["private", "channel", "server"],
                        "description": "TeamSpeak target mode."
                    },
                    "clid": {
                        "type": "integer",
                        "description": "TeamSpeak client ID; required when mode is 'private'."
                    }
                },
                "required": ["msg", "mode"]
            });
        }

        json!({
            "type": "object",
            "properties": {
                "msg": {
                    "type": "string",
                    "description": "Non-empty message text to send."
                },
                "mode": {
                    "type": "string",
                    "enum": ["private", "channel", "server"],
                    "description": "TeamSpeak target mode. Mutually exclusive with connector."
                },
                "clid": {
                    "type": "integer",
                    "description": "TeamSpeak client ID; required when mode is 'private'."
                },
                "connector": {
                    "type": "string",
                    "enum": self.writable_connectors,
                    "description": "Target writable IM connector ID. Mutually exclusive with mode."
                },
                "chat_id": {
                    "type": "string",
                    "description": "Authorized target IM chat ID; required when connector is set."
                }
            },
            "required": ["msg"]
        })
    }

    async fn execute(&self, args: Value, ctx: &UnifiedExecutionContext) -> Result<Value> {
        let msg = required_message(&args, "msg")?;
        let mode = optional_non_empty_str(&args, "mode");
        let connector = optional_non_empty_str(&args, "connector");

        match (mode, connector) {
            (Some(_), Some(_)) => {
                anyhow::bail!(
                    "Parameters 'mode' and 'connector' are mutually exclusive; specify either TeamSpeak 'mode' or IM 'connector' + 'chat_id'"
                );
            }
            (None, None) => {
                anyhow::bail!(
                    "Missing target: specify 'mode' (private/channel/server) for TeamSpeak or 'connector' + 'chat_id' for an IM connector"
                );
            }
            (None, Some(connector_id)) => {
                let chat_id = required_message(&args, "chat_id")?.trim();
                let connectors = ctx
                    .connectors
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("No IM connectors are enabled"))?;

                let outgoing = match ctx.platform {
                    Platform::TeamSpeak if !ctx.caller_name.is_empty() => {
                        format!("ts({}): {}", ctx.caller_name, msg)
                    }
                    Platform::Im(_) => match ctx.im_origin.as_ref() {
                        Some(origin)
                            if origin.connector_id != connector_id
                                && !ctx.caller_name.is_empty() =>
                        {
                            format!("{}({}): {}", origin.connector_id, ctx.caller_name, msg)
                        }
                        _ => msg.to_string(),
                    },
                    _ => msg.to_string(),
                };

                let target_platform = connectors
                    .send_outbound(connector_id, chat_id, &outgoing)
                    .await?;
                Ok(json!({
                    "status": "ok",
                    "connector": connector_id,
                    "platform": target_platform.as_str(),
                    "chat_id": chat_id,
                    "message": format!("Sent message via {} to {}", connector_id, chat_id)
                }))
            }
            (Some(mode), None) => {
                let ts_adapter = unified_ts_adapter(ctx)?;
                let (targetmode, target) = match mode {
                    "private" => (1, required_u32(&args, "clid")?),
                    "channel" => (2, 0),
                    "server" => (3, 0),
                    _ => {
                        return Err(anyhow::anyhow!(
                            "Invalid mode '{}', must be private, channel, or server",
                            mode
                        ));
                    }
                };

                let outgoing = match ctx.platform {
                    Platform::Im(_) if !ctx.caller_name.is_empty() => {
                        let source_tag = ctx
                            .im_origin
                            .as_ref()
                            .map(|o| o.connector_id.as_str())
                            .unwrap_or("im");
                        format!("{source_tag}({}): {msg}", ctx.caller_name)
                    }
                    _ => msg.to_string(),
                };

                ts_adapter
                    .send_text_message(targetmode, target, &outgoing)
                    .await?;
                Ok(json!({
                    "status": "ok",
                    "platform": "teamspeak",
                    "mode": mode,
                    "message": format!("Message sent in {} mode: {}", mode, outgoing)
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::im::test_support::MockConnector;
    use crate::adapter::im::{ConnectorRegistry, ConnectorState};
    use crate::config::{AclConfig, AppConfig, ChatKind, ConnectorPlatform};
    use crate::permission::PermissionGate;
    use crate::tools::ImCallerOrigin;
    use std::sync::Arc;

    fn make_ctx(
        platform: Platform,
        connectors: Option<Arc<ConnectorRegistry>>,
        im_origin: Option<ImCallerOrigin>,
    ) -> UnifiedExecutionContext {
        UnifiedExecutionContext {
            platform,
            ts_adapter: None,
            connectors,
            caller_id: 1,
            caller_name: "Alice".to_string(),
            caller_groups: vec![],
            caller_channel_group_id: 0,
            im_origin,
            gate: Arc::new(PermissionGate::new(AclConfig::default())),
            config: Arc::new(AppConfig::default()),
        }
    }

    #[test]
    fn schema_adapts_to_enabled_writable_connectors() {
        let mut ro_cfg = ImConnectorConfig::test_telegram("tg-ro");
        ro_cfg.enabled = true;
        ro_cfg.writable = false;

        let ts_only = SendMessage::new(&[ro_cfg.clone()]);
        let params = ts_only.parameters();
        assert!(params["properties"].get("connector").is_none());
        assert!(params["properties"].get("chat_id").is_none());
        assert_eq!(params["required"], json!(["msg", "mode"]));

        let mut rw_b = ImConnectorConfig::test_satori("sat-qq");
        rw_b.enabled = true;
        rw_b.writable = true;
        let mut rw_a = ImConnectorConfig::test_telegram("tg-main");
        rw_a.enabled = true;
        rw_a.writable = true;
        let mut disabled_rw = ImConnectorConfig::test_telegram("tg-off");
        disabled_rw.enabled = false;
        disabled_rw.writable = true;

        let with_im = SendMessage::new(&[ro_cfg, rw_a, rw_b, disabled_rw]);
        let params = with_im.parameters();
        assert_eq!(
            params["properties"]["connector"]["enum"],
            json!(["sat-qq", "tg-main"])
        );
        assert!(params["properties"].get("chat_id").is_some());
        assert_eq!(params["required"], json!(["msg"]));
    }

    #[tokio::test]
    async fn send_message_enforces_mutually_exclusive_target_and_writable_allowlist() {
        let tg_ro = Arc::new(MockConnector::new(
            "tg-ro",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let mut ro_cfg = ImConnectorConfig::test_telegram("tg-ro");
        ro_cfg.enabled = true;
        ro_cfg.writable = false;
        ro_cfg.allowed_chats = vec!["-1001".to_string()];

        let sat_rw = Arc::new(MockConnector::new(
            "sat-qq",
            ConnectorPlatform::Satori,
            ConnectorState::Connected,
        ));
        let mut rw_cfg = ImConnectorConfig::test_satori("sat-qq");
        rw_cfg.enabled = true;
        rw_cfg.writable = true;
        rw_cfg.allowed_chats = vec!["grp-ok".to_string()];

        let tool = SendMessage::new(&[ro_cfg.clone(), rw_cfg.clone()]);
        let registry = Arc::new(
            ConnectorRegistry::new(vec![(ro_cfg, tg_ro.clone()), (rw_cfg, sat_rw.clone())])
                .unwrap(),
        );
        let ts_ctx = make_ctx(Platform::TeamSpeak, Some(registry.clone()), None);

        // 同时指定 mode 与 connector -> 报错
        let err = tool
            .execute(
                json!({"msg": "hi", "mode": "channel", "connector": "sat-qq", "chat_id": "grp-ok"}),
                &ts_ctx,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("mutually exclusive"));

        // 未指定任何目标 -> 报错
        let err = tool
            .execute(json!({"msg": "hi"}), &ts_ctx)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Missing target"));

        // 目标连接器 writable = false -> fail-closed 拦截
        let err = tool
            .execute(
                json!({"msg": "hi", "connector": "tg-ro", "chat_id": "-1001"}),
                &ts_ctx,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not writable"));
        assert!(tg_ro.sent_messages().is_empty());

        // chat_id 不在 allowed_chats -> fail-closed 拦截
        let err = tool
            .execute(
                json!({"msg": "leak", "connector": "sat-qq", "chat_id": "grp-unauthorized"}),
                &ts_ctx,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        assert!(sat_rw.sent_messages().is_empty());

        // TS -> IM 合法出站带来源前缀
        let res = tool
            .execute(
                json!({"msg": "hello", "connector": "sat-qq", "chat_id": "grp-ok"}),
                &ts_ctx,
            )
            .await
            .unwrap();
        assert_eq!(res["status"], "ok");
        assert_eq!(res["connector"], "sat-qq");
        assert_eq!(res["platform"], "satori");
        assert_eq!(
            sat_rw.sent_messages(),
            vec![("grp-ok".to_string(), "ts(Alice): hello".to_string())]
        );

        // 同连接器 IM -> IM 不重复加跨平台前缀
        let im_ctx = make_ctx(
            Platform::Im(ConnectorPlatform::Satori),
            Some(registry),
            Some(ImCallerOrigin {
                connector_id: "sat-qq".to_string(),
                platform: ConnectorPlatform::Satori,
                chat_kind: ChatKind::Group,
                chat_id: "grp-ok".to_string(),
                sender_id: "u1".to_string(),
            }),
        );
        tool.execute(
            json!({"msg": "same-conn", "connector": "sat-qq", "chat_id": "grp-ok"}),
            &im_ctx,
        )
        .await
        .unwrap();
        assert_eq!(
            sat_rw.sent_messages()[1],
            ("grp-ok".to_string(), "same-conn".to_string())
        );
    }
}
