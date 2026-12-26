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
        "Poke a TS client."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "clid": { "type": "integer" },
                "msg": { "type": "string" }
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

fn check_im_send_scope(
    ctx: &UnifiedExecutionContext,
    is_admin: bool,
    connector_id: &str,
    chat_id: &str,
) -> Result<()> {
    if is_admin {
        return Ok(());
    }
    match ctx.platform {
        Platform::TeamSpeak => {
            anyhow::bail!("Cross-platform IM outbound via send_message requires admin permission");
        }
        Platform::Im(_) => {
            let matches_origin = ctx.im_origin.as_ref().is_some_and(|origin| {
                origin.connector_id == connector_id && origin.chat_id == chat_id
            });
            if !matches_origin {
                anyhow::bail!(
                    "Non-admin callers can only send IM messages to the current origin chat"
                );
            }
            Ok(())
        }
    }
}

fn check_ts_send_scope(
    ctx: &UnifiedExecutionContext,
    is_admin: bool,
    mode: &str,
    target_clid: Option<u32>,
) -> Result<()> {
    if is_admin {
        return Ok(());
    }
    if matches!(ctx.platform, Platform::Im(_)) {
        anyhow::bail!("Sending messages to TeamSpeak from an IM session requires admin permission");
    }
    match mode {
        "channel" => {
            if !matches!(ctx.reply_target_mode, 2 | 3) {
                anyhow::bail!(
                    "Non-admin callers can only send channel messages from a channel session"
                );
            }
            Ok(())
        }
        "private" => {
            if target_clid != Some(ctx.caller_id) {
                anyhow::bail!("Non-admin callers can only send private messages to themselves");
            }
            Ok(())
        }
        "server" => {
            anyhow::bail!("Sending server-wide broadcast messages requires admin permission");
        }
        _ => Ok(()),
    }
}

