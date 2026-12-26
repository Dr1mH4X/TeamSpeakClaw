use serde::{Deserialize, Serialize};

/// 定时提醒配置：默认关闭，所有行为参数保持内置常量。
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(default)]
pub struct ScheduleConfig {
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_config_defaults_to_disabled_and_roundtrips() {
        let default_cfg = ScheduleConfig::default();
        assert!(!default_cfg.enabled);

        let empty: ScheduleConfig = toml::from_str("").unwrap();
        assert!(!empty.enabled);

        let enabled: ScheduleConfig = toml::from_str("enabled = true\n").unwrap();
        assert!(enabled.enabled);

        let serialized = toml::to_string(&enabled).unwrap();
        let reparsed: ScheduleConfig = toml::from_str(&serialized).unwrap();
        assert!(reparsed.enabled);
    }
}
