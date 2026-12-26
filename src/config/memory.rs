use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
#[serde(default)]
pub struct MemoryConfig {
    pub enabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_config_defaults_to_disabled() {
        let cfg = MemoryConfig::default();
        assert!(!cfg.enabled);
    }

    #[test]
    fn memory_config_deserializes_default_and_explicit_enabled() {
        let empty: MemoryConfig = toml::from_str("").unwrap();
        assert!(!empty.enabled);

        let enabled: MemoryConfig = toml::from_str("enabled = true").unwrap();
        assert!(enabled.enabled);

        let round_trip: MemoryConfig = toml::from_str(&toml::to_string(&enabled).unwrap()).unwrap();
        assert!(round_trip.enabled);
    }
}
