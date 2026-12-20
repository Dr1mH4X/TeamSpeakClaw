//! TeamSpeakClaw OpenProtocol 配置与挂载入口（传输、限流与防抖由 `tsclient-rs::open_protocol` 托管）。

use tracing::{debug, warn};
use tsclient_rs::open_protocol::{
    fits_wire_budget, BotCommand, BotCommandList, ClientKind, OpenProtocolConfig,
    OpenProtocolEvent, OpenProtocolHandle, PeerIdentity, COMMANDS_PLUGIN, MAX_COMMAND_NAME_CHARS,
    MAX_PAYLOAD_BYTES,
};
use tsclient_rs::PluginCommandTarget;

use crate::config::AppConfig;

const REPLAY_COMMAND_ARGS: &str = "[秒数] [@昵称]";
const REPLAY_COMMAND_DESC: &str = "回放最近语音片段";
const TRIGGER_COMMAND_ARGS: &str = "<消息>";
const TRIGGER_COMMAND_DESC: &str = "触发机器人对话";

enum ParsedCandidate<'a> {
    Empty,
    Unsupported(&'a str),
    Oversized(&'a str),
    OverWireBudget { name: &'a str, bytes: usize },
    Valid { prefix: &'a str, name: &'a str },
}

fn split_single_prefix_command(raw: &str) -> Option<(&str, &str)> {
    let first = raw.chars().next()?;
    if !first.is_ascii_punctuation() {
        return None;
    }
    let (prefix, name) = raw.split_at(first.len_utf8());
    let first_name_char = name.chars().next()?;
    if !first_name_char.is_alphanumeric()
        || name.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some((prefix, name))
}

fn make_trigger_command(name: &str) -> BotCommand {
    BotCommand::new(name, TRIGGER_COMMAND_DESC).with_args(TRIGGER_COMMAND_ARGS)
}

fn make_replay_command(name: &str) -> BotCommand {
    BotCommand::new(name, REPLAY_COMMAND_DESC).with_args(REPLAY_COMMAND_ARGS)
}

fn command_list_fits_wire_budget(prefix: &str, commands: &[BotCommand]) -> bool {
    let wire_cmds: Vec<serde_json::Value> = commands
        .iter()
        .map(|cmd| {
            let mut item = serde_json::Map::new();
            item.insert("name".to_string(), serde_json::json!(cmd.name));
            if let Some(args) = &cmd.args {
                if !args.is_empty() {
                    item.insert("args".to_string(), serde_json::json!(args));
                }
            }
            if !cmd.desc.is_empty() {
                item.insert("desc".to_string(), serde_json::json!(cmd.desc));
            }
            serde_json::Value::Object(item)
        })
        .collect();
    let probe_json = serde_json::json!({
        "v": 1,
        "action": "list_ack",
        "command_prefix": prefix,
        "commands": wire_cmds,
    })
    .to_string();
    fits_wire_budget(
        COMMANDS_PLUGIN,
        &probe_json,
        PluginCommandTarget::Client,
        Some(u16::MAX as i32),
    )
}

fn probe_json_len(prefix: &str, cmd: &BotCommand) -> usize {
    let mut item = serde_json::Map::new();
    item.insert("name".to_string(), serde_json::json!(cmd.name));
    if let Some(args) = &cmd.args {
        if !args.is_empty() {
            item.insert("args".to_string(), serde_json::json!(args));
        }
    }
    if !cmd.desc.is_empty() {
        item.insert("desc".to_string(), serde_json::json!(cmd.desc));
    }
    serde_json::json!({
        "v": 1,
        "action": "list_ack",
        "command_prefix": prefix,
        "commands": [serde_json::Value::Object(item)],
    })
    .to_string()
    .len()
}

fn replay_supports_prefix(replay_prefix: &str, target_prefix: &str) -> bool {
    replay_prefix == target_prefix
        || matches!((replay_prefix, target_prefix), ("!", "/") | ("/", "!"))
}

fn parse_candidate<'a>(
    normalized: &'a str,
    make_cmd: impl FnOnce(&str) -> BotCommand,
) -> ParsedCandidate<'a> {
    let Some(first) = normalized.chars().next() else {
        return ParsedCandidate::Empty;
    };
    if first.is_ascii_punctuation() && normalized.len() == first.len_utf8() {
        return ParsedCandidate::Empty;
    }
    let Some((prefix, name)) = split_single_prefix_command(normalized) else {
        return ParsedCandidate::Unsupported(normalized);
    };
    if name.chars().count() > MAX_COMMAND_NAME_CHARS {
        return ParsedCandidate::Oversized(name);
    }
    let candidate = make_cmd(name);
    if !command_list_fits_wire_budget(prefix, std::slice::from_ref(&candidate)) {
        return ParsedCandidate::OverWireBudget {
            name,
            bytes: probe_json_len(prefix, &candidate),
        };
    }
    ParsedCandidate::Valid { prefix, name }
}

