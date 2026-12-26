export type ReplyMode = 'private' | 'channel' | 'server';
export type WebSearchProvider = 'exa' | 'parallel';
export type TtsProvider = 'mimo' | 'openai-compatibility';
export type MusicBackendType = 'ts3audiobot' | 'tsmusicbot' | 'tsbot_backend';
export type ImPlatform = 'telegram' | 'satori';
export type LogLevel = 'trace' | 'debug' | 'info' | 'warn' | 'error';
export type McpServerKind = 'local' | 'cloud';

export const REPLY_MODES: readonly ReplyMode[] = [
  'private',
  'channel',
  'server',
];

export const WEB_SEARCH_PROVIDERS: readonly WebSearchProvider[] = [
  'exa',
  'parallel',
];

export const TTS_PROVIDERS: readonly TtsProvider[] = [
  'mimo',
  'openai-compatibility',
];

export const MUSIC_BACKENDS: readonly MusicBackendType[] = [
  'ts3audiobot',
  'tsmusicbot',
  'tsbot_backend',
];

export const IM_PLATFORMS: readonly ImPlatform[] = ['telegram', 'satori'];

export const LOG_LEVELS: readonly LogLevel[] = [
  'trace',
  'debug',
  'info',
  'warn',
  'error',
];

export const DEFAULT_REGULAR_TOOLS = [
  'get_client_info',
  'music_control',
  'web_search',
  'web_fetch',
  'send_message',
  'memory',
  'schedule',
] as const;

export type DefaultRegularToolName = (typeof DEFAULT_REGULAR_TOOLS)[number];

export const DEFAULT_RESTRICTED_TOOLS = [
  'kick_client',
  'ban_client',
  'move_client',
  'poke_client',
  'voice_replay',
  'memory:bind',
  'schedule:tts',
] as const;

export type DefaultRestrictedToolName =
  (typeof DEFAULT_RESTRICTED_TOOLS)[number];

export const ALL_BUILTIN_TOOLS = [
  ...DEFAULT_REGULAR_TOOLS,
  ...DEFAULT_RESTRICTED_TOOLS,
] as const;

export type BuiltinToolName = (typeof ALL_BUILTIN_TOOLS)[number];

export const DEFAULT_CHANNEL_ADMIN_ALIAS = '@default_channel_admin' as const;
export const DEFAULT_TRUSTED_ROLE = 'admin' as const;
export const DEFAULT_ADMIN_SERVER_GROUP = 'Server Admin' as const;

export type GroupMatcher = number | string;

export interface BotConfig {
  nickname: string;
  trigger_prefixes: string[];
  respond_to_private: boolean;
  default_reply_mode: ReplyMode;
}

export interface LlmConfig {
  api_key: string;
  base_url: string;
  model: string;
  omni_model: boolean;
  max_context_turns: number;
}

export interface WebSearchConfig {
  provider: WebSearchProvider;
}

export interface HeadlessSttConfig {
  enabled: boolean;
  provider: string;
  base_url: string;
  api_key: string;
  model: string;
  language: string;
}

export interface HeadlessWakewordConfig {
  enabled: boolean;
  model: string;
  window_secs: number;
}

export interface HeadlessTtsConfig {
  enabled: boolean;
  provider: TtsProvider;
  base_url: string;
  api_key: string;
  model: string;
  voice: string;
}

export interface HeadlessConfig {
  server_address: string;
  server_port: number;
  server_password: string;
  channel_password: string;
  channel_id: string;
  stt: HeadlessSttConfig;
  wakeword: HeadlessWakewordConfig;
  tts: HeadlessTtsConfig;
}

export interface VoiceReplayConfig {
  enabled: boolean;
  window_secs: number;
  direct_commands: string[];
}

export interface MusicBackendConfig {
  enabled: boolean;
  backend: MusicBackendType;
  base_url: string;
  musicbot_name: string;
}

export interface ImConnectorConfig {
  id: string;
  platform: ImPlatform;
  enabled: boolean;
  writable: boolean;
  allowed_chats: string[];
  allowed_users: string[];
  trigger_prefixes: string[];
  trusted_users: string[];
  trusted_role: string;
  bot_token: string;
  api_base_url: string;
  endpoint: string;
  token: string;
  satori_platform: string;
  satori_self_id: string;
}

