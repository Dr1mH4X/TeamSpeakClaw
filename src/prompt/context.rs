//! 运行期上下文快照：调用者、在线名单等易变事实按命名有序字段拼成一段文本，
//! 由 `LlmEngine` 放进本回合的 user 消息，不进入 system 提示词。

use crate::config::im::ImCallerOrigin;

/// 字段位置：数值升序拼接，同序按名字升序
pub mod field_order {
    pub const CALLER: i32 = 100;
    pub const TIME: i32 = 150;
    pub const ONLINE: i32 = 200;
    pub const MEMORY: i32 = 300;
}

/// 格式化当前本地时间快照（分钟精度含时区偏移）
pub fn format_local_now() -> String {
    chrono::Local::now()
        .format("Now: %Y-%m-%dT%H:%M%:z")
        .to_string()
}

fn optional_non_empty(text: Option<&str>) -> &str {
    text.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("")
}

/// 有序命名字段集合：文本为空的字段被丢弃，其余按 `(order, name)` 升序以换行拼接
#[derive(Default)]
pub struct RuntimeContext {
    fields: Vec<(&'static str, i32, String)>,
}

impl RuntimeContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn field(mut self, name: &'static str, order: i32, text: impl Into<String>) -> Self {
        self.fields.push((name, order, text.into()));
        self
    }

    pub fn render(&self) -> String {
        let mut ordered: Vec<&(&'static str, i32, String)> = self.fields.iter().collect();
        ordered.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(right.0)));
        ordered
            .into_iter()
            .map(|(_, _, text)| text.as_str())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// TeamSpeak 调用者与在线名单快照；`online` 是 `list_clients_json` 的 JSON 数组文本
#[cfg(test)]
pub fn ts_context(invoker_name: &str, clid: u32, channel_id: u64, online: &str) -> String {
    ts_context_with_extras(invoker_name, clid, channel_id, online, None, None)
}

/// TeamSpeak 运行期上下文快照，支持可选的本地时间与记忆字段
pub fn ts_context_with_extras(
    invoker_name: &str,
    clid: u32,
    channel_id: u64,
    online: &str,
    local_now: Option<&str>,
    memory: Option<&str>,
) -> String {
    RuntimeContext::new()
        .field(
            "invoker",
            field_order::CALLER,
            format!(
                r#"invoker: {{"name":"{invoker_name}","clid":{clid},"channel_id":{channel_id}}}"#
            ),
        )
        .field("time", field_order::TIME, optional_non_empty(local_now))
        .field("online", field_order::ONLINE, format!("Online: {online}"))
        .field("memory", field_order::MEMORY, optional_non_empty(memory))
        .render()
}

/// 外部 IM 连接器调用者与（可选的）TeamSpeak 在线名单快照
#[cfg(test)]
pub fn im_context(origin: &ImCallerOrigin, sender_name: &str, online: &str) -> String {
    im_context_with_extras(origin, sender_name, online, None, None)
}

/// 外部 IM 连接器运行期上下文快照，支持可选的本地时间与记忆字段
pub fn im_context_with_extras(
    origin: &ImCallerOrigin,
    sender_name: &str,
    online: &str,
    local_now: Option<&str>,
    memory: Option<&str>,
) -> String {
    let caller = format!(
        "User: {sender_name} (platform: {}, connector: {}, sender_id: {}, chat_kind: {}, chat_id: {})",
        origin.platform.as_str(),
        origin.connector_id,
        origin.sender_id,
        origin.chat_kind.as_str(),
        origin.chat_id,
    );
    let online = if online.is_empty() {
        String::new()
    } else {
        format!("Online: {online}")
    };
    RuntimeContext::new()
        .field("caller", field_order::CALLER, caller)
        .field("time", field_order::TIME, optional_non_empty(local_now))
        .field("online", field_order::ONLINE, online)
        .field("memory", field_order::MEMORY, optional_non_empty(memory))
        .render()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ChatKind, ConnectorPlatform};

    #[test]
    fn field_order_constants_satisfy_caller_time_online_memory_order() {
        assert_eq!(field_order::CALLER, 100);
        assert_eq!(field_order::TIME, 150);
        assert_eq!(field_order::ONLINE, 200);
        assert_eq!(field_order::MEMORY, 300);
        const {
            assert!(field_order::CALLER < field_order::TIME);
            assert!(field_order::TIME < field_order::ONLINE);
            assert!(field_order::ONLINE < field_order::MEMORY);
        }
    }

    #[test]
    fn fields_render_in_order_and_empty_fields_are_dropped() {
        let rendered = RuntimeContext::new()
            .field("memory", field_order::MEMORY, "Memory: fact")
            .field("online", field_order::ONLINE, "Online: []")
            .field("time", field_order::TIME, "Now: 2026-12-26T15:30+08:00")
            .field("invoker", field_order::CALLER, "invoker: {}")
            .field("note", 175, "")
            .render();
        assert_eq!(
            rendered,
            "invoker: {}\nNow: 2026-12-26T15:30+08:00\nOnline: []\nMemory: fact"
        );
    }

