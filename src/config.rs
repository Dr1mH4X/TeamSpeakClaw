pub mod acl;
pub mod bot;
pub mod headless;
pub mod im;
pub mod llm;
pub mod logging;
pub mod mcp;
pub mod memory;
pub mod music_backend;
pub mod schedule;
pub mod voice_replay;
pub mod web_search;
pub use acl::AclConfig;
pub use bot::BotConfig;
pub use headless::HeadlessConfig;
pub use im::{ChatKind, ConnectorPlatform, ImConnectorConfig};
pub use llm::LlmConfig;
pub use logging::LogConfig;
pub use mcp::{McpServerConfig, McpTransport};
pub use memory::MemoryConfig;
pub use music_backend::MusicBackendConfig;
pub use schedule::ScheduleConfig;
pub use voice_replay::VoiceReplayConfig;
pub use web_search::WebSearchConfig;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::config::music_backend::VALID_BACKENDS;
use tracing::warn;

/// bot.default_reply_mode 字符串 → TS target_mode 数字（private=1/channel=2/server=3）
pub(crate) fn reply_target_mode(mode: &str) -> i32 {
    match mode {
        "channel" => 2,
        "server" => 3,
        _ => 1,
    }
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_dir() -> PathBuf {
    exe_dir().join("config")
}

/// 持久化数据目录：exe 同级 `data/`（存放记忆、身份映射与定时提醒）
pub fn data_dir() -> PathBuf {
    exe_dir().join("data")
}

/// 模型目录：exe 同级 `models/`（Docker 挂载 `./models:/app/models`，与 whisper 的模型目录同一宿主目录）
pub fn models_dir() -> PathBuf {
    exe_dir().join("models")
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(default)]
#[derive(Default)]
pub struct AppConfig {
    pub llm: LlmConfig,
    pub bot: BotConfig,
    pub music_backend: Option<MusicBackendConfig>,
    pub im_connectors: Vec<ImConnectorConfig>,
    pub mcp_servers: Vec<McpServerConfig>,
    pub headless: HeadlessConfig,
    pub logging: LogConfig,
    pub voice_replay: VoiceReplayConfig,
    pub web_search: WebSearchConfig,
    pub memory: MemoryConfig,
    pub schedule: ScheduleConfig,
}

impl AppConfig {
    pub fn load_all() -> Result<(Self, AclConfig)> {
        let dir = config_dir();
        let app = Self::load(dir.join("settings.toml"))?;
        let acl = AclConfig::load_optional(dir.join("acl.toml"))?;
        app.validate_with_acl(&acl)?;
        Ok((app, acl))
    }

    pub fn validate(&self) -> Result<()> {
        if self.llm.model.trim().is_empty() {
            anyhow::bail!("llm.model must not be empty");
        }

        let llm_base_url =
            url::Url::parse(&self.llm.base_url).context("llm.base_url must be a valid URL")?;
        if !matches!(llm_base_url.scheme(), "http" | "https") {
            anyhow::bail!("llm.base_url must use http or https");
        }

        if !matches!(
            self.bot.default_reply_mode.as_str(),
            "private" | "channel" | "server"
        ) {
            anyhow::bail!("bot.default_reply_mode must be private, channel, or server");
        }

        if let Some(ref mc) = self.music_backend {
            if !VALID_BACKENDS.contains(&mc.backend.as_str()) {
                anyhow::bail!(
                    "Unsupported music backend '{}'. Supported: {}",
                    mc.backend,
                    VALID_BACKENDS.join(", "),
                );
            }
            if mc.backend == "tsbot_backend" && mc.base_url.trim().is_empty() {
                anyhow::bail!("music_backend.base_url is required for tsbot_backend");
            }
        }

        if self.voice_replay.window_secs == 0 || self.voice_replay.window_secs > 120 {
            anyhow::bail!("voice_replay.window_secs must be in 1..=120");
        }

        let wakeword = &self.headless.wakeword;
        if wakeword.window_secs == 0 || wakeword.window_secs > 300 {
            anyhow::bail!("headless.wakeword.window_secs must be in 1..=300");
        }
        if wakeword.enabled {
            if wakeword.model.trim().is_empty() {
                anyhow::bail!("headless.wakeword.model must not be empty when wakeword is enabled");
            }
            if !(self.headless.stt.enabled || self.llm.omni_model) {
                anyhow::bail!(
                    "headless.wakeword.enabled requires headless.stt.enabled or llm.omni_model"
                );
            }
        }

        im::validate_connectors(&self.im_connectors)?;
        mcp::validate_mcp_servers(&self.mcp_servers)?;
        Ok(())
    }

    /// 语音输入来源冲突提示：`omni_model` 开启时音频直送多模态模型，STT 转写不会执行
    pub fn log_voice_input_conflicts(&self) {
        if let Some(hint) = self.ignored_voice_input_hint() {
            warn!("{hint}");
        }
    }

    /// 冲突提示文案；两者未同时开启时为 None
    fn ignored_voice_input_hint(&self) -> Option<&'static str> {
        (self.llm.omni_model && self.headless.stt.enabled).then_some(
            "llm.omni_model is enabled: audio goes to the multimodal model directly, so headless.stt.enabled is ignored",
        )
    }

    pub fn validate_with_acl(&self, acl: &AclConfig) -> Result<()> {
        im::validate_connector_roles(&self.im_connectors, acl)?;
        Ok(())
    }

    pub fn parse_str(content: &str) -> Result<Self> {
        let raw: toml::Value =
            toml::from_str(content).context("Invalid TOML syntax in settings.toml")?;
        im::reject_legacy_im_connector_keys(&raw)?;
        let config: AppConfig = toml::from_str(content)?;
        config.validate()?;
        Ok(config)
    }

    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref();
        let content = std::fs::read_to_string(path).with_context(|| {
            format!(
                "Config file not found: {}. Please copy examples/config/settings.toml to config/",
                path.display()
            )
        })?;
        Self::parse_str(&content)
            .with_context(|| format!("Invalid config file: {}", path.display()))
    }

    /// 判断客户端名称是否命中音乐 bot（忽略大小写子串匹配；未配置或名称为空时恒 false）
    pub(crate) fn is_music_bot_name(&self, name: &str) -> bool {
        self.music_backend.as_ref().is_some_and(|config| {
            !config.musicbot_name.is_empty()
                && name
                    .to_ascii_lowercase()
                    .contains(&config.musicbot_name.to_ascii_lowercase())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_llm_section_uses_new_concurrency_default() {
        let config: AppConfig = toml::from_str(
            r#"
[llm]
api_key = "legacy-key"
base_url = "http://127.0.0.1:11434/v1"
model = "legacy-model"
omni_model = true
max_context_turns = 3
"#,
        )
        .unwrap();

        assert_eq!(config.llm.api_key, "legacy-key");
        assert_eq!(config.llm.base_url, "http://127.0.0.1:11434/v1");
        assert_eq!(config.llm.model, "legacy-model");
        assert!(config.llm.omni_model);
        assert_eq!(config.llm.max_context_turns, 3);
        assert_eq!(config.bot.default_reply_mode, "private");
        assert!(config.im_connectors.is_empty());
        assert_eq!(config.logging.max_log_days, 7);
        assert!(config.voice_replay.enabled);
        assert_eq!(config.voice_replay.window_secs, 30);
        config.validate().unwrap();
    }

    #[test]
    fn voice_input_conflict_hint_requires_omni_and_stt_together() {
        let mut config = AppConfig::default();
        assert!(config.ignored_voice_input_hint().is_none());

        config.llm.omni_model = true;
        assert!(config.ignored_voice_input_hint().is_none());

        config.headless.stt.enabled = true;
        assert!(config.ignored_voice_input_hint().is_some());
    }

    #[test]
    fn rejects_invalid_voice_replay_window() {
        let mut config = AppConfig::default();
        config.llm.model = "m".into();
        config.llm.base_url = "http://127.0.0.1/v1".into();
        config.voice_replay.window_secs = 0;
        assert!(config.validate().is_err());
        config.voice_replay.window_secs = 121;
        assert!(config.validate().is_err());
        config.voice_replay.window_secs = 120;
        config.validate().unwrap();
    }

    #[test]
    fn rejects_invalid_reply_mode() {
        let mut config = AppConfig::default();
        config.bot.default_reply_mode = "invalid".to_string();

        let error = config.validate().unwrap_err();

        assert!(error.to_string().contains("default_reply_mode"));
    }

    #[test]
    fn chat_music_backends_allow_empty_base_url() {
        let config = AppConfig {
            music_backend: Some(MusicBackendConfig {
                backend: "ts3audiobot".to_string(),
                base_url: String::new(),
                musicbot_name: "TS3AudioBot".to_string(),
            }),
            ..AppConfig::default()
        };
        config.validate().unwrap();
    }

    #[test]
    fn tsbot_backend_requires_base_url() {
        let config = AppConfig {
            music_backend: Some(MusicBackendConfig {
                backend: "tsbot_backend".to_string(),
                base_url: "  ".to_string(),
                musicbot_name: "TSBot".to_string(),
            }),
            ..AppConfig::default()
        };

        let error = config.validate().unwrap_err();
        assert!(error.to_string().contains("base_url"));
    }

    #[test]
    fn rejects_unknown_music_backend() {
        let config = AppConfig {
            music_backend: Some(MusicBackendConfig {
                backend: "not-a-backend".to_string(),
                base_url: String::new(),
                musicbot_name: "bot".to_string(),
            }),
            ..AppConfig::default()
        };

        let error = config.validate().unwrap_err();
        assert!(error.to_string().contains("Unsupported music backend"));
    }

    #[test]
    fn rejects_invalid_wakeword_window() {
        let mut config = AppConfig::default();
        config.headless.wakeword.window_secs = 0;
        assert!(config.validate().is_err());
        config.headless.wakeword.window_secs = 301;
        assert!(config.validate().is_err());
        config.headless.wakeword.window_secs = 15;
        config.validate().unwrap();
    }

    #[test]
    fn legacy_wakeword_threshold_key_is_ignored() {
        let config: AppConfig = toml::from_str(
            r#"
[headless.wakeword]
enabled = false
model = "wakeword.onnx"
threshold = 0.3
window_secs = 15
"#,
        )
        .unwrap();

        assert_eq!(config.headless.wakeword.model, "wakeword.onnx");
        assert_eq!(config.headless.wakeword.window_secs, 15);
        config.validate().unwrap();
    }

    #[test]
    fn rejects_enabled_wakeword_without_model_or_voice_input() {
        let mut config = AppConfig::default();
        config.headless.wakeword.enabled = true;
        let error = config.validate().unwrap_err();
        assert!(error.to_string().contains("wakeword.model"));

        config.headless.wakeword.model = "wakeword.onnx".to_string();
        let error = config.validate().unwrap_err();
        assert!(error.to_string().contains("stt.enabled"));

        config.headless.stt.enabled = true;
        config.validate().unwrap();
    }

    fn collect_toml_keys(
        value: &toml::Value,
        prefix: &str,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        match value {
            toml::Value::Table(table) => {
                for (key, child) in table {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    out.insert(path.clone());
                    collect_toml_keys(child, &path, out);
                }
            }
            toml::Value::Array(items) => {
                for item in items {
                    if matches!(item, toml::Value::Table(_)) {
                        collect_toml_keys(item, prefix, out);
                    }
                }
            }
            _ => {}
        }
    }

    #[test]
    fn shipped_example_configs_validate_and_cover_every_schema_key() {
        let raw_settings = include_str!("../examples/config/settings.toml");
        let parsed_settings: AppConfig =
            toml::from_str(raw_settings).expect("examples/config/settings.toml must parse");
        parsed_settings
            .validate()
            .expect("examples/config/settings.toml must pass AppConfig::validate");
        assert!(
            parsed_settings.mcp_servers.is_empty(),
            "shipped examples/config/settings.toml must keep [[mcp_servers]] examples commented out"
        );

        const UNCOMMENT_PREFIXES: &[&str] = &[
            "# base_url =",
            "# [[mcp_servers]]",
            "# name =",
            "# description =",
            "# command =",
            "# url =",
            "# client_id =",
            "# client_secret =",
        ];
        let uncommented_settings: String = raw_settings
            .lines()
            .map(|line| {
                if UNCOMMENT_PREFIXES
                    .iter()
                    .any(|prefix| line.starts_with(prefix))
                {
                    line.strip_prefix("# ").unwrap_or(line)
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let uncommented_config: AppConfig = toml::from_str(&uncommented_settings)
            .expect("uncommented settings.toml must parse into AppConfig");
        uncommented_config
            .validate()
            .expect("uncommented settings.toml must pass AppConfig::validate");
        assert_eq!(
            uncommented_config.mcp_servers.len(),
            2,
            "uncommented settings.toml should contain local + cloud MCP examples"
        );

        let example_value: toml::Value =
            toml::from_str(&uncommented_settings).expect("uncommented settings.toml must parse");
        let full_schema = AppConfig {
            music_backend: Some(MusicBackendConfig {
                backend: "ts3audiobot".to_string(),
                base_url: String::new(),
                musicbot_name: "TS3AudioBot".to_string(),
            }),
            im_connectors: vec![
                ImConnectorConfig::test_telegram("tg-main"),
                ImConnectorConfig::test_satori("satori-qq"),
            ],
            mcp_servers: vec![
                McpServerConfig::test_local("filesystem"),
                McpServerConfig::test_cloud("https://mcp.example.com/mcp"),
            ],
            ..AppConfig::default()
        };
        let schema_value =
            toml::Value::try_from(full_schema).expect("AppConfig must serialize to TOML");

        let mut example_keys = std::collections::BTreeSet::new();
        let mut schema_keys = std::collections::BTreeSet::new();
        collect_toml_keys(&example_value, "", &mut example_keys);
        collect_toml_keys(&schema_value, "", &mut schema_keys);
        assert_eq!(
            example_keys, schema_keys,
            "examples/config/settings.toml keys drifted from AppConfig fields"
        );

        let raw_acl = include_str!("../examples/config/acl.toml");
        let parsed_acl = AclConfig::parse_str(raw_acl)
            .expect("examples/config/acl.toml must parse and validate");
        parsed_settings
            .validate_with_acl(&parsed_acl)
            .expect("examples/config/settings.toml must validate against examples/config/acl.toml");

        let example_acl_val: toml::Value =
            toml::from_str(raw_acl).expect("examples/config/acl.toml must parse");
        let acl_schema = AclConfig {
            default: acl::DefaultAclConfig::default(),
            admin: acl::AdminAclConfig::default(),
            roles: vec![acl::AclRoleConfig {
                name: "channel_admin".to_string(),
                server_groups: Vec::new(),
                channel_groups: vec![acl::GroupMatcher::DefaultChannelAdmin],
                uids: Vec::new(),
                allow_tools: vec!["kick_client".to_string()],
                can_target_admins: false,
            }],
            default_fallback: false,
        };
        let acl_schema_val =
            toml::Value::try_from(acl_schema).expect("AclConfig must serialize to TOML");
        let mut example_acl_keys = std::collections::BTreeSet::new();
        let mut schema_acl_keys = std::collections::BTreeSet::new();
        collect_toml_keys(&example_acl_val, "", &mut example_acl_keys);
        collect_toml_keys(&acl_schema_val, "", &mut schema_acl_keys);
        assert_eq!(
            example_acl_keys, schema_acl_keys,
            "examples/config/acl.toml keys drifted from AclConfig fields"
        );
    }
}