export interface LocalMcpServerConfig {
  kind: 'local';
  name: string;
  description: string;
  command: string;
}

export interface CloudMcpServerConfig {
  kind: 'cloud';
  url: string;
  client_id: string;
  client_secret: string;
}

export type McpServerConfig = LocalMcpServerConfig | CloudMcpServerConfig;

export interface MemoryConfig {
  enabled: boolean;
}

export interface ScheduleConfig {
  enabled: boolean;
}

export interface LoggingConfig {
  file_level: LogLevel;
  max_log_days: number;
}

export interface SettingsConfig {
  bot: BotConfig;
  llm: LlmConfig;
  web_search: WebSearchConfig;
  headless: HeadlessConfig;
  voice_replay: VoiceReplayConfig;
  music_backend: MusicBackendConfig;
  im_connectors: ImConnectorConfig[];
  mcp_servers: McpServerConfig[];
  memory: MemoryConfig;
  schedule: ScheduleConfig;
  logging: LoggingConfig;
}

export interface DefaultAclConfig {
  deny_tools: string[];
  extra_tools: string[];
}

export interface AdminAclConfig {
  server_groups: GroupMatcher[];
  channel_groups: GroupMatcher[];
  uids: string[];
  extra_tools: string[];
}

export interface AclRoleConfig {
  name: string;
  server_groups: GroupMatcher[];
  channel_groups: GroupMatcher[];
  uids: string[];
  allow_tools: string[];
  can_target_admins: boolean;
}

export interface AclConfig {
  default: DefaultAclConfig;
  admin: AdminAclConfig;
  roles: AclRoleConfig[];
}

export const DEFAULT_TELEGRAM_API_BASE_URL = 'https://api.telegram.org';
export const DEFAULT_SATORI_ENDPOINT = 'http://127.0.0.1:5500/v1';

/**
 * Defaults matching the shipped `examples/config/settings.toml` baseline for new configs.
 */
export function createDefaultSettings(): SettingsConfig {
  return {
    bot: {
      nickname: 'TSClaw',
      trigger_prefixes: ['!tsclaw', '!bot', '@TSClaw'],
      respond_to_private: true,
      default_reply_mode: 'channel',
    },
    llm: {
      api_key: '',
      base_url: 'https://api.openai.com/v1',
      model: 'gpt-4o',
      omni_model: false,
      max_context_turns: 3,
    },
    web_search: {
      provider: 'exa',
    },
    headless: {
      server_address: '127.0.0.1',
      server_port: 9987,
      server_password: '',
      channel_password: '',
      channel_id: '',
      stt: {
        enabled: false,
        provider: 'openai-compatibility',
        base_url: 'http://stt-api:9000/inference',
        api_key: '',
        model: 'ggml-large-v3-turbo',
        language: 'zh',
      },
      wakeword: {
        enabled: false,
        model: 'wakeword.onnx',
        window_secs: 10,
      },
      tts: {
        enabled: false,
        provider: 'mimo',
        base_url: 'https://api.xiaomimimo.com/v1',
        api_key: '',
        model: 'mimo-v2.5-tts',
        voice: 'mimo_default',
      },
    },
    voice_replay: {
      enabled: true,
      window_secs: 30,
      direct_commands: ['!replay', '!回放'],
    },
    music_backend: {
      enabled: true,
      backend: 'ts3audiobot',
      base_url: '',
      musicbot_name: 'TS3AudioBot',
    },
    im_connectors: [],
    mcp_servers: [],
    memory: {
      enabled: false,
    },
    schedule: {
      enabled: false,
    },
    logging: {
      file_level: 'debug',
      max_log_days: 7,
    },
  };
}

/**
 * Defaults matching Rust `AppConfig::default()` (`#[serde(default)]`) for filling omitted keys
 * when parsing partial `settings.toml` files.
 */