    #[test]
    fn format_local_now_matches_iso_minute_with_offset() {
        let formatted = format_local_now();
        let rest = formatted
            .strip_prefix("Now: ")
            .expect("must start with 'Now: '");
        assert_eq!(rest.len(), 22, "unexpected timestamp format: {formatted}");
        assert_eq!(&rest[10..11], "T", "{formatted}");
        let rfc3339 = format!("{}:00{}", &rest[..16], &rest[16..]);
        assert!(
            chrono::DateTime::parse_from_rfc3339(&rfc3339).is_ok(),
            "not valid RFC3339 minute precision: {formatted}"
        );
    }

    #[test]
    fn ts_context_keeps_the_invoker_snapshot_on_one_line() {
        let rendered = ts_context("alice", 7, 42, r#"[{"name":"alice"}]"#);
        assert_eq!(
            rendered,
            "invoker: {\"name\":\"alice\",\"clid\":7,\"channel_id\":42}\nOnline: [{\"name\":\"alice\"}]"
        );
    }

    #[test]
    fn ts_context_with_extras_orders_fields_and_omits_empty_extras() {
        let base = ts_context("alice", 7, 42, r#"[{"name":"alice"}]"#);
        assert_eq!(
            ts_context_with_extras("alice", 7, 42, r#"[{"name":"alice"}]"#, None, None),
            base
        );
        assert_eq!(
            ts_context_with_extras(
                "alice",
                7,
                42,
                r#"[{"name":"alice"}]"#,
                Some(""),
                Some("  \n\t "),
            ),
            base
        );

        let full = ts_context_with_extras(
            "alice",
            7,
            42,
            r#"[{"name":"alice"}]"#,
            Some("Now: 2026-12-26T15:30+08:00"),
            Some("Memory:\n[Channel]\n- note"),
        );
        assert_eq!(
            full,
            "invoker: {\"name\":\"alice\",\"clid\":7,\"channel_id\":42}\nNow: 2026-12-26T15:30+08:00\nOnline: [{\"name\":\"alice\"}]\nMemory:\n[Channel]\n- note"
        );
    }

    #[test]
    fn im_context_renders_connector_origin_and_omits_absent_online_list() {
        let group_origin = ImCallerOrigin {
            connector_id: "tg-main".to_string(),
            platform: ConnectorPlatform::Telegram,
            chat_kind: ChatKind::Group,
            chat_id: "-10020002".to_string(),
            sender_id: "10001".to_string(),
        };
        assert_eq!(
            im_context(&group_origin, "bob", ""),
            "User: bob (platform: telegram, connector: tg-main, sender_id: 10001, chat_kind: group, chat_id: -10020002)"
        );

        let dm_origin = ImCallerOrigin {
            connector_id: "satori-qq".to_string(),
            platform: ConnectorPlatform::Satori,
            chat_kind: ChatKind::Private,
            chat_id: "private:u-1".to_string(),
            sender_id: "u-1".to_string(),
        };
        assert_eq!(
            im_context(&dm_origin, "bob", r#"[{"name":"alice"}]"#),
            "User: bob (platform: satori, connector: satori-qq, sender_id: u-1, chat_kind: private, chat_id: private:u-1)\nOnline: [{\"name\":\"alice\"}]"
        );
    }

    #[test]
    fn im_context_with_extras_orders_fields_and_omits_empty_or_whitespace_extras() {
        let origin = ImCallerOrigin {
            connector_id: "tg-main".to_string(),
            platform: ConnectorPlatform::Telegram,
            chat_kind: ChatKind::Group,
            chat_id: "-10020002".to_string(),
            sender_id: "10001".to_string(),
        };
        let base_no_online = im_context(&origin, "bob", "");
        assert_eq!(
            im_context_with_extras(&origin, "bob", "", None, None),
            base_no_online
        );
        assert_eq!(
            im_context_with_extras(&origin, "bob", "", Some(""), Some("   ")),
            base_no_online
        );

        // 无 online 时不留空行
        assert_eq!(
            im_context_with_extras(
                &origin,
                "bob",
                "",
                Some("Now: 2026-12-26T15:30+08:00"),
                Some("Memory: prefers concise replies"),
            ),
            "User: bob (platform: telegram, connector: tg-main, sender_id: 10001, chat_kind: group, chat_id: -10020002)\nNow: 2026-12-26T15:30+08:00\nMemory: prefers concise replies"
        );

        // 全字段顺序 CALLER < TIME < ONLINE < MEMORY
        assert_eq!(
            im_context_with_extras(
                &origin,
                "bob",
                r#"[{"name":"alice"}]"#,
                Some("Now: 2026-12-26T15:30+08:00"),
                Some("Memory: prefers concise replies"),
            ),
            "User: bob (platform: telegram, connector: tg-main, sender_id: 10001, chat_kind: group, chat_id: -10020002)\nNow: 2026-12-26T15:30+08:00\nOnline: [{\"name\":\"alice\"}]\nMemory: prefers concise replies"
        );
    }
}
