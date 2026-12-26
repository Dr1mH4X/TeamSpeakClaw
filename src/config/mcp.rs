use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

pub const TOOL_CALL_TIMEOUT_SECS: u64 = 30;
pub const STARTUP_TIMEOUT_SECS: u64 = 15;

const MAX_SERVER_NAME_LEN: usize = 32;
const DERIVED_NAME_HASH_HEX_LEN: usize = 8;
const DERIVED_NAME_PREFIX_LEN: usize = MAX_SERVER_NAME_LEN - 1 - DERIVED_NAME_HASH_HEX_LEN;

/// MCP 服务器传输类型（闭集枚举，由 `command` 与 `url` 自动推导，不从配置文件反序列化）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum McpTransport {
    Stdio,
    StreamableHttp,
}

impl McpTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::StreamableHttp => "streamable-http",
        }
    }
}

impl fmt::Display for McpTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 单个外部 MCP 服务器实例配置（对应 `[[mcp_servers]]`）：
/// - 本地 MCP（stdio）：仅配置 `name`、`description`（可选）、`command`；
/// - 云端 MCP（streamable-http）：仅配置 `url`，以及可选成对的 OAuth 2.0 `client_id` / `client_secret`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct McpServerConfig {
    /// 本地 MCP 全局唯一服务器名称（1..=32 ASCII 字母、数字、`-`、`_`）
    #[serde(default)]
    pub name: String,
    /// 本地 MCP 简短说明（可选）
    #[serde(default)]
    pub description: String,
    /// 本地 MCP 单行启动命令（按 POSIX shell 规则解析，支持开头 `KEY=VAL` 环境变量前缀）
    #[serde(default)]
    pub command: String,
    /// 云端 MCP HTTP(S) 端点（缺省协议时自动补全 `https://`）
    #[serde(default)]
    pub url: String,
    /// 云端 MCP OAuth 2.0 `client_credentials` 客户端 ID（可选，需与 `client_secret` 成对配置）
    #[serde(default)]
    pub client_id: String,
    /// 云端 MCP OAuth 2.0 `client_credentials` 客户端密钥（可选，需与 `client_id` 成对配置）
    #[serde(default)]
    pub client_secret: String,
}

/// 解析后的本地 `stdio` 启动命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedStdioCommand {
    pub env: BTreeMap<String, String>,
    pub program: String,
    pub args: Vec<String>,
}

impl McpServerConfig {
    /// 根据 `command` / `url` 互斥字段推导传输类型。
    pub fn transport(&self) -> Result<McpTransport> {
        let has_command = !self.command.trim().is_empty();
        let has_url = !self.url.trim().is_empty();
        match (has_command, has_url) {
            (true, false) => Ok(McpTransport::Stdio),
            (false, true) => Ok(McpTransport::StreamableHttp),
            (true, true) => {
                anyhow::bail!("mcp_servers entry cannot specify both 'command' and 'url'")
            }
            (false, false) => {
                anyhow::bail!("mcp_servers entry must specify either 'command' or 'url'")
            }
        }
    }