export function createRustDefaultSettings(): SettingsConfig {
  return {
    bot: {
      nickname: 'TSClaw',
      trigger_prefixes: ['!tsclaw', '!bot', '@TSClaw'],
      respond_to_private: true,
      default_reply_mode: 'private',
    },
    llm: {
      api_key: '',
      base_url: 'https://api.openai.com/v1',
      model: 'gpt-4o',
      omni_model: false,
      max_context_turns: 0,
    },
    web_search: {
      provider: 'exa',
    },
    headless: {
      server_address: '127.0.0.1',
      server_port: 9987,
      server_password: '',
      channel_password: '',
      channel_id: '',
      stt: {
        enabled: false,
        provider: 'openai-compatibility',
        base_url: '',
        api_key: '',
        model: '',
        language: 'zh',
      },
      wakeword: {
        enabled: false,
        model: '',
        window_secs: 10,
      },
      tts: {
        enabled: false,
        provider: 'openai-compatibility',
        base_url: '',
        api_key: '',
        model: 'gpt-4o-mini-tts',
        voice: 'alloy',
      },
    },
    voice_replay: {
      enabled: true,
      window_secs: 30,
      direct_commands: ['!replay', '!回放'],
    },
    music_backend: {
      enabled: false,
      backend: 'ts3audiobot',
      base_url: '',
      musicbot_name: 'TS3AudioBot',
    },
    im_connectors: [],
    mcp_servers: [],
    memory: {
      enabled: false,
    },
    schedule: {
      enabled: false,
    },
    logging: {
      file_level: 'debug',
      max_log_days: 7,
    },
  };
}

/**
 * Defaults for new `acl.toml` files in the configurator (includes a `channel_admin` preset role).
 */
export function createDefaultAcl(): AclConfig {
  return {
    default: {
      deny_tools: [],
      extra_tools: [],
    },
    admin: {
      server_groups: [DEFAULT_ADMIN_SERVER_GROUP],
      channel_groups: [],
      uids: [],
      extra_tools: [],
    },
    roles: [createChannelAdminRolePreset()],
  };
}

/**
 * Defaults matching Rust `AclConfig::default()` (`#[serde(default)]`) for omitted sections
 * when parsing partial `acl.toml` files.
 */
export function createRustDefaultAcl(): AclConfig {
  return {
    default: {
      deny_tools: [],
      extra_tools: [],
    },
    admin: {
      server_groups: [DEFAULT_ADMIN_SERVER_GROUP],
      channel_groups: [],
      uids: [],
      extra_tools: [],
    },
    roles: [],
  };
}

export function createDefaultImConnector(
  platform: ImPlatform,
): ImConnectorConfig {
  if (platform === 'telegram') {
    return {
      id: 'tg-main',
      platform: 'telegram',
      enabled: false,
      writable: false,
      allowed_chats: [],
      allowed_users: [],
      trigger_prefixes: ['!claw', '!bot'],
      trusted_users: [],
      trusted_role: DEFAULT_TRUSTED_ROLE,
      bot_token: '',
      api_base_url: DEFAULT_TELEGRAM_API_BASE_URL,
      endpoint: '',
      token: '',
      satori_platform: '',
      satori_self_id: '',
    };
  }
  return {
    id: 'satori-qq',
    platform: 'satori',
    enabled: false,
    writable: false,
    allowed_chats: [],
    allowed_users: [],
    trigger_prefixes: ['!claw', '!bot'],
    trusted_users: [],
    trusted_role: DEFAULT_TRUSTED_ROLE,
    bot_token: '',
    api_base_url: DEFAULT_TELEGRAM_API_BASE_URL,
    endpoint: DEFAULT_SATORI_ENDPOINT,
    token: '',
    satori_platform: '',
    satori_self_id: '',
  };
}

export function createDefaultMcpServer(kind: 'local'): LocalMcpServerConfig;
export function createDefaultMcpServer(kind: 'cloud'): CloudMcpServerConfig;
export function createDefaultMcpServer(kind: McpServerKind): McpServerConfig;
export function createDefaultMcpServer(kind: McpServerKind): McpServerConfig {
  if (kind === 'local') {
    return {
      kind: 'local',
      name: '',
      description: '',
      command: '',
    };
  }
  return {
    kind: 'cloud',
    url: '',
    client_id: '',
    client_secret: '',
  };
}

export function createDefaultAclRole(): AclRoleConfig {
  return {
    name: '',
    server_groups: [],
    channel_groups: [],
    uids: [],
    allow_tools: [],
    can_target_admins: false,
  };
}

export function createChannelAdminRolePreset(): AclRoleConfig {
  return {
    name: 'channel_admin',
    server_groups: [],
    channel_groups: [DEFAULT_CHANNEL_ADMIN_ALIAS],
    uids: [],
    allow_tools: ['kick_client', 'move_client', 'schedule:tts'],
    can_target_admins: false,
  };
}

