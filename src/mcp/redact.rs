use crate::config::mcp::parse_stdio_command;
use crate::config::McpServerConfig;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, PoisonError, RwLock};

const SENSITIVE_ENV_KEY_FRAGMENTS: &[&str] = &[
    "KEY",
    "TOKEN",
    "SECRET",
    "PASS",
    "AUTH",
    "CREDENTIAL",
    "COOKIE",
    "PRIVATE",
    "CERT",
    "DSN",
    "URL",
];

const MIN_UNMARKED_ENV_VALUE_CHARS: usize = 6;
const MAX_RUNTIME_SECRETS: usize = 64;

#[derive(Debug, Default)]
struct RedactorState {
    static_needles: BTreeSet<String>,
    runtime_fifo: VecDeque<BTreeSet<String>>,
    sorted_needles: Vec<String>,
}

impl RedactorState {
    fn rebuild_sorted(&mut self) {
        let mut unique = self.static_needles.clone();
        for group in &self.runtime_fifo {
            for item in group {
                unique.insert(item.clone());
            }
        }
        let mut needles: Vec<String> = unique.into_iter().collect();
        needles.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
        self.sorted_needles = needles;
    }
}

/// MCP 服务器敏感凭据脱敏器：
/// - 静态收集本地 `stdio` 环境变量密文与云端 OAuth `client_secret`；
/// - 通过线程安全共享状态动态注册运行期 OAuth `access_token` 等临时凭据；
/// - 按最长优先替换为 `[REDACTED]`，防止嵌套或跨截断边界泄漏。
#[derive(Debug, Clone, Default)]
pub(crate) struct SecretRedactor {
    state: Arc<RwLock<RedactorState>>,
}

impl SecretRedactor {
    pub(crate) fn from_config(config: &McpServerConfig) -> Self {
        let mut explicit = Vec::new();
        if !config.client_secret.trim().is_empty() {
            explicit.push(config.client_secret.as_str());
        }
        let env = if !config.command.trim().is_empty() {
            parse_stdio_command(&config.command)
                .map(|parsed| parsed.env)
                .unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        Self::from_secrets(&explicit, &env)
    }

    pub(crate) fn from_secrets(explicit_secrets: &[&str], env: &BTreeMap<String, String>) -> Self {
        let mut static_needles = BTreeSet::new();

        for secret in explicit_secrets {
            collect_secret_variants(&mut static_needles, secret);
        }

        for (key, value) in env {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                continue;
            }
            if is_sensitive_env_key(key) || trimmed.chars().count() >= MIN_UNMARKED_ENV_VALUE_CHARS
            {
                collect_secret_variants(&mut static_needles, value);
            }
        }

        let mut state = RedactorState {
            static_needles,
            runtime_fifo: VecDeque::new(),
            sorted_needles: Vec::new(),
        };
        state.rebuild_sorted();
        Self {
            state: Arc::new(RwLock::new(state)),
        }
    }

    /// 永久注册静态凭据（如 OAuth `client_secret`、URL 编码密文、Basic 凭据串），永不被动态令牌轮转淘汰。
    pub(crate) fn add_static_secret(&self, secret: &str) {
        let mut variants = BTreeSet::new();
        collect_secret_variants(&mut variants, secret);
        if variants.is_empty() {
            return;
        }

        let mut guard = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let mut changed = false;
        for variant in variants {
            for group in &mut guard.runtime_fifo {
                if group.remove(&variant) {
                    changed = true;
                }
            }
            if guard.static_needles.insert(variant) {
                changed = true;
            }
        }
        guard.runtime_fifo.retain(|group| !group.is_empty());
        if changed {
            guard.rebuild_sorted();
        }
    }

    /// 动态注册运行期凭据（如 OAuth `access_token`），所有共享克隆即时生效；按完整令牌原子入队与 FIFO 淘汰。
    pub(crate) fn add_runtime_secret(&self, secret: &str) {
        let mut variants = BTreeSet::new();
        collect_secret_variants(&mut variants, secret);
        let trimmed = secret.trim();
        if !trimmed.is_empty() && strip_auth_scheme_prefix(trimmed).is_none() {
            variants.insert(format!("Bearer {trimmed}"));
        }
        if variants.is_empty() {
            return;
        }

        let mut guard = self.state.write().unwrap_or_else(PoisonError::into_inner);
        variants.retain(|variant| !guard.static_needles.contains(variant));
        if variants.is_empty() {
            return;
        }
        if let Some(pos) = guard
            .runtime_fifo
            .iter()
            .position(|group| group == &variants)
        {
            guard.runtime_fifo.remove(pos);
        }
        guard.runtime_fifo.push_back(variants);
        while guard.runtime_fifo.len() > MAX_RUNTIME_SECRETS {
            guard.runtime_fifo.pop_front();
        }
        guard.rebuild_sorted();
    }

    pub(crate) fn redact(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let guard = self.state.read().unwrap_or_else(PoisonError::into_inner);
        if guard.sorted_needles.is_empty() {
            return text.to_string();
        }
        let mut out = text.to_string();
        for needle in &guard.sorted_needles {
            if out.contains(needle.as_str()) {
                out = out.replace(needle.as_str(), "[REDACTED]");
            }
        }
        out
    }