#[async_trait]
impl Tool for SendMessage {
    fn name(&self) -> &'static str {
        "send_message"
    }

    fn description(&self) -> &'static str {
        if self.writable_connectors.is_empty() {
            "Send text to TeamSpeak (non-admin: current session)."
        } else {
            "Send text to TS (mode) or writable IM (connector+chat_id; non-admin: origin)."
        }
    }

    fn parameters(&self) -> Value {
        if self.writable_connectors.is_empty() {
            return json!({
                "type": "object",
                "properties": {
                    "msg": { "type": "string" },
                    "mode": {
                        "type": "string",
                        "enum": ["private", "channel", "server"]
                    },
                    "clid": {
                        "type": "integer",
                        "description": "Required for private."
                    }
                },
                "required": ["msg", "mode"]
            });
        }

        json!({
            "type": "object",
            "properties": {
                "msg": { "type": "string" },
                "mode": {
                    "type": "string",
                    "enum": ["private", "channel", "server"],
                    "description": "TS mode; not with connector."
                },
                "clid": {
                    "type": "integer",
                    "description": "Required for private."
                },
                "connector": {
                    "type": "string",
                    "enum": self.writable_connectors,
                    "description": "IM ID; not with mode."
                },
                "chat_id": {
                    "type": "string",
                    "description": "Required with connector."
                }
            },
            "required": ["msg"]
        })
    }

    async fn execute(&self, args: Value, ctx: &UnifiedExecutionContext) -> Result<Value> {
        let msg = required_message(&args, "msg")?;
        let mode = optional_non_empty_str(&args, "mode");
        let connector = optional_non_empty_str(&args, "connector");
        let is_admin = ctx.gate.has_admin_override(ctx.caller_identity());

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
                check_im_send_scope(ctx, is_admin, connector_id, chat_id)?;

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
                let (targetmode, target) = match mode {
                    "private" => {
                        let clid = required_u32(&args, "clid")?;
                        check_ts_send_scope(ctx, is_admin, mode, Some(clid))?;
                        (1, clid)
                    }
                    "channel" => {
                        check_ts_send_scope(ctx, is_admin, mode, None)?;
                        (2, 0)
                    }
                    "server" => {
                        check_ts_send_scope(ctx, is_admin, mode, None)?;
                        (3, 0)
                    }
                    _ => {
                        return Err(anyhow::anyhow!(
                            "Invalid mode '{}', must be private, channel, or server",
                            mode
                        ));
                    }
                };

                let ts_adapter = unified_ts_adapter(ctx)?;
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

    fn admin_gate() -> Arc<PermissionGate> {
        let acl = AclConfig::parse_str(
            r#"
[admin]
uids = ["admin-uid"]
"#,
        )
        .unwrap();
        Arc::new(PermissionGate::new(acl))
    }

    fn make_ctx(
        platform: Platform,
        connectors: Option<Arc<ConnectorRegistry>>,
        im_origin: Option<ImCallerOrigin>,
        is_admin: bool,
        reply_target_mode: u8,
    ) -> UnifiedExecutionContext {
        let (caller_uid, caller_im_role) = match (platform, is_admin) {
            (Platform::TeamSpeak, true) => ("admin-uid".to_string(), None),
            (Platform::TeamSpeak, false) => ("guest-uid".to_string(), None),
            (Platform::Im(_), true) => (String::new(), Some("admin".to_string())),
            (Platform::Im(_), false) => (String::new(), None),
        };
        UnifiedExecutionContext {
            platform,
            ts_adapter: None,
            connectors,
            caller_id: 7,
            caller_uid,
            caller_name: "Alice".to_string(),
            caller_groups: vec![],
            caller_channel_group_id: 0,
            caller_im_role,
            reply_target_mode,
            im_origin,
            gate: admin_gate(),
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
    async fn admin_send_message_enforces_mutually_exclusive_target_and_writable_allowlist() {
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
        rw_cfg.allowed_chats = vec!["grp-ok".to_string(), "grp-other".to_string()];

        let tool = SendMessage::new(&[ro_cfg.clone(), rw_cfg.clone()]);
        let registry = Arc::new(
            ConnectorRegistry::new(vec![(ro_cfg, tg_ro.clone()), (rw_cfg, sat_rw.clone())])
                .unwrap(),
        );
        let ts_admin = make_ctx(Platform::TeamSpeak, Some(registry.clone()), None, true, 2);

        // 同时指定 mode 与 connector -> 报错
        let err = tool
            .execute(
                json!({"msg": "hi", "mode": "channel", "connector": "sat-qq", "chat_id": "grp-ok"}),
                &ts_admin,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("mutually exclusive"));

        // 未指定任何目标 -> 报错
        let err = tool
            .execute(json!({"msg": "hi"}), &ts_admin)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Missing target"));

        // 目标连接器 writable = false -> fail-closed 拦截（即使管理员）
        let err = tool
            .execute(
                json!({"msg": "hi", "connector": "tg-ro", "chat_id": "-1001"}),
                &ts_admin,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not writable"));
        assert!(tg_ro.sent_messages().is_empty());

        // chat_id 不在 allowed_chats -> fail-closed 拦截（即使管理员）
        let err = tool
            .execute(
                json!({"msg": "leak", "connector": "sat-qq", "chat_id": "grp-unauthorized"}),
                &ts_admin,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        assert!(sat_rw.sent_messages().is_empty());

        // 管理员 TS -> IM 合法出站带来源前缀
        let res = tool
            .execute(
                json!({"msg": "hello", "connector": "sat-qq", "chat_id": "grp-ok"}),
                &ts_admin,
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

        // 管理员 IM -> 同连接器不同会话允许
        let im_admin = make_ctx(
            Platform::Im(ConnectorPlatform::Satori),
            Some(registry),
            Some(ImCallerOrigin {
                connector_id: "sat-qq".to_string(),
                platform: ConnectorPlatform::Satori,
                chat_kind: ChatKind::Group,
                chat_id: "grp-ok".to_string(),
                sender_id: "u1".to_string(),
            }),
            true,
            0,
        );
        tool.execute(
            json!({"msg": "cross-chat", "connector": "sat-qq", "chat_id": "grp-other"}),
            &im_admin,
        )
        .await
        .unwrap();
        assert_eq!(
            sat_rw.sent_messages()[1],
            ("grp-other".to_string(), "cross-chat".to_string())
        );

        // 管理员 TS 广播 / 私聊他人通过范围校验（无 ts_adapter 时才报 adapter 缺失，而非权限拒绝）
        for args in [
            json!({"msg": "broadcast", "mode": "server"}),
            json!({"msg": "dm", "mode": "private", "clid": 99}),
        ] {
            let err = tool.execute(args, &ts_admin).await.unwrap_err().to_string();
            assert!(err.contains("TeamSpeak adapter not available"), "{err}");
        }
    }

    #[tokio::test]
    async fn non_admin_send_message_is_strictly_scoped_to_current_session() {
        let tg_rw = Arc::new(MockConnector::new(
            "tg-main",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let mut tg_cfg = ImConnectorConfig::test_telegram("tg-main");
        tg_cfg.enabled = true;
        tg_cfg.writable = true;
        tg_cfg.allowed_chats = vec!["-1001".to_string(), "-1002".to_string()];

        let sat_rw = Arc::new(MockConnector::new(
            "sat-qq",
            ConnectorPlatform::Satori,
            ConnectorState::Connected,
        ));
        let mut sat_cfg = ImConnectorConfig::test_satori("sat-qq");
        sat_cfg.enabled = true;
        sat_cfg.writable = true;
        sat_cfg.allowed_chats = vec!["grp-ok".to_string()];

        let tool = SendMessage::new(&[tg_cfg.clone(), sat_cfg.clone()]);
        let registry = Arc::new(
            ConnectorRegistry::new(vec![(tg_cfg, tg_rw.clone()), (sat_cfg, sat_rw.clone())])
                .unwrap(),
        );

        // 1. Non-admin on TS in channel session (reply_target_mode = 2)
        let ts_channel_user = make_ctx(Platform::TeamSpeak, Some(registry.clone()), None, false, 2);
        // Channel & private-to-self pass scope check (proceed to adapter lookup)
        assert!(check_ts_send_scope(&ts_channel_user, false, "channel", None).is_ok());
        assert!(check_ts_send_scope(&ts_channel_user, false, "private", Some(7)).is_ok());
        let err = tool
            .execute(json!({"msg": "ok", "mode": "channel"}), &ts_channel_user)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("TeamSpeak adapter not available"), "{err}");
        let err = tool
            .execute(
                json!({"msg": "self", "mode": "private", "clid": 7}),
                &ts_channel_user,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("TeamSpeak adapter not available"), "{err}");

        // Server broadcast denied
        let err = tool
            .execute(json!({"msg": "all", "mode": "server"}), &ts_channel_user)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("admin permission"), "{err}");

        // Private to another clid denied
        let err = tool
            .execute(
                json!({"msg": "other", "mode": "private", "clid": 99}),
                &ts_channel_user,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("themselves"), "{err}");

        // Cross-platform IM outbound denied
        let err = tool
            .execute(
                json!({"msg": "cross", "connector": "sat-qq", "chat_id": "grp-ok"}),
                &ts_channel_user,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("admin permission"), "{err}");
        assert!(sat_rw.sent_messages().is_empty());

        // 2. Non-admin on TS in server reply mode (reply_target_mode = 3): channel allowed, server denied
        let ts_server_mode_user =
            make_ctx(Platform::TeamSpeak, Some(registry.clone()), None, false, 3);
        assert!(check_ts_send_scope(&ts_server_mode_user, false, "channel", None).is_ok());
        assert!(check_ts_send_scope(&ts_server_mode_user, false, "server", None).is_err());

        // 3. Non-admin on TS in private session (reply_target_mode = 1): private-to-self allowed, channel denied
        let ts_private_user = make_ctx(Platform::TeamSpeak, Some(registry.clone()), None, false, 1);
        assert!(check_ts_send_scope(&ts_private_user, false, "private", Some(7)).is_ok());
        let err = tool
            .execute(json!({"msg": "leak", "mode": "channel"}), &ts_private_user)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("channel session"), "{err}");

        // 4. Non-admin on IM: same origin allowed; cross-chat, cross-connector, and TS denied
        let im_user = make_ctx(
            Platform::Im(ConnectorPlatform::Telegram),
            Some(registry),
            Some(ImCallerOrigin {
                connector_id: "tg-main".to_string(),
                platform: ConnectorPlatform::Telegram,
                chat_kind: ChatKind::Group,
                chat_id: "-1001".to_string(),
                sender_id: "u1".to_string(),
            }),
            false,
            0,
        );

        let res = tool
            .execute(
                json!({"msg": "same-origin", "connector": "tg-main", "chat_id": "-1001"}),
                &im_user,
            )
            .await
            .unwrap();
        assert_eq!(res["status"], "ok");
        assert_eq!(
            tg_rw.sent_messages(),
            vec![("-1001".to_string(), "same-origin".to_string())]
        );

        let err = tool
            .execute(
                json!({"msg": "other-chat", "connector": "tg-main", "chat_id": "-1002"}),
                &im_user,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("current origin chat"), "{err}");

        let err = tool
            .execute(
                json!({"msg": "other-conn", "connector": "sat-qq", "chat_id": "grp-ok"}),
                &im_user,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("current origin chat"), "{err}");
        assert!(sat_rw.sent_messages().is_empty());

        let err = tool
            .execute(json!({"msg": "to-ts", "mode": "channel"}), &im_user)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("admin permission"), "{err}");
    }
}