// ---------------------------------------------------------------------------
// MCP Server Name, URL Normalization, IP Policy, and Synchronous SHA-256
// Mirrors `src/config/mcp.rs` byte-for-byte.
// ---------------------------------------------------------------------------

const MAX_SERVER_NAME_LEN = 32;
const DERIVED_NAME_HASH_HEX_LEN = 8;
const DERIVED_NAME_PREFIX_LEN =
  MAX_SERVER_NAME_LEN - 1 - DERIVED_NAME_HASH_HEX_LEN;

const SERVER_NAME_RE = /^[A-Za-z0-9_-]{1,32}$/;

const KNOWN_URI_SCHEMES = new Set([
  'javascript',
  'data',
  'file',
  'mailto',
  'ftp',
  'ws',
  'wss',
  'http',
  'https',
  'tel',
  'urn',
  'about',
  'blob',
]);

export type McpUrlErrorCode =
  | 'empty'
  | 'scheme_relative'
  | 'missing_host'
  | 'invalid_port'
  | 'unsupported_scheme'
  | 'invalid_url'
  | 'embedded_credentials'
  | 'blocked_ip';

export type McpUrlValidationResult =
  | { ok: true; url: URL; code?: undefined; detail?: undefined }
  | { ok: false; url?: undefined; code: McpUrlErrorCode; detail: string };

export function isValidMcpServerName(name: string): boolean {
  return SERVER_NAME_RE.test(name);
}

function hasExplicitSchemePrefix(raw: string): boolean {
  const pos = raw.indexOf('://');
  if (pos <= 0) {
    return false;
  }
  const scheme = raw.slice(0, pos);
  return /^[A-Za-z][A-Za-z0-9+.-]*$/.test(scheme);
}

function parseIpv4(host: string): [number, number, number, number] | null {
  const parts = host.split('.');
  if (parts.length !== 4) {
    return null;
  }
  const octets: number[] = [];
  for (const part of parts) {
    if (!/^\d{1,3}$/.test(part)) {
      return null;
    }
    const n = Number(part);
    if (n > 255) {
      return null;
    }
    octets.push(n);
  }
  return [octets[0], octets[1], octets[2], octets[3]];
}

function parseIpv6(raw: string): number[] | null {
  const inner =
    raw.startsWith('[') && raw.endsWith(']') ? raw.slice(1, -1) : raw;
  if (!inner) {
    return null;
  }

  let input = inner;
  let embeddedV4: [number, number, number, number] | null = null;
  const lastColon = input.lastIndexOf(':');
  if (lastColon !== -1 && input.slice(lastColon + 1).includes('.')) {
    embeddedV4 = parseIpv4(input.slice(lastColon + 1));
    if (!embeddedV4) {
      return null;
    }
    const hi = ((embeddedV4[0] << 8) | embeddedV4[1]).toString(16);
    const lo = ((embeddedV4[2] << 8) | embeddedV4[3]).toString(16);
    input = `${input.slice(0, lastColon + 1)}${hi}:${lo}`;
  }

  const doubleColonParts = input.split('::');
  if (doubleColonParts.length > 2) {
    return null;
  }

  const parseSide = (side: string): number[] | null => {
    if (!side) {
      return [];
    }
    const pieces = side.split(':');
    const nums: number[] = [];
    for (const piece of pieces) {
      if (!/^[0-9a-fA-F]{1,4}$/.test(piece)) {
        return null;
      }
      nums.push(parseInt(piece, 16));
    }
    return nums;
  };

  if (doubleColonParts.length === 1) {
    const groups = parseSide(doubleColonParts[0]);
    return groups && groups.length === 8 ? groups : null;
  }

  const left = parseSide(doubleColonParts[0]);
  const right = parseSide(doubleColonParts[1]);
  if (!left || !right) {
    return null;
  }
  const missing = 8 - (left.length + right.length);
  if (missing < 1) {
    return null;
  }
  return [...left, ...new Array<number>(missing).fill(0), ...right];
}