    /// 先脱敏再按 UTF-8 字符上限截断，防止密文跨越截断边界残留前缀。
    pub(crate) fn redact_and_bound(&self, text: &str, max_chars: usize) -> String {
        if max_chars == 0 {
            return String::new();
        }
        let redacted = self.redact(text);
        let trimmed = redacted.trim();
        if trimmed.chars().count() <= max_chars {
            return trimmed.to_string();
        }
        let prefix: String = trimmed.chars().take(max_chars).collect();
        format!("{prefix}…")
    }
}

fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    SENSITIVE_ENV_KEY_FRAGMENTS
        .iter()
        .any(|fragment| upper.contains(fragment))
}

fn collect_secret_variants(out: &mut BTreeSet<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    out.insert(trimmed.to_string());
    if raw != trimmed && !raw.is_empty() {
        out.insert(raw.to_string());
    }
    if let Some(token) = strip_auth_scheme_prefix(trimmed) {
        if !token.is_empty() {
            out.insert(token.to_string());
        }
    }
}

fn strip_auth_scheme_prefix(value: &str) -> Option<&str> {
    let (scheme, rest) = value.split_once(char::is_whitespace)?;
    if scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic") {
        let token = rest.trim();
        (!token.is_empty()).then_some(token)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_cloud_client_secret_and_dynamic_oauth_tokens_across_clones() {
        let mut cfg = McpServerConfig::test_cloud("https://mcp.example.com/mcp");
        cfg.client_id = "cid".to_string();
        cfg.client_secret = "s3".to_string();

        let redactor = SecretRedactor::from_config(&cfg);
        let shared = redactor.clone();
        shared.add_runtime_secret("oauth-live-token-xyz-999");

        let msg = "failed using secret s3 and Authorization: Bearer oauth-live-token-xyz-999 and raw oauth-live-token-xyz-999";
        let cleaned = redactor.redact(msg);
        assert!(!cleaned.contains("s3"));
        assert!(!cleaned.contains("oauth-live-token-xyz-999"));
        assert!(cleaned.contains("Authorization: [REDACTED] and raw [REDACTED]"));
    }

    #[test]
    fn redacts_stdio_command_env_secrets_without_mangling_short_benign_values() {
        let mut cfg = McpServerConfig::test_local("local-env");
        cfg.command = r#"LOG_LEVEL=info PORT=8080 API_KEY=abc CUSTOM_SETTING="long-secret-value" npx -y server"#.to_string();

        let redactor = SecretRedactor::from_config(&cfg);
        let msg = "info server on 8080 failed with abc and long-secret-value";
        let cleaned = redactor.redact(msg);

        assert!(cleaned.contains("info server on 8080"));
        assert!(!cleaned.contains("abc"));
        assert!(!cleaned.contains("long-secret-value"));
    }

    #[test]
    fn static_secrets_survive_runtime_token_rotation_eviction() {
        let redactor = SecretRedactor::default();
        redactor.add_static_secret("permanent-client-secret");
        redactor.add_static_secret("Basic cGVybWFuZW50OmNyZWQ=");

        for idx in 0..(MAX_RUNTIME_SECRETS + 20) {
            redactor.add_runtime_secret(&format!("rotating-token-{idx}"));
        }

        let latest = format!("rotating-token-{}", MAX_RUNTIME_SECRETS + 19);
        let msg = format!(
            "secret=permanent-client-secret auth=Basic cGVybWFuZW50OmNyZWQ= latest={latest}"
        );
        let cleaned = redactor.redact(&msg);
        assert!(!cleaned.contains("permanent-client-secret"));
        assert!(!cleaned.contains("cGVybWFuZW50OmNyZWQ="));
        assert!(!cleaned.contains(&latest));
    }

    #[test]
    fn redact_and_bound_prevents_partial_secret_leak_at_boundary() {
        let redactor = SecretRedactor::from_secrets(&["SUPER_SECRET_TOKEN_999"], &BTreeMap::new());
        let raw = format!("{}SUPER_SECRET_TOKEN_999", "a".repeat(18));
        let bounded = redactor.redact_and_bound(&raw, 22);
        assert!(!bounded.contains("SUPER"));
        assert!(bounded.chars().count() <= 23);
    }

    #[test]
    fn runtime_fifo_retains_full_capacity_and_evicts_token_variants_atomically() {
        let redactor = SecretRedactor::default();
        // Leading '0' sorts before 'B' ("Bearer "), testing atomic eviction of both raw and Bearer forms
        for idx in 0..MAX_RUNTIME_SECRETS {
            redactor.add_runtime_secret(&format!("000-tok-{idx:03}"));
        }
        // First token must still be redacted in both raw and Bearer forms at exact capacity
        let at_cap = redactor.redact("raw=000-tok-000 hdr=Bearer 000-tok-000");
        assert!(!at_cap.contains("000-tok-000"));

        // Adding one more token evicts 000-tok-000 atomically (both raw and Bearer) while retaining 000-tok-001
        redactor.add_runtime_secret("000-tok-extra");
        let after_evict = redactor
            .redact("old=000-tok-000 oldhdr=Bearer 000-tok-000 keep=000-tok-001 new=000-tok-extra");
        assert!(after_evict.contains("old=000-tok-000"));
        assert!(after_evict.contains("oldhdr=Bearer 000-tok-000"));
        assert!(!after_evict.contains("000-tok-001"));
        assert!(!after_evict.contains("000-tok-extra"));
    }
}