    /// 返回该条目的最终服务器名称：本地 MCP 使用 `name`，云端 MCP 从归一化 URL 推导。
    pub fn resolved_name(&self) -> Result<String> {
        match self.transport()? {
            McpTransport::Stdio => {
                validate_server_name(&self.name)?;
                Ok(self.name.clone())
            }
            McpTransport::StreamableHttp => {
                let url = normalize_mcp_http_url(&self.url)?;
                Ok(derive_cloud_server_name(&url))
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn test_local(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: "Local test MCP server".to_string(),
            command: "npx -y @modelcontextprotocol/server-filesystem /tmp".to_string(),
            url: String::new(),
            client_id: String::new(),
            client_secret: String::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn test_cloud(url: impl Into<String>) -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            command: String::new(),
            url: url.into(),
            client_id: String::new(),
            client_secret: String::new(),
        }
    }
}

/// 校验全部 `[[mcp_servers]]` 配置项：传输推导互斥、字段归属约束、命令解析、URL 与 OAuth 凭据配对及全局唯一名称。
pub(crate) fn validate_mcp_servers(servers: &[McpServerConfig]) -> Result<()> {
    let mut seen_names = BTreeSet::new();
    for (idx, server) in servers.iter().enumerate() {
        let transport = server
            .transport()
            .with_context(|| format!("mcp_servers[{idx}] has invalid transport configuration"))?;
        let resolved_name = match transport {
            McpTransport::Stdio => validate_local_server(server, idx)?,
            McpTransport::StreamableHttp => validate_cloud_server(server, idx)?,
        };
        if !seen_names.insert(resolved_name.clone()) {
            anyhow::bail!("duplicate mcp_servers name '{resolved_name}'");
        }
    }
    Ok(())
}

fn validate_local_server(server: &McpServerConfig, idx: usize) -> Result<String> {
    validate_server_name(&server.name)
        .with_context(|| format!("mcp_servers[{idx}].name is invalid"))?;
    if !server.client_id.trim().is_empty() || !server.client_secret.trim().is_empty() {
        anyhow::bail!(
            "mcp_servers[{}]: 'client_id' and 'client_secret' are not allowed for local stdio MCP servers",
            server.name
        );
    }
    parse_stdio_command(&server.command)
        .with_context(|| format!("mcp_servers[{}].command is invalid", server.name))?;
    Ok(server.name.clone())
}

fn validate_cloud_server(server: &McpServerConfig, idx: usize) -> Result<String> {
    if !server.name.trim().is_empty() {
        anyhow::bail!(
            "mcp_servers[{idx}]: 'name' is not allowed for cloud MCP servers (derived automatically from url)"
        );
    }
    if !server.description.trim().is_empty() {
        anyhow::bail!("mcp_servers[{idx}]: 'description' is not allowed for cloud MCP servers");
    }
    let has_client_id = !server.client_id.trim().is_empty();
    let has_client_secret = !server.client_secret.trim().is_empty();
    if has_client_id != has_client_secret {
        anyhow::bail!(
            "mcp_servers[{idx}]: 'client_id' and 'client_secret' must both be set or both be empty"
        );
    }
    let url = normalize_mcp_http_url(&server.url)
        .with_context(|| format!("mcp_servers[{idx}].url is invalid"))?;
    let derived = derive_cloud_server_name(&url);
    validate_server_name(&derived)?;
    Ok(derived)
}

fn validate_server_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > MAX_SERVER_NAME_LEN {
        anyhow::bail!(
            "mcp_servers[].name '{}' length must be in 1..={}",
            name,
            MAX_SERVER_NAME_LEN
        );
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
    {
        anyhow::bail!(
            "mcp_servers[{}].name must contain only ASCII letters, digits, '-' or '_'",
            name
        );
    }
    Ok(())
}

struct ShellToken {
    value: String,
    /// 若该 token 在遇到首个未加引号且未转义的 `=` 前全部字符都未加引号/转义，则记录该 `=` 在 `value` 中的字节偏移。
    unquoted_eq_pos: Option<usize>,
}

/// 按 POSIX shell 引号与转义规则解析单行 `stdio` 启动命令，支持开头的 `KEY=VAL` 环境变量前缀。
/// 仅当 `KEY` 与 `=` 均未加引号且未转义时才视为环境变量赋值；遇到首个可执行文件 token 后停止解析赋值。
pub(crate) fn parse_stdio_command(raw: &str) -> Result<ParsedStdioCommand> {
    if raw.contains('\0') {
        anyhow::bail!("stdio command must not contain NUL bytes");
    }
    let tokens = tokenize_posix_shell(raw)?;
    if tokens.is_empty() {
        anyhow::bail!("stdio command must not be empty");
    }

    let mut env = BTreeMap::new();
    let mut iter = tokens.into_iter();
    let mut program: Option<String> = None;

    for token in iter.by_ref() {
        if let Some(eq_pos) = token.unquoted_eq_pos {
            let key = &token.value[..eq_pos];
            if is_valid_env_key(key) {
                let value = &token.value[eq_pos + 1..];
                env.insert(key.to_string(), value.to_string());
                continue;
            }
        }
        program = Some(token.value);
        break;
    }

    let Some(program) = program else {
        anyhow::bail!("stdio command must specify an executable after environment assignments");
    };
    if program.is_empty() {
        anyhow::bail!("stdio command executable must not be empty");
    }

    let args: Vec<String> = iter.map(|token| token.value).collect();
    Ok(ParsedStdioCommand { env, program, args })
}

fn tokenize_posix_shell(input: &str) -> Result<Vec<ShellToken>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut had_quote_or_escape = false;
    let mut unquoted_eq_pos: Option<usize> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            c if c.is_whitespace() => {
                if in_token {
                    tokens.push(ShellToken {
                        value: std::mem::take(&mut current),
                        unquoted_eq_pos,
                    });
                    in_token = false;
                    had_quote_or_escape = false;
                    unquoted_eq_pos = None;
                }
            }
            '\'' => {
                in_token = true;
                had_quote_or_escape = true;
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == '\'' {
                        closed = true;
                        break;
                    }
                    current.push(next);
                }
                if !closed {
                    anyhow::bail!("unclosed single quote in stdio command");
                }
            }
            '"' => {
                in_token = true;
                had_quote_or_escape = true;
                let mut closed = false;
                while let Some(next) = chars.next() {
                    match next {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => {
                            let Some(escaped) = chars.next() else {
                                anyhow::bail!("unclosed double quote in stdio command");
                            };
                            if matches!(escaped, '"' | '\\' | '$' | '`') {
                                current.push(escaped);
                            } else {
                                current.push('\\');
                                current.push(escaped);
                            }
                        }
                        other => current.push(other),
                    }
                }
                if !closed {
                    anyhow::bail!("unclosed double quote in stdio command");
                }
            }
            '\\' => {
                in_token = true;
                had_quote_or_escape = true;
                let Some(escaped) = chars.next() else {
                    anyhow::bail!("trailing dangling backslash in stdio command");
                };
                current.push(escaped);
            }
            other => {
                in_token = true;
                if other == '=' && unquoted_eq_pos.is_none() && !had_quote_or_escape {
                    unquoted_eq_pos = Some(current.len());
                }
                current.push(other);
            }
        }
    }

    if in_token {
        tokens.push(ShellToken {
            value: current,
            unquoted_eq_pos,
        });
    }
    Ok(tokens)
}