fn warn_skipped_candidates(source: &str, candidates: &[ParsedCandidate<'_>], limit: usize) {
    for candidate in candidates.iter().take(limit) {
        match candidate {
            ParsedCandidate::Empty | ParsedCandidate::Valid { .. } => {}
            ParsedCandidate::Unsupported(command) => {
                warn!(
                    source,
                    command, "Skip unsupported command entry for open protocol"
                );
            }
            ParsedCandidate::Oversized(command) => {
                warn!(
                    source,
                    command,
                    max_chars = MAX_COMMAND_NAME_CHARS,
                    "Skip oversized command entry for open protocol"
                );
            }
            ParsedCandidate::OverWireBudget { name, bytes } => {
                warn!(
                    source,
                    command = name,
                    bytes,
                    max_bytes = MAX_PAYLOAD_BYTES,
                    "Skip command entry exceeding open protocol wire budget"
                );
            }
        }
    }
}

fn build_command_list(config: &AppConfig) -> BotCommandList {
    let trigger_parsed: Vec<ParsedCandidate<'_>> = config
        .bot
        .trigger_prefixes
        .iter()
        .map(|raw| {
            // 与 resolve_ts_inbound + strip_trigger_prefix 对齐：入站消息先 trim，
            // 故含前导空白的前缀永远不命中；仅允许单个末尾空格（如 "!tsclaw "）。
            let normalized = if raw.trim().is_empty() {
                ""
            } else {
                raw.strip_suffix(' ').unwrap_or(raw)
            };
            parse_candidate(normalized, make_trigger_command)
        })
        .collect();

    let replay_parsed: Vec<ParsedCandidate<'_>> = if config.voice_replay.enabled {
        config
            .voice_replay
            .direct_commands
            .iter()
            .map(|raw| parse_candidate(raw.trim(), make_replay_command))
            .collect()
    } else {
        Vec::new()
    };

    let trigger_valid: Vec<(usize, &str, &str)> = trigger_parsed
        .iter()
        .enumerate()
        .filter_map(|(idx, c)| match c {
            ParsedCandidate::Valid { prefix, name } => Some((idx, *prefix, *name)),
            _ => None,
        })
        .collect();
    let replay_valid: Vec<(usize, &str, &str)> = replay_parsed
        .iter()
        .enumerate()
        .filter_map(|(idx, c)| match c {
            ParsedCandidate::Valid { prefix, name } => Some((idx, *prefix, *name)),
            _ => None,
        })
        .collect();

    // OpenProtocol v1 列表仅有一个 command_prefix；优先选出两者兼容且不重名的主命令组合。
    for &(t_idx, t_prefix, t_name) in &trigger_valid {
        for &(r_idx, r_prefix, r_name) in &replay_valid {
            if !replay_supports_prefix(r_prefix, t_prefix) || t_name == r_name {
                continue;
            }
            let cmds = vec![make_trigger_command(t_name), make_replay_command(r_name)];
            if command_list_fits_wire_budget(t_prefix, &cmds) {
                warn_skipped_candidates("bot.trigger_prefixes", &trigger_parsed, t_idx);
                warn_skipped_candidates("voice_replay.direct_commands", &replay_parsed, r_idx);
                return BotCommandList::new(cmds).with_prefix(t_prefix);
            }
        }
    }

    if let Some(&(r_idx, r_prefix, r_name)) = replay_valid.first() {
        warn_skipped_candidates("voice_replay.direct_commands", &replay_parsed, r_idx);
        if !trigger_valid.is_empty() {
            warn!(
                replay_prefix = r_prefix,
                replay_command = r_name,
                "Skip bot.trigger_prefixes for open protocol because no entry shares command_prefix without colliding with voice_replay"
            );
        } else {
            warn_skipped_candidates(
                "bot.trigger_prefixes",
                &trigger_parsed,
                trigger_parsed.len(),
            );
        }
        return BotCommandList::new(vec![make_replay_command(r_name)]).with_prefix(r_prefix);
    }

    if let Some(&(t_idx, t_prefix, t_name)) = trigger_valid.first() {
        warn_skipped_candidates("bot.trigger_prefixes", &trigger_parsed, t_idx);
        if config.voice_replay.enabled {
            warn_skipped_candidates(
                "voice_replay.direct_commands",
                &replay_parsed,
                replay_parsed.len(),
            );
        }
        return BotCommandList::new(vec![make_trigger_command(t_name)]).with_prefix(t_prefix);
    }

    warn_skipped_candidates(
        "bot.trigger_prefixes",
        &trigger_parsed,
        trigger_parsed.len(),
    );
    if config.voice_replay.enabled {
        warn_skipped_candidates(
            "voice_replay.direct_commands",
            &replay_parsed,
            replay_parsed.len(),
        );
    }
    BotCommandList::default()
}