function ipv6ToMappedIpv4(
  segments: number[],
): [number, number, number, number] | null {
  if (
    segments.length === 8 &&
    segments[0] === 0 &&
    segments[1] === 0 &&
    segments[2] === 0 &&
    segments[3] === 0 &&
    segments[4] === 0 &&
    segments[5] === 0xffff
  ) {
    return [
      (segments[6] >> 8) & 0xff,
      segments[6] & 0xff,
      (segments[7] >> 8) & 0xff,
      segments[7] & 0xff,
    ];
  }
  return null;
}

function isPublicIpv4(octets: [number, number, number, number]): boolean {
  const [a, b, c] = octets;
  if (
    a === 0 ||
    a === 10 ||
    (a === 100 && b >= 64 && b <= 127) ||
    a === 127 ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 0 && c === 0) ||
    (a === 192 && b === 0 && c === 2) ||
    (a === 192 && b === 88 && c === 99) ||
    (a === 192 && b === 168) ||
    (a === 198 && (b === 18 || b === 19)) ||
    (a === 198 && b === 51 && c === 100) ||
    (a === 203 && b === 0 && c === 113) ||
    a >= 224
  ) {
    return false;
  }
  return true;
}

function isAllowedMcpIpv4(octets: [number, number, number, number]): boolean {
  if (isPublicIpv4(octets)) {
    return true;
  }
  const [a, b] = octets;
  const isLoopback = a === 127;
  const isPrivate =
    a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168);
  return isLoopback || isPrivate;
}

function isPublicIpv6(segments: number[]): boolean {
  const mapped = ipv6ToMappedIpv4(segments);
  if (mapped) {
    return isPublicIpv4(mapped);
  }
  const isUnspecified = segments.every((s) => s === 0);
  const isLoopback =
    segments[0] === 0 &&
    segments[1] === 0 &&
    segments[2] === 0 &&
    segments[3] === 0 &&
    segments[4] === 0 &&
    segments[5] === 0 &&
    segments[6] === 0 &&
    segments[7] === 1;
  const isMulticast = (segments[0] & 0xff00) === 0xff00;
  if (isUnspecified || isLoopback || isMulticast) {
    return false;
  }

  const globalUnicast = (segments[0] & 0xe000) === 0x2000;
  if (!globalUnicast) {
    return false;
  }
  if (
    (segments[0] === 0x2001 &&
      (segments[1] === 0 ||
        segments[1] === 0x0002 ||
        segments[1] === 0x0db8 ||
        (segments[1] & 0xfff0) === 0x0010 ||
        (segments[1] & 0xfff0) === 0x0020)) ||
    segments[0] === 0x2002 ||
    (segments[0] & 0xfff0) === 0x3ff0
  ) {
    return false;
  }
  return true;
}

function isAllowedMcpIpv6(segments: number[]): boolean {
  const mapped = ipv6ToMappedIpv4(segments);
  if (mapped) {
    return isAllowedMcpIpv4(mapped);
  }
  if (isPublicIpv6(segments)) {
    return true;
  }
  const isLoopback =
    segments[0] === 0 &&
    segments[1] === 0 &&
    segments[2] === 0 &&
    segments[3] === 0 &&
    segments[4] === 0 &&
    segments[5] === 0 &&
    segments[6] === 0 &&
    segments[7] === 1;
  const isUla = (segments[0] & 0xfe00) === 0xfc00;
  return isLoopback || isUla;
}

function authoritySegment(explicitUrl: string): string {
  const schemeSep = explicitUrl.indexOf('://');
  if (schemeSep === -1) {
    return '';
  }
  const afterScheme = explicitUrl.slice(schemeSep + 3);
  const endMatch = afterScheme.search(/[/?#]/);
  return endMatch === -1 ? afterScheme : afterScheme.slice(0, endMatch);
}

function validateExplicitMcpHttpUrl(raw: string): McpUrlValidationResult {
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    return { ok: false, code: 'invalid_url', detail: raw };
  }

  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    return {
      ok: false,
      code: 'unsupported_scheme',
      detail: parsed.protocol.replace(/:$/, ''),
    };
  }

  if (
    parsed.username !== '' ||
    parsed.password !== '' ||
    authoritySegment(raw).includes('@')
  ) {
    return {
      ok: false,
      code: 'embedded_credentials',
      detail: raw,
    };
  }

  const hostname = parsed.hostname;
  if (!hostname || !hostname.trim()) {
    return { ok: false, code: 'missing_host', detail: raw };
  }

  if (hostname.startsWith('[') && hostname.endsWith(']')) {
    const segments = parseIpv6(hostname);
    if (!segments) {
      return { ok: false, code: 'invalid_url', detail: raw };
    }
    if (!isAllowedMcpIpv6(segments)) {
      return {
        ok: false,
        code: 'blocked_ip',
        detail: hostname.slice(1, -1),
      };
    }
  } else {
    const ipv4 = parseIpv4(hostname);
    if (ipv4 && !isAllowedMcpIpv4(ipv4)) {
      return { ok: false, code: 'blocked_ip', detail: hostname };
    }
  }

  return { ok: true, url: parsed };
}