fn is_valid_env_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

const KNOWN_URI_SCHEMES: &[&str] = &[
    "javascript",
    "data",
    "file",
    "mailto",
    "ftp",
    "ws",
    "wss",
    "http",
    "https",
    "tel",
    "urn",
    "about",
    "blob",
];

fn has_explicit_scheme_prefix(raw: &str) -> bool {
    let Some(pos) = raw.find("://") else {
        return false;
    };
    let scheme = &raw[..pos];
    let mut bytes = scheme.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// 归一化并校验配置期云端 MCP HTTP(S) URL：
/// - 拒绝 `//...` 协议相对 URL 与无 `//` 的非 HTTP(S) scheme（如 `javascript:`、`file:/...`、`http:/...`）；
/// - 若开头含显式 `<scheme>://` 则直接校验；否则校验裸 authority 端口与 scheme 后补全 `https://`。
pub(crate) fn normalize_mcp_http_url(raw: &str) -> Result<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("MCP cloud url must not be empty");
    }
    if trimmed.starts_with("//") {
        anyhow::bail!(
            "scheme-relative URL is not allowed; specify http://, https://, or a bare host"
        );
    }
    if has_explicit_scheme_prefix(trimmed) {
        return validate_explicit_mcp_http_url(trimmed);
    }

    let authority_end = trimmed.find(['/', '?', '#']).unwrap_or(trimmed.len());
    let authority = &trimmed[..authority_end];
    if authority.is_empty() {
        anyhow::bail!("MCP cloud url must include a host");
    }

    if authority.starts_with('[') {
        if let Some((_, rest)) = authority.split_once(']') {
            if let Some(port) = rest.strip_prefix(':') {
                if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                    anyhow::bail!("MCP cloud url has invalid port '{port}'");
                }
            }
        }
    } else if let Some((host_part, port_part)) = authority.split_once(':') {
        if KNOWN_URI_SCHEMES
            .iter()
            .any(|scheme| host_part.eq_ignore_ascii_case(scheme))
        {
            anyhow::bail!(
                "unsupported or malformed URL scheme '{host_part}:' (use http:// or https://)"
            );
        }
        if port_part.is_empty() || !port_part.bytes().all(|b| b.is_ascii_digit()) {
            anyhow::bail!("MCP cloud url has invalid port or scheme before '{trimmed}'");
        }
    }

    validate_explicit_mcp_http_url(&format!("https://{trimmed}"))
}

