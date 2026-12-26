use sha2::{Digest, Sha256};

/// OpenAI 函数名长度上限。
pub const MAX_PUBLIC_TOOL_NAME_LEN: usize = 64;
const HASH_SUFFIX_HEX_LEN: usize = 12;
const HASH_SUFFIX_TOTAL_LEN: usize = 1 + HASH_SUFFIX_HEX_LEN;

/// 将 `(server, raw)` 映射为确定性且合法的对外工具名（`^[A-Za-z0-9_-]{1,64}$`）：
/// - 若 `mcp__<server>__<raw>` 字符合法、长度 <= 64 且边界无 `__` / 相邻 `_` 歧义，直接返回；
/// - 否则替换非法字符为 `_`，截断前缀至 `64 - 13` 并追加 `_<SHA-256(server\0raw) 前 12 位小写十六进制>`，
///   防止不同 `(server, raw)` 因分隔符歧义、字符规整或截断发生碰撞。
pub fn public_tool_name(server: &str, raw: &str) -> String {
    let joined = format!("mcp__{server}__{raw}");
    let normalized: String = joined
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect();

    if normalized == joined
        && normalized.len() <= MAX_PUBLIC_TOOL_NAME_LEN
        && !server.contains("__")
        && !raw.contains("__")
        && !server.ends_with('_')
        && !raw.starts_with('_')
    {
        return normalized;
    }

    let mut hasher = Sha256::new();
    hasher.update(server.as_bytes());
    hasher.update(b"\0");
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    let hash12 = format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5]
    );

    let max_prefix = MAX_PUBLIC_TOOL_NAME_LEN - HASH_SUFFIX_TOTAL_LEN;
    let prefix = &normalized[..normalized.len().min(max_prefix)];
    format!("{prefix}_{hash12}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disambiguates_separator_and_boundary_underscore_collisions() {
        let a = public_tool_name("a__b", "c");
        let b = public_tool_name("a", "b__c");
        assert_ne!(a, b);
        assert!(a.len() <= MAX_PUBLIC_TOOL_NAME_LEN);
        assert!(b.len() <= MAX_PUBLIC_TOOL_NAME_LEN);

        let c = public_tool_name("a_", "b");
        let d = public_tool_name("a", "_b");
        assert_ne!(c, d);
        assert_eq!(public_tool_name("docs", "search"), "mcp__docs__search");
    }
}