pub fn build_open_protocol_config(config: &AppConfig) -> OpenProtocolConfig {
    let identity = PeerIdentity::new(ClientKind::Bot, "TeamSpeakClaw", env!("CARGO_PKG_VERSION"));
    OpenProtocolConfig::new(identity)
        .with_commands(build_command_list(config))
        .with_cache_peers(false)
        .with_server_announce_on_join(true)
}

pub fn attach_open_protocol(client: &tsclient_rs::Client, config: &AppConfig) {
    let handle = OpenProtocolHandle::attach(client, build_open_protocol_config(config));
    let mut rx = handle.subscribe();
    tokio::spawn(async move {
        while let Ok(event) = rx.recv().await {
            if let OpenProtocolEvent::SendFailed {
                plugin,
                target_id,
                error,
                ..
            } = event
            {
                debug!(plugin, target_id, error = %error, "OpenProtocol send failed");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use tsclient_rs::open_protocol::{
        OpenProtocolEngine, CAP_CHAT_SLASH_COMMANDS, COMMANDS_PLUGIN, MAX_COMMAND_ARGS_CHARS,
        MAX_COMMAND_DESC_CHARS,
    };
    use tsclient_rs::PluginCommandEvent;

    use super::*;

    #[test]
    fn capabilities_and_commands_reflect_config() {
        let mut config = AppConfig::default();
        config.headless.stt.enabled = false;
        config.headless.tts.enabled = false;
        config.llm.omni_model = false;
        config.voice_replay.enabled = false;
        config.bot.trigger_prefixes = vec![];
        config.music_backend = None;

        let t0 = Instant::now();
        let disabled = OpenProtocolEngine::new(build_open_protocol_config(&config), t0);
        assert!(disabled.effective_identity().capabilities.is_empty());
        let disabled_list = disabled.local_commands().expect("commands configured");
        assert!(disabled_list.commands.is_empty());
        assert_eq!(disabled_list.command_prefix, None);

        config.bot.trigger_prefixes = AppConfig::default().bot.trigger_prefixes;
        let trigger_only = OpenProtocolEngine::new(build_open_protocol_config(&config), t0);
        assert!(trigger_only
            .effective_identity()
            .has_capability(CAP_CHAT_SLASH_COMMANDS));
        let trigger_list = trigger_only.local_commands().expect("commands configured");
        assert_eq!(trigger_list.command_prefix.as_deref(), Some("!"));
        let trigger_names: Vec<_> = trigger_list
            .commands
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(trigger_names, vec!["tsclaw"]);
        let prefix = trigger_list.command_prefix.as_deref().expect("prefix");
        let name = trigger_list.commands[0].name.as_str();
        let decision =
            crate::router::resolve_ts_inbound(&format!("{prefix}{name} 你好"), 2, 7, &config.bot)
                .expect("trigger decision");
        assert!(decision.should_trigger_llm);
        assert_eq!(decision.text, "你好");

        config.voice_replay.enabled = true;
        config.music_backend = Some(crate::config::MusicBackendConfig {
            backend: "ts3audiobot".to_string(),
            base_url: String::new(),
            musicbot_name: String::new(),
        });
        let enabled = OpenProtocolEngine::new(build_open_protocol_config(&config), t0);
        assert!(enabled
            .effective_identity()
            .has_capability(CAP_CHAT_SLASH_COMMANDS));
        assert!(!enabled.effective_identity().has_capability("audio:stereo"));

        let list = enabled.local_commands().expect("commands configured");
        let names: Vec<_> = list.commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["tsclaw", "replay"]);
        assert_eq!(list.command_prefix.as_deref(), Some("!"));
        let prefix = list.command_prefix.as_deref().expect("prefix");
        let trigger_decision = crate::router::resolve_ts_inbound(
            &format!("{prefix}{} 你好", list.commands[0].name),
            2,
            7,
            &config.bot,
        )
        .expect("trigger decision");
        assert!(trigger_decision.should_trigger_llm);
        assert_eq!(trigger_decision.text, "你好");
        assert!(crate::tools::voice_replay::parse_direct_command(
            &format!("{prefix}{}", list.commands[1].name),
            &config.voice_replay.direct_commands,
        )
        .is_some());
        for cmd in &list.commands {
            assert!(cmd.name.chars().count() <= MAX_COMMAND_NAME_CHARS);
            if let Some(args) = &cmd.args {
                assert!(args.chars().count() <= MAX_COMMAND_ARGS_CHARS);
            }
            assert!(cmd.desc.chars().count() <= MAX_COMMAND_DESC_CHARS);
        }

        config.bot.trigger_prefixes = vec![];
        let replay_only = OpenProtocolEngine::new(build_open_protocol_config(&config), t0);
        let replay_list = replay_only.local_commands().expect("commands configured");
        let replay_names: Vec<_> = replay_list
            .commands
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(replay_names, vec!["replay"]);
        assert_eq!(replay_list.command_prefix.as_deref(), Some("!"));
    }

    #[test]
    fn commands_pick_first_non_empty_and_skip_invalid_entries() {
        let mut config = AppConfig::default();
        config.bot.trigger_prefixes = vec![];
        config.voice_replay.enabled = true;
        config.voice_replay.direct_commands =
            vec!["!".into(), "  /  ".into(), "!回放".into(), "!replay".into()];
        let list = build_command_list(&config);
        assert_eq!(list.command_prefix.as_deref(), Some("!"));
        assert_eq!(
            list.commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["回放"]
        );

        config.voice_replay.direct_commands = vec![
            "replay".into(),
            "! replay".into(),
            "!!replay".into(),
            "!!!!!!!!!replay".into(),
            "!replay extra".into(),
            format!("!{}", "a".repeat(MAX_COMMAND_NAME_CHARS + 5)),
        ];
        let rejected = build_command_list(&config);
        assert!(rejected.commands.is_empty());
        assert_eq!(rejected.command_prefix, None);

        config.voice_replay.direct_commands =
            vec!["replay".into(), "! replay".into(), "?回放".into()];
        let custom = build_command_list(&config);
        let prefix = custom.command_prefix.as_deref().expect("prefix");
        let name = custom.commands[0].name.as_str();
        assert_eq!(prefix, "?");
        assert_eq!(name, "回放");
        assert!(crate::tools::voice_replay::parse_direct_command(
            &format!("{prefix}{name}"),
            &config.voice_replay.direct_commands,
        )
        .is_some());

        config.voice_replay.enabled = false;
        config.bot.trigger_prefixes = vec![
            "".into(),
            "   ".into(),
            "!".into(),
            "! ".into(),
            "tsclaw".into(),
            " !tsclaw".into(),
            "!tsclaw  ".into(),
            "!!tsclaw".into(),
            "!ts claw".into(),
            "!ts\x07claw".into(),
            format!("!{}", "a".repeat(MAX_COMMAND_NAME_CHARS + 5)),
        ];
        let trigger_rejected = build_command_list(&config);
        assert!(trigger_rejected.commands.is_empty());
        assert_eq!(trigger_rejected.command_prefix, None);

        for accepted in ["!tsclaw ", "@TSClaw", "?小助手"] {
            config.bot.trigger_prefixes = vec![accepted.into()];
            let built = build_command_list(&config);
            let prefix = built.command_prefix.as_deref().expect("prefix");
            let name = built.commands[0].name.as_str();
            let decision = crate::router::resolve_ts_inbound(
                &format!("{prefix}{name} 你好"),
                2,
                7,
                &config.bot,
            )
            .expect("trigger decision");
            assert!(decision.should_trigger_llm, "accepted={accepted}");
            assert_eq!(decision.text, "你好", "accepted={accepted}");
        }
    }

    #[test]
    fn commands_reconcile_trigger_and_replay_prefixes() {
        let mut config = AppConfig::default();
        config.voice_replay.enabled = true;

        config.bot.trigger_prefixes = vec!["@TSClaw".into(), "!tsclaw".into()];
        config.voice_replay.direct_commands = vec!["!replay".into()];
        let list = build_command_list(&config);
        assert_eq!(list.command_prefix.as_deref(), Some("!"));
        assert_eq!(
            list.commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["tsclaw", "replay"]
        );

        config.bot.trigger_prefixes = vec!["/tsclaw".into()];
        config.voice_replay.direct_commands = vec!["!replay".into()];
        let slash_list = build_command_list(&config);
        assert_eq!(slash_list.command_prefix.as_deref(), Some("/"));
        assert_eq!(
            slash_list
                .commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["tsclaw", "replay"]
        );
        let d = crate::router::resolve_ts_inbound("/tsclaw 你好", 2, 7, &config.bot)
            .expect("slash trigger decision");
        assert!(d.should_trigger_llm);
        assert_eq!(d.text, "你好");
        assert!(crate::tools::voice_replay::parse_direct_command(
            "/replay",
            &config.voice_replay.direct_commands,
        )
        .is_some());

        config.bot.trigger_prefixes = vec!["!tsclaw".into()];
        config.voice_replay.direct_commands = vec!["/replay".into()];
        let bang_list = build_command_list(&config);
        assert_eq!(bang_list.command_prefix.as_deref(), Some("!"));
        assert_eq!(
            bang_list
                .commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["tsclaw", "replay"]
        );

        config.bot.trigger_prefixes = vec!["?ask".into()];
        config.voice_replay.direct_commands = vec!["!replay".into(), "?回放".into()];
        let custom_shared = build_command_list(&config);
        assert_eq!(custom_shared.command_prefix.as_deref(), Some("?"));
        assert_eq!(
            custom_shared
                .commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["ask", "回放"]
        );

        config.bot.trigger_prefixes = vec!["!replay".into(), "!bot".into()];
        config.voice_replay.direct_commands = vec!["!replay".into()];
        let avoided_collision = build_command_list(&config);
        assert_eq!(avoided_collision.command_prefix.as_deref(), Some("!"));
        assert_eq!(
            avoided_collision
                .commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["bot", "replay"]
        );

        config.bot.trigger_prefixes = vec!["!replay".into()];
        config.voice_replay.direct_commands = vec!["!replay".into()];
        let only_replay_on_collision = build_command_list(&config);
        assert_eq!(
            only_replay_on_collision.command_prefix.as_deref(),
            Some("!")
        );
        assert_eq!(
            only_replay_on_collision
                .commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["replay"]
        );

        config.bot.trigger_prefixes = vec!["@TSClaw".into()];
        config.voice_replay.direct_commands = vec!["!replay".into()];
        let disjoint_at = build_command_list(&config);
        assert_eq!(disjoint_at.command_prefix.as_deref(), Some("!"));
        assert_eq!(
            disjoint_at
                .commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["replay"]
        );

        config.bot.trigger_prefixes = vec!["!tsclaw".into()];
        config.voice_replay.direct_commands = vec!["?回放".into()];
        let disjoint_q = build_command_list(&config);
        assert_eq!(disjoint_q.command_prefix.as_deref(), Some("?"));
        assert_eq!(
            disjoint_q
                .commands
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["回放"]
        );
    }

    #[test]
    fn list_req_emits_prefix_when_enabled_and_empty_when_disabled() {
        let mut config = AppConfig::default();
        config.voice_replay.enabled = true;
        config.voice_replay.direct_commands = vec!["!replay".into()];

        let t0 = Instant::now();
        let mut engine = OpenProtocolEngine::new(build_open_protocol_config(&config), t0);
        let connect_eff = engine.on_connected(1, 1, t0);
        assert_eq!(connect_eff.outbound.len(), 2);
        assert_eq!(
            connect_eff.outbound[1].target,
            tsclient_rs::PluginCommandTarget::Server
        );
        assert!(connect_eff.outbound[1].data.contains(r#""noreply":true"#));

        let req = PluginCommandEvent {
            name: COMMANDS_PLUGIN.to_string(),
            data: r#"{"v":1,"action":"list_req"}"#.to_string(),
            invoker_id: 42,
            invoker_name: "Alice".to_string(),
            invoker_uid: "uid_alice".to_string(),
        };
        let eff = engine.on_plugin_command(&req, None, t0);
        assert_eq!(eff.outbound.len(), 1);
        let parsed: serde_json::Value =
            serde_json::from_str(&eff.outbound[0].data).expect("parse list_ack");
        assert_eq!(parsed["v"], 1);
        assert_eq!(parsed["action"], "list_ack");
        assert_eq!(parsed["command_prefix"], "!");
        assert_eq!(parsed["commands"][0]["name"], "tsclaw");
        assert_eq!(parsed["commands"][1]["name"], "replay");

        config.voice_replay.enabled = false;
        config.bot.trigger_prefixes = vec!["!tsclaw".into()];
        let mut trigger_only = OpenProtocolEngine::new(build_open_protocol_config(&config), t0);
        trigger_only.on_connected(1, 1, t0);
        let trigger_eff = trigger_only.on_plugin_command(&req, None, t0);
        assert_eq!(trigger_eff.outbound.len(), 1);
        let trigger_parsed: serde_json::Value =
            serde_json::from_str(&trigger_eff.outbound[0].data).expect("parse trigger list_ack");
        assert_eq!(trigger_parsed["command_prefix"], "!");
        assert_eq!(trigger_parsed["commands"].as_array().map(Vec::len), Some(1));
        assert_eq!(trigger_parsed["commands"][0]["name"], "tsclaw");

        config.bot.trigger_prefixes = vec![];
        let mut disabled = OpenProtocolEngine::new(build_open_protocol_config(&config), t0);
        disabled.on_connected(1, 1, t0);
        let disabled_eff = disabled.on_plugin_command(&req, None, t0);
        assert_eq!(disabled_eff.outbound.len(), 1);
        let disabled_parsed: serde_json::Value =
            serde_json::from_str(&disabled_eff.outbound[0].data).expect("parse disabled list_ack");
        assert!(disabled_parsed.get("command_prefix").is_none());
        assert_eq!(disabled_parsed["commands"], serde_json::json!([]));
    }
}