/// 校验显式 `http://` / `https://` URL 语法、协议、无内嵌凭据与静态 IP 出站策略（运行期请求与 OAuth 发现共用）。
pub(crate) fn validate_explicit_mcp_http_url(raw: &str) -> Result<Url> {
    let parsed = Url::parse(raw).context("must be a valid URL")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        anyhow::bail!(
            "unsupported URL scheme '{}' (only http and https are allowed)",
            parsed.scheme()
        );
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        anyhow::bail!("embedded URL credentials are not allowed");
    }
    match parsed.host() {
        Some(Host::Ipv4(ip)) => {
            if !is_allowed_mcp_ip(IpAddr::V4(ip)) {
                anyhow::bail!("IP address '{ip}' is blocked by MCP network policy");
            }
        }
        Some(Host::Ipv6(ip)) => {
            if !is_allowed_mcp_ip(IpAddr::V6(ip)) {
                anyhow::bail!("IP address '{ip}' is blocked by MCP network policy");
            }
        }
        Some(Host::Domain(domain)) => {
            if domain.trim().is_empty() {
                anyhow::bail!("URL must include a non-empty host");
            }
        }
        None => anyhow::bail!("URL must include a host"),
    }
    Ok(parsed)
}

/// 从云端 MCP URL 的主机名确定性推导合法服务器名（`^[A-Za-z0-9_-]{1,32}$`）：
/// - 去除 IPv6 方括号并转为小写 ASCII，非法字符替换为 `_`；
/// - IPv6 字面量折叠连续 `_` 并为前导 `_` 补前缀 `ip6`（如 `[::1]` -> `ip6_1`）；
/// - 超过 32 字符时取前 23 字符 + `_` + SHA-256(lowercase host) 前 8 位小写十六进制。
pub(crate) fn derive_cloud_server_name(url: &Url) -> String {
    let raw_host = url.host_str().unwrap_or("mcp");
    let is_ipv6 = matches!(url.host(), Some(Host::Ipv6(_)));
    let lower = raw_host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();

    let mut mapped: String = lower
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect();

    if is_ipv6 {
        let mut collapsed = String::with_capacity(mapped.len());
        let mut prev_underscore = false;
        for ch in mapped.chars() {
            if ch == '_' {
                if !prev_underscore {
                    collapsed.push('_');
                    prev_underscore = true;
                }
            } else {
                collapsed.push(ch);
                prev_underscore = false;
            }
        }
        let trimmed = collapsed.trim_end_matches('_');
        mapped = if trimmed.is_empty() {
            "ip6".to_string()
        } else if trimmed.starts_with('_') {
            format!("ip6{trimmed}")
        } else {
            trimmed.to_string()
        };
    }

    if mapped.is_empty() {
        return "mcp".to_string();
    }

    if mapped.len() <= MAX_SERVER_NAME_LEN {
        return mapped;
    }

    let digest = Sha256::digest(lower.as_bytes());
    let hash8 = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    format!("{}_{}", &mapped[..DERIVED_NAME_PREFIX_LEN], hash8)
}

fn unwrap_ipv4_mapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        v4 @ IpAddr::V4(_) => v4,
    }
}

/// 判断地址是否为全球可达公网单播 IP（解包 IPv4-mapped IPv6）。
pub(crate) fn is_public_ip(ip: IpAddr) -> bool {
    match unwrap_ipv4_mapped(ip) {
        IpAddr::V4(ip) => is_public_ipv4(ip),
        IpAddr::V6(ip) => is_public_ipv6(ip),
    }
}

