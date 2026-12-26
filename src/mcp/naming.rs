use sha2::{Digest, Sha256};

/// OpenAI 函数名长度上限。
pub const MAX_PUBLIC_TOOL_NAME_LEN: usize = 64;
const HASH_SUFFIX_HEX_LEN: usize = 12;
const HASH_SUFFIX_TOTAL_LEN: usize = 1 + HASH_SUFFIX_HEX_LEN;

/// 将 `(server, raw)` 映射为确定性且合法的对外工具名（`^[A-Za-z0-9_-]{1,64}$`）：
/// - 若 `mcp__<server>__<raw>` 已完全合法且长度 <= 64，直接返回；
/// - 否则替换非法字符为 `_`，截断前缀至 `64 - 13` 并追加 `_<SHA-256(server\0raw) 前 12 位小写十六进制>`，
///   防止不同原始工具名因字符规整或截断发生碰撞。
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

    if normalized == joined && normalized.len() <= MAX_PUBLIC_TOOL_NAME_LEN {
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