export function validateMcpHttpUrl(rawUrl: string): McpUrlValidationResult {
  const trimmed = rawUrl.trim();
  if (!trimmed) {
    return { ok: false, code: 'empty', detail: '' };
  }
  if (trimmed.startsWith('//')) {
    return { ok: false, code: 'scheme_relative', detail: trimmed };
  }
  if (hasExplicitSchemePrefix(trimmed)) {
    return validateExplicitMcpHttpUrl(trimmed);
  }

  const endIdx = trimmed.search(/[/?#]/);
  const authority = endIdx === -1 ? trimmed : trimmed.slice(0, endIdx);
  if (!authority) {
    return { ok: false, code: 'missing_host', detail: trimmed };
  }

  if (authority.startsWith('[')) {
    const closeBracket = authority.indexOf(']');
    if (closeBracket !== -1) {
      const rest = authority.slice(closeBracket + 1);
      if (rest.startsWith(':')) {
        const port = rest.slice(1);
        if (!port || !/^\d+$/.test(port)) {
          return { ok: false, code: 'invalid_port', detail: port };
        }
      }
    }
  } else {
    const colonIdx = authority.indexOf(':');
    if (colonIdx !== -1) {
      const hostPart = authority.slice(0, colonIdx);
      const portPart = authority.slice(colonIdx + 1);
      if (KNOWN_URI_SCHEMES.has(hostPart.toLowerCase())) {
        return {
          ok: false,
          code: 'unsupported_scheme',
          detail: hostPart,
        };
      }
      if (!portPart || !/^\d+$/.test(portPart)) {
        return { ok: false, code: 'invalid_port', detail: portPart };
      }
    }
  }

  return validateExplicitMcpHttpUrl(`https://${trimmed}`);
}

export function normalizeMcpHttpUrl(rawUrl: string): URL | null {
  const res = validateMcpHttpUrl(rawUrl);
  return res.ok ? res.url : null;
}

// Pure-TypeScript synchronous SHA-256 (FIPS 180-4) for browser & Bun compatibility.
const SHA256_K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1,
  0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
  0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
  0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
  0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
  0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
  0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
  0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
  0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function rotr(x: number, n: number): number {
  return (x >>> n) | (x << (32 - n));
}

function utf8Bytes(text: string): Uint8Array {
  if (typeof TextEncoder !== 'undefined') {
    return new TextEncoder().encode(text);
  }
  const bytes: number[] = [];
  for (let i = 0; i < text.length; i += 1) {
    let code = text.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
      const low = text.charCodeAt(i + 1);
      if (low >= 0xdc00 && low <= 0xdfff) {
        code = ((code - 0xd800) << 10) + (low - 0xdc00) + 0x10000;
        i += 1;
      }
    }
    if (code < 0x80) {
      bytes.push(code);
    } else if (code < 0x800) {
      bytes.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
    } else if (code < 0x10000) {
      bytes.push(
        0xe0 | (code >> 12),
        0x80 | ((code >> 6) & 0x3f),
        0x80 | (code & 0x3f),
      );
    } else {
      bytes.push(
        0xf0 | (code >> 18),
        0x80 | ((code >> 12) & 0x3f),
        0x80 | ((code >> 6) & 0x3f),
        0x80 | (code & 0x3f),
      );
    }
  }
  return new Uint8Array(bytes);
}

export function sha256Hex(input: string): string {
  const msg = utf8Bytes(input);
  const bitLenHi = Math.floor((msg.length * 8) / 0x100000000);
  const bitLenLo = (msg.length * 8) >>> 0;

  const paddedLen = Math.ceil((msg.length + 9) / 64) * 64;
  const padded = new Uint8Array(paddedLen);
  padded.set(msg);
  padded[msg.length] = 0x80;

  const view = new DataView(padded.buffer);
  view.setUint32(paddedLen - 8, bitLenHi, false);
  view.setUint32(paddedLen - 4, bitLenLo, false);

  let h0 = 0x6a09e667;
  let h1 = 0xbb67ae85;
  let h2 = 0x3c6ef372;
  let h3 = 0xa54ff53a;
  let h4 = 0x510e527f;
  let h5 = 0x9b05688c;
  let h6 = 0x1f83d9ab;
  let h7 = 0x5be0cd19;

  const w = new Uint32Array(64);

  for (let offset = 0; offset < paddedLen; offset += 64) {
    for (let i = 0; i < 16; i += 1) {
      w[i] = view.getUint32(offset + i * 4, false);
    }
    for (let i = 16; i < 64; i += 1) {
      const s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      const s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
    }

    let a = h0;
    let b = h1;
    let c = h2;
    let d = h3;
    let e = h4;
    let f = h5;
    let g = h6;
    let h = h7;

    for (let i = 0; i < 64; i += 1) {
      const S1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
      const ch = (e & f) ^ (~e & g);
      const temp1 = (h + S1 + ch + SHA256_K[i] + w[i]) >>> 0;
      const S0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const temp2 = (S0 + maj) >>> 0;

      h = g;
      g = f;
      f = e;
      e = (d + temp1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (temp1 + temp2) >>> 0;
    }

    h0 = (h0 + a) >>> 0;
    h1 = (h1 + b) >>> 0;
    h2 = (h2 + c) >>> 0;
    h3 = (h3 + d) >>> 0;
    h4 = (h4 + e) >>> 0;
    h5 = (h5 + f) >>> 0;
    h6 = (h6 + g) >>> 0;
    h7 = (h7 + h) >>> 0;
  }

  return [h0, h1, h2, h3, h4, h5, h6, h7]
    .map((word) => word.toString(16).padStart(8, '0'))
    .join('');
}

export function deriveCloudMcpNameFromUrl(url: URL): string {
  const rawHost = url.hostname || 'mcp';
  const isIpv6 = rawHost.startsWith('[') && rawHost.endsWith(']');
  const lower = rawHost
    .replace(/^\[+/, '')
    .replace(/\]+$/, '')
    .replace(/\.+$/, '')
    .toLowerCase();

  let mapped = '';
  for (let i = 0; i < lower.length; i += 1) {
    const ch = lower[i];
    if (/^[A-Za-z0-9_-]$/.test(ch)) {
      mapped += ch;
    } else {
      mapped += '_';
    }
  }

  if (isIpv6) {
    const collapsed = mapped.replace(/_+/g, '_').replace(/_+$/, '');
    if (!collapsed) {
      mapped = 'ip6';
    } else if (collapsed.startsWith('_')) {
      mapped = `ip6${collapsed}`;
    } else {
      mapped = collapsed;
    }
  }

  if (!mapped) {
    return 'mcp';
  }

  if (mapped.length <= MAX_SERVER_NAME_LEN) {
    return mapped;
  }

  const hash8 = sha256Hex(lower).slice(0, DERIVED_NAME_HASH_HEX_LEN);
  return `${mapped.slice(0, DERIVED_NAME_PREFIX_LEN)}_${hash8}`;
}

export function deriveCloudMcpName(rawUrl: string): string | null {
  const url = normalizeMcpHttpUrl(rawUrl);
  if (!url) {
    return null;
  }
  return deriveCloudMcpNameFromUrl(url);
}

export function resolvedMcpServerName(server: McpServerConfig): string | null {
  if (server.kind === 'local') {
    return isValidMcpServerName(server.name) ? server.name : null;
  }
  return deriveCloudMcpName(server.url);
}

export function collectMcpAclSuggestions(servers: McpServerConfig[]): string[] {
  const seen = new Set<string>();
  const suggestions: string[] = [];
  for (const server of servers) {
    const name = resolvedMcpServerName(server);
    if (!name) {
      continue;
    }
    const pattern = `mcp:${name}:*`;
    if (!seen.has(pattern)) {
      seen.add(pattern);
      suggestions.push(pattern);
    }
  }
  return suggestions;
}