/// 判断地址是否满足 MCP 出站网络策略：
/// 允许公网单播 IP、回环（`127.0.0.0/8`、`::1`）与私网（RFC1918、`fc00::/7`）；
/// 始终拒绝未指定（`0.0.0.0`/`::`）、链路本地（`169.254.0.0/16`/`fe80::/10`，阻断云元数据 IMDS）、
/// 组播、广播及保留/文档网段（含 IPv4-mapped IPv6 解包）。
pub(crate) fn is_allowed_mcp_ip(ip: IpAddr) -> bool {
    let normalized = unwrap_ipv4_mapped(ip);
    if is_public_ip(normalized) {
        return true;
    }
    match normalized {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    if octets[0] == 0
        || octets[0] == 10
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        || octets[0] == 127
        || (octets[0] == 169 && octets[1] == 254)
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 2)
        || (octets[0] == 192 && octets[1] == 88 && octets[2] == 99)
        || (octets[0] == 192 && octets[1] == 168)
        || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
        || (octets[0] == 198 && octets[1] == 51 && octets[2] == 100)
        || (octets[0] == 203 && octets[1] == 0 && octets[2] == 113)
        || octets[0] >= 224
    {
        return false;
    }
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(ipv4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(ipv4);
    }
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    let segments = ip.segments();
    let global_unicast = (segments[0] & 0xe000) == 0x2000;
    if !global_unicast {
        return false;
    }
    if (segments[0] == 0x2001
        && (segments[1] == 0
            || segments[1] == 0x0002
            || segments[1] == 0x0db8
            || (segments[1] & 0xfff0) == 0x0010
            || (segments[1] & 0xfff0) == 0x0020))
        || segments[0] == 0x2002
        || (segments[0] & 0xfff0) == 0x3ff0
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    #[test]
    fn infers_transport_and_validates_minimal_local_and_cloud_toml() {
        let cfg: AppConfig = toml::from_str(
            r#"
[[mcp_servers]]
name = "filesystem"
description = "Read local workspace files"
command = 'API_KEY="my secret" npx -y @modelcontextprotocol/server-filesystem /tmp'

[[mcp_servers]]
url = "mcp.example.com/mcp"
client_id = "cid-1"
client_secret = "csec-1"
"#,
        )
        .unwrap();

        assert_eq!(cfg.mcp_servers.len(), 2);
        let local = &cfg.mcp_servers[0];
        let cloud = &cfg.mcp_servers[1];
        assert_eq!(local.transport().unwrap(), McpTransport::Stdio);
        assert_eq!(local.transport().unwrap().as_str(), "stdio");
        assert_eq!(local.transport().unwrap().to_string(), "stdio");
        assert_eq!(local.resolved_name().unwrap(), "filesystem");

        assert_eq!(cloud.transport().unwrap(), McpTransport::StreamableHttp);
        assert_eq!(cloud.transport().unwrap().as_str(), "streamable-http");
        assert_eq!(cloud.transport().unwrap().to_string(), "streamable-http");
        assert_eq!(cloud.resolved_name().unwrap(), "mcp_example_com");
        assert_eq!(
            normalize_mcp_http_url(&cloud.url).unwrap().as_str(),
            "https://mcp.example.com/mcp"
        );

        cfg.validate().unwrap();
    }

    #[test]
    fn rejects_ambiguous_or_missing_transport() {
        let empty = McpServerConfig::default();
        assert!(empty.transport().is_err());
        assert!(validate_mcp_servers(&[empty]).is_err());

        let mut both = McpServerConfig::test_local("both");
        both.url = "https://mcp.example.com/mcp".to_string();
        assert!(both.transport().is_err());
        assert!(validate_mcp_servers(&[both]).is_err());
    }

    #[test]
    fn parses_posix_shell_commands_with_env_prefixes_quotes_and_escapes() {
        let parsed = parse_stdio_command(
            r#"API_KEY="my \"secret\" \$1 \\x" SINGLE_ENV='a b' ESC_ENV=a\ b PLAIN=123 _UNDERSCORE=ok=val npx -y "@scope/my pkg" 'single "quote"' path\ with\ space --flag=1 FOO=after_program"#,
        )
        .unwrap();
        assert_eq!(parsed.program, "npx");
        assert_eq!(
            parsed.args,
            vec![
                "-y",
                "@scope/my pkg",
                "single \"quote\"",
                "path with space",
                "--flag=1",
                "FOO=after_program",
            ]
        );
        assert_eq!(
            parsed.env.get("API_KEY").map(String::as_str),
            Some("my \"secret\" $1 \\x")
        );
        assert_eq!(
            parsed.env.get("SINGLE_ENV").map(String::as_str),
            Some("a b")
        );
        assert_eq!(parsed.env.get("ESC_ENV").map(String::as_str), Some("a b"));
        assert_eq!(parsed.env.get("PLAIN").map(String::as_str), Some("123"));
        assert_eq!(
            parsed.env.get("_UNDERSCORE").map(String::as_str),
            Some("ok=val")
        );
        assert!(!parsed.env.contains_key("FOO"));
        assert!(!parsed.env.contains_key("--flag"));

        // Leading KEY="a b" cmd --flag=1 stops env parsing at cmd
        let flag_case = parse_stdio_command(r#"KEY="a b" cmd --flag=1"#).unwrap();
        assert_eq!(flag_case.env.get("KEY").map(String::as_str), Some("a b"));
        assert_eq!(flag_case.program, "cmd");
        assert_eq!(flag_case.args, vec!["--flag=1"]);

        // Quoted or escaped KEY / '=' is treated as the executable, NOT an env assignment
        for (input, expected_prog, expected_args) in [
            (r#"'QUOTED_ENV=a b' npx"#, "QUOTED_ENV=a b", vec!["npx"]),
            (r#""KEY=val" cmd NEXT=1"#, "KEY=val", vec!["cmd", "NEXT=1"]),
            (r#""KEY"=val cmd"#, "KEY=val", vec!["cmd"]),
            (r#"KEY\=val cmd"#, "KEY=val", vec!["cmd"]),
            (r#""KEY=val""#, "KEY=val", vec![]),
        ] {
            let p = parse_stdio_command(input).unwrap();
            assert!(
                p.env.is_empty(),
                "quoted/escaped assignment '{input}' must not populate env"
            );
            assert_eq!(p.program, expected_prog, "input={input}");
            assert_eq!(p.args, expected_args, "input={input}");
        }

        // Empty env value and empty quoted arg are preserved
        let empty_vals = parse_stdio_command(r#"EMPTY="" /bin/echo "" ''"#).unwrap();
        assert_eq!(empty_vals.env.get("EMPTY").map(String::as_str), Some(""));
        assert_eq!(empty_vals.program, "/bin/echo");
        assert_eq!(empty_vals.args, vec!["", ""]);

        // Non-env token with '=' becomes program directly
        let prog_with_eq = parse_stdio_command("./my=tool --flag").unwrap();
        assert_eq!(prog_with_eq.program, "./my=tool");
        assert!(prog_with_eq.env.is_empty());

        // Reject invalid syntax, env-only, empty executable, or NUL bytes
        for bad in [
            "",
            "   ",
            "FOO=bar",
            "FOO=bar BAZ=qux",
            "FOO=1 \"\" arg",
            "cmd 'unclosed single",
            "cmd \"unclosed double",
            "cmd \"trailing escape\\",
            "cmd trailing\\",
            "A=b\0c cmd",
        ] {
            assert!(
                parse_stdio_command(bad).is_err(),
                "command '{bad}' must be rejected"
            );
        }
    }

    #[test]
    fn enforces_local_and_cloud_field_rules_and_global_name_uniqueness() {
        let long_name = "a".repeat(33);
        for bad in [
            "", "bad name", "bad:name", "bad.name", "bad/name", &long_name,
        ] {
            assert!(
                validate_mcp_servers(&[McpServerConfig::test_local(bad)]).is_err(),
                "local name '{bad}' must be rejected"
            );
        }
        let max_len = "a".repeat(32);
        validate_mcp_servers(&[McpServerConfig::test_local(&max_len)]).unwrap();

        // Local entry must reject client_id / client_secret
        let mut local_with_id = McpServerConfig::test_local("fs");
        local_with_id.client_id = "id".to_string();
        assert!(validate_mcp_servers(&[local_with_id]).is_err());

        let mut local_with_secret = McpServerConfig::test_local("fs");
        local_with_secret.client_secret = "sec".to_string();
        assert!(validate_mcp_servers(&[local_with_secret]).is_err());

        // Cloud entry must reject name / description
        let mut cloud_with_name = McpServerConfig::test_cloud("https://mcp.example.com/mcp");
        cloud_with_name.name = "custom".to_string();
        assert!(validate_mcp_servers(&[cloud_with_name]).is_err());

        let mut cloud_with_desc = McpServerConfig::test_cloud("https://mcp.example.com/mcp");
        cloud_with_desc.description = "desc".to_string();
        assert!(validate_mcp_servers(&[cloud_with_desc]).is_err());

        // Cloud OAuth credentials must be paired (both empty or both non-empty)
        let mut only_id = McpServerConfig::test_cloud("https://mcp.example.com/mcp");
        only_id.client_id = "cid".to_string();
        assert!(validate_mcp_servers(&[only_id]).is_err());

        let mut only_secret = McpServerConfig::test_cloud("https://mcp.example.com/mcp");
        only_secret.client_secret = "csec".to_string();
        assert!(validate_mcp_servers(&[only_secret]).is_err());

        let mut paired = McpServerConfig::test_cloud("https://mcp.example.com/mcp");
        paired.client_id = "cid".to_string();
        paired.client_secret = "csec".to_string();
        validate_mcp_servers(&[paired]).unwrap();

        // Global name uniqueness spans both local and cloud derived names
        let local_same = McpServerConfig::test_local("mcp_example_com");
        let cloud_same = McpServerConfig::test_cloud("https://mcp.example.com/mcp");
        let err = validate_mcp_servers(&[local_same, cloud_same]).unwrap_err();
        assert!(err.to_string().contains("duplicate mcp_servers name"));

        // Duplicate cloud derived names (same host, different paths) rejected
        let cloud_a = McpServerConfig::test_cloud("https://mcp.example.com/a");
        let cloud_b = McpServerConfig::test_cloud("https://mcp.example.com/b");
        assert!(validate_mcp_servers(&[cloud_a, cloud_b]).is_err());
    }

    #[test]
    fn derives_clean_deterministic_cloud_server_names() {
        let cases = [
            ("https://mcp.example.com/mcp", "mcp_example_com"),
            ("mcp.example.com/v1", "mcp_example_com"),
            ("https://MCP.Example.COM/mcp", "mcp_example_com"),
            ("http://127.0.0.1:8080/mcp", "127_0_0_1"),
            ("http://localhost:3000/mcp", "localhost"),
            ("http://[::1]:8080/mcp", "ip6_1"),
            ("http://[fd00::1]:8080/mcp", "fd00_1"),
        ];
        for (raw_url, expected) in cases {
            let url = normalize_mcp_http_url(raw_url).unwrap();
            let derived = derive_cloud_server_name(&url);
            assert_eq!(derived, expected, "url={raw_url}");
            validate_server_name(&derived).unwrap();
        }

        // Overlong domain uses 23-char prefix + '_' + 8-char SHA-256 hex
        let long_a =
            normalize_mcp_http_url("https://very-long-subdomain-alpha.mcp.enterprise.example.com")
                .unwrap();
        let long_b =
            normalize_mcp_http_url("https://very-long-subdomain-alpha.mcp.enterprise.other.com")
                .unwrap();
        let name_a = derive_cloud_server_name(&long_a);
        let name_b = derive_cloud_server_name(&long_b);
        assert_eq!(name_a.len(), 32);
        assert_eq!(name_b.len(), 32);
        assert_ne!(name_a, name_b);
        assert_eq!(name_a, derive_cloud_server_name(&long_a));
        validate_server_name(&name_a).unwrap();
        validate_server_name(&name_b).unwrap();
    }

    #[test]
    fn validates_http_url_normalization_and_network_policy() {
        // Bare host/path auto-prefixes https:// (including query containing "://")
        assert_eq!(
            normalize_mcp_http_url("mcp.example.com").unwrap().as_str(),
            "https://mcp.example.com/"
        );
        assert_eq!(
            normalize_mcp_http_url("mcp.example.com/v1/mcp")
                .unwrap()
                .as_str(),
            "https://mcp.example.com/v1/mcp"
        );
        assert_eq!(
            normalize_mcp_http_url("mcp.example.com/mcp?next=https://other")
                .unwrap()
                .as_str(),
            "https://mcp.example.com/mcp?next=https://other"
        );
        assert_eq!(
            normalize_mcp_http_url("mcp.example.com:8443/mcp")
                .unwrap()
                .as_str(),
            "https://mcp.example.com:8443/mcp"
        );
        assert_eq!(
            normalize_mcp_http_url("[::1]:8080/mcp").unwrap().as_str(),
            "https://[::1]:8080/mcp"
        );

        // Public, loopback, RFC1918, and IPv6 ULA endpoints are allowed
        for allowed in [
            "https://mcp.example.com/mcp",
            "https://8.8.8.8/mcp",
            "https://[2606:4700:4700::1111]/mcp",
            "http://localhost:8080/mcp",
            "http://127.0.0.1:8080/mcp",
            "http://10.0.0.5:3000/mcp",
            "http://172.16.0.5:3000/mcp",
            "http://192.168.1.5:3000/mcp",
            "http://[::1]:8080/mcp",
            "http://[fd00::1]:8080/mcp",
            "http://[::ffff:127.0.0.1]:8080/mcp",
            "http://[::ffff:10.0.0.5]:8080/mcp",
        ] {
            assert!(
                normalize_mcp_http_url(allowed).is_ok(),
                "must accept {allowed}"
            );
        }

        // Bad schemes, scheme-relative URLs, empty/non-numeric ports, embedded creds, and blocked IPs rejected
        for rejected in [
            "",
            "   ",
            "//mcp.example.com/mcp",
            "/mcp",
            "javascript:",
            "javascript:/alert(1)",
            "javascript:alert(1)",
            "file:/etc/passwd",
            "data:",
            "data:text/plain,hello",
            "http:/example.com",
            "https:/example.com",
            "http:80/mcp",
            "tel:12345",
            "mailto:user@example.com",
            "about:blank",
            "urn:isbn:1234",
            "blob:https://example.com/1",
            "mcp.example.com:/mcp",
            "mcp.example.com:abc/mcp",
            "[::1]:/mcp",
            "ftp://mcp.example.com/mcp",
            "ws://mcp.example.com/mcp",
            "https://user:pass@mcp.example.com/mcp",
            "https://user@mcp.example.com/mcp",
            "http://0.0.0.0:8080/mcp",
            "http://[::]:8080/mcp",
            "http://169.254.169.254/latest/meta-data",
            "http://[fe80::1]/mcp",
            "http://224.0.0.1/mcp",
            "http://255.255.255.255/mcp",
            "http://[ff02::1]/mcp",
            "http://[::ffff:169.254.169.254]/mcp",
            "http://[::ffff:0.0.0.0]/mcp",
            "http://100.64.0.1/mcp",
        ] {
            assert!(
                normalize_mcp_http_url(rejected).is_err(),
                "must reject {rejected}"
            );
        }
    }

    #[test]
    fn ip_classifiers_handle_public_private_and_blocked_ranges() {
        assert!(is_public_ip("1.1.1.1".parse().unwrap()));
        assert!(is_public_ip("::ffff:8.8.8.8".parse().unwrap()));
        assert!(!is_public_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("10.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("fc00::1".parse().unwrap()));
        assert!(!is_public_ip("2001:db8::1".parse().unwrap()));

        assert!(is_allowed_mcp_ip("1.1.1.1".parse().unwrap()));
        assert!(is_allowed_mcp_ip("127.0.0.1".parse().unwrap()));
        assert!(is_allowed_mcp_ip("::1".parse().unwrap()));
        assert!(is_allowed_mcp_ip("10.0.0.1".parse().unwrap()));
        assert!(is_allowed_mcp_ip("192.168.0.1".parse().unwrap()));
        assert!(is_allowed_mcp_ip("fd00::1".parse().unwrap()));
        assert!(is_allowed_mcp_ip("fc00::1".parse().unwrap()));

        assert!(!is_allowed_mcp_ip("0.0.0.0".parse().unwrap()));
        assert!(!is_allowed_mcp_ip("::".parse().unwrap()));
        assert!(!is_allowed_mcp_ip("169.254.169.254".parse().unwrap()));
        assert!(!is_allowed_mcp_ip("fe80::1".parse().unwrap()));
        assert!(!is_allowed_mcp_ip(
            "::ffff:169.254.169.254".parse().unwrap()
        ));
        assert!(!is_allowed_mcp_ip("100.64.0.1".parse().unwrap()));
        assert!(!is_allowed_mcp_ip("224.0.0.1".parse().unwrap()));
        assert!(!is_allowed_mcp_ip("ff02::1".parse().unwrap()));
    }
}
