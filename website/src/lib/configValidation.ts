import {
  ALL_BUILTIN_TOOLS,
  type AclConfig,
  DEFAULT_CHANNEL_ADMIN_ALIAS,
  type GroupMatcher,
  IM_PLATFORMS,
  LOG_LEVELS,
  MUSIC_BACKENDS,
  REPLY_MODES,
  type SettingsConfig,
  TTS_PROVIDERS,
  WEB_SEARCH_PROVIDERS,
  deriveCloudMcpNameFromUrl,
  isValidMcpServerName,
  validateMcpHttpUrl,
} from './configSchema';

export type ValidationSeverity = 'error' | 'warning';
export type ValidationFile = 'settings' | 'acl';

export interface ValidationMessage {
  zh: string;
  en: string;
}

export interface ValidationIssue {
  id: string;
  file: ValidationFile;
  section: string;
  field: string;
  severity: ValidationSeverity;
  message: ValidationMessage;
}

export interface ParsedStdioCommand {
  env: Record<string, string>;
  program: string;
  args: string[];
}

export type StdioCommandErrorCode =
  | 'nul_byte'
  | 'empty'
  | 'unclosed_single_quote'
  | 'unclosed_double_quote'
  | 'dangling_backslash'
  | 'missing_executable'
  | 'empty_executable';

export type StdioCommandParseResult =
  | { ok: true; value: ParsedStdioCommand; code?: undefined; message?: undefined }
  | {
      ok: false;
      value?: undefined;
      code: StdioCommandErrorCode;
      message: ValidationMessage;
    };

const CONNECTOR_ID_RE = /^[A-Za-z0-9_-]+$/;
const ROLE_NAME_RE = /^[A-Za-z0-9_-]+$/;
const ENV_KEY_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;
const MAX_U32 = 0xffffffff;
const ALL_BUILTIN_TOOL_SET: ReadonlySet<string> = new Set(ALL_BUILTIN_TOOLS);

function isValidPositiveU32(value: number): boolean {
  return Number.isSafeInteger(value) && value > 0 && value <= MAX_U32;
}

function isHttpUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw);
    return (
      (parsed.protocol === 'http:' || parsed.protocol === 'https:') &&
      parsed.hostname.trim().length > 0
    );
  } catch {
    return false;
  }
}

function validateImBaseUrl(raw: string): ValidationMessage | null {
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    return {
      zh: '必须是合法的 HTTP(S) URL。',
      en: 'Must be a valid HTTP(S) URL.',
    };
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    return {
      zh: '协议必须是 http 或 https。',
      en: 'URL scheme must be http or https.',
    };
  }
  if (!parsed.hostname.trim()) {
    return {
      zh: 'URL 必须包含主机名。',
      en: 'URL must include a host.',
    };
  }
  const schemeSep = raw.indexOf('://');
  const afterScheme = schemeSep === -1 ? '' : raw.slice(schemeSep + 3);
  const authEnd = afterScheme.search(/[/?#]/);
  const authority = authEnd === -1 ? afterScheme : afterScheme.slice(0, authEnd);
  if (parsed.username !== '' || parsed.password !== '' || authority.includes('@')) {
    return {
      zh: '基地址不得包含内嵌用户名或密码。',
      en: 'Base URL must not embed credentials.',
    };
  }
  if (parsed.search !== '' || parsed.hash !== '' || raw.includes('?') || raw.includes('#')) {
    return {
      zh: '基地址不得包含查询参数（?）或锚点（#）。',
      en: 'Base URL must not include query parameters or fragments.',
    };
  }
  return null;
}

function hasBlankOrPaddedEntry(items: readonly string[]): boolean {
  return items.some((item) => item.trim().length === 0 || item.trim() !== item);
}

interface ShellToken {
  value: string;
  unquotedEqPos: number | null;
}

/**
 * Parses a POSIX shell stdio command string with leading `KEY=VAL` environment assignments.
 * Mirrors `parse_stdio_command` in `src/config/mcp.rs`.
 */
export function parseStdioCommand(raw: string): StdioCommandParseResult {
  if (raw.includes('\0')) {
    return {
      ok: false,
      code: 'nul_byte',
      message: {
        zh: '启动命令不能包含 NUL 空字节。',
        en: 'Command must not contain NUL bytes.',
      },
    };
  }

  const tokens: ShellToken[] = [];
  let current = '';
  let inToken = false;
  let hadQuoteOrEscape = false;
  let unquotedEqPos: number | null = null;

  let i = 0;
  while (i < raw.length) {
    const ch = raw[i];
    i += 1;

    if (/\s/.test(ch)) {
      if (inToken) {
        tokens.push({ value: current, unquotedEqPos });
        current = '';
        inToken = false;
        hadQuoteOrEscape = false;
        unquotedEqPos = null;
      }
    } else if (ch === "'") {
      inToken = true;
      hadQuoteOrEscape = true;
      let closed = false;
      while (i < raw.length) {
        const next = raw[i];
        i += 1;
        if (next === "'") {
          closed = true;
          break;
        }
        current += next;
      }
      if (!closed) {
        return {
          ok: false,
          code: 'unclosed_single_quote',
          message: {
            zh: '启动命令存在未闭合的单引号。',
            en: 'Command contains an unclosed single quote.',
          },
        };
      }
    } else if (ch === '"') {
      inToken = true;
      hadQuoteOrEscape = true;
      let closed = false;
      while (i < raw.length) {
        const next = raw[i];
        i += 1;
        if (next === '"') {
          closed = true;
          break;
        }
        if (next === '\\') {
          if (i >= raw.length) {
            return {
              ok: false,
              code: 'unclosed_double_quote',
              message: {
                zh: '启动命令存在未闭合的双引号。',
                en: 'Command contains an unclosed double quote.',
              },
            };
          }
          const escaped = raw[i];
          i += 1;
          if (
            escaped === '"' ||
            escaped === '\\' ||
            escaped === '$' ||
            escaped === '`'
          ) {
            current += escaped;
          } else {
            current += `\\${escaped}`;
          }
        } else {
          current += next;
        }
      }
      if (!closed) {
        return {
          ok: false,
          code: 'unclosed_double_quote',
          message: {
            zh: '启动命令存在未闭合的双引号。',
            en: 'Command contains an unclosed double quote.',
          },
        };
      }
    } else if (ch === '\\') {
      inToken = true;
      hadQuoteOrEscape = true;
      if (i >= raw.length) {
        return {
          ok: false,
          code: 'dangling_backslash',
          message: {
            zh: '启动命令末尾存在悬空反斜杠转义符。',
            en: 'Command ends with a dangling backslash.',
          },
        };
      }
      current += raw[i];
      i += 1;
    } else {
      inToken = true;
      if (ch === '=' && unquotedEqPos === null && !hadQuoteOrEscape) {
        unquotedEqPos = current.length;
      }
      current += ch;
    }
  }

  if (inToken) {
    tokens.push({ value: current, unquotedEqPos });
  }

  if (tokens.length === 0) {
    return {
      ok: false,
      code: 'empty',
      message: {
        zh: '本地 MCP 启动命令不能为空。',
        en: 'Local MCP command must not be empty.',
      },
    };
  }

  const env: Record<string, string> = {};
  let program: string | null = null;
  let argStart = tokens.length;

  for (let idx = 0; idx < tokens.length; idx += 1) {
    const token = tokens[idx];
    if (token.unquotedEqPos !== null) {
      const key = token.value.slice(0, token.unquotedEqPos);
      if (ENV_KEY_RE.test(key)) {
        env[key] = token.value.slice(token.unquotedEqPos + 1);
        continue;
      }
    }
    program = token.value;
    argStart = idx + 1;
    break;
  }

  if (program === null) {
    return {
      ok: false,
      code: 'missing_executable',
      message: {
        zh: '环境变量赋值后必须指定可执行命令。',
        en: 'Command must specify an executable after environment assignments.',
      },
    };
  }

  if (program.length === 0) {
    return {
      ok: false,
      code: 'empty_executable',
      message: {
        zh: '可执行命令名称不能为空。',
        en: 'Command executable must not be empty.',
      },
    };
  }

  const args = tokens.slice(argStart).map((t) => t.value);
  return { ok: true, value: { env, program, args } };
}

function mcpUrlErrorMessage(
  code:
    | 'empty'
    | 'scheme_relative'
    | 'missing_host'
    | 'invalid_port'
    | 'unsupported_scheme'
    | 'invalid_url'
    | 'embedded_credentials'
    | 'blocked_ip',
  detail: string,
): ValidationMessage {
  switch (code) {
    case 'empty':
      return {
        zh: '云端 MCP URL 不能为空。',
        en: 'Cloud MCP URL must not be empty.',
      };
    case 'scheme_relative':
      return {
        zh: '不允许使用 // 开头的协议相对 URL，请填写 http://、https:// 或裸域名。',
        en: 'Scheme-relative URLs (//...) are not allowed; use http://, https://, or a bare host.',
      };
    case 'missing_host':
      return {
        zh: '云端 MCP URL 必须包含主机名。',
        en: 'Cloud MCP URL must include a host.',
      };
    case 'invalid_port':
      return {
        zh: `云端 MCP URL 端口格式无效${detail ? `（${detail}）` : ''}。`,
        en: `Cloud MCP URL has an invalid port${detail ? ` (${detail})` : ''}.`,
      };
    case 'unsupported_scheme':
      return {
        zh: `不支持的 URL 协议 "${detail}"，仅允许 http:// 或 https://。`,
        en: `Unsupported URL scheme "${detail}" (only http:// and https:// are allowed).`,
      };
    case 'embedded_credentials':
      return {
        zh: '云端 MCP URL 不允许内嵌用户名或密码。',
        en: 'Embedded URL credentials are not allowed.',
      };
    case 'blocked_ip':
      return {
        zh: `IP 地址 ${detail} 被 MCP 出站网络策略禁止（拒绝未指定、链路本地、组播及保留网段）。`,
        en: `IP address ${detail} is blocked by the MCP network policy (unspecified, link-local, multicast, and reserved ranges are disallowed).`,
      };
    case 'invalid_url':
      return {
        zh: '云端 MCP URL 格式无效。',
        en: 'Cloud MCP URL is not a valid URL.',
      };
  }
}

export function isKnownBuiltinTool(name: string): boolean {
  return ALL_BUILTIN_TOOL_SET.has(name);
}

export function isValidMcpAclPattern(rule: string): boolean {
  if (rule === 'mcp:*') {
    return true;
  }
  if (!rule.startsWith('mcp:')) {
    return false;
  }
  const rest = rule.slice(4);
  const colonIdx = rest.indexOf(':');
  if (colonIdx === -1) {
    return false;
  }
  const server = rest.slice(0, colonIdx);
  const rawTool = rest.slice(colonIdx + 1);
  return (
    isValidMcpServerName(server) &&
    rawTool.length > 0 &&
    rawTool.trim() === rawTool
  );
}

export function isValidAclToolEntry(entry: string): boolean {
  return isKnownBuiltinTool(entry) || isValidMcpAclPattern(entry);
}

export function validateSettings(
  config: SettingsConfig,
  acl?: AclConfig,
): ValidationIssue[] {
  const issues: ValidationIssue[] = [];

  // [bot]
  if (!(REPLY_MODES as readonly string[]).includes(config.bot.default_reply_mode)) {
    issues.push({
      id: 'bot.default_reply_mode.invalid',
      file: 'settings',
      section: 'bot',
      field: 'bot.default_reply_mode',
      severity: 'error',
      message: {
        zh: 'bot.default_reply_mode 必须是 private、channel 或 server。',
        en: 'bot.default_reply_mode must be private, channel, or server.',
      },
    });
  }

  // [llm]
  if (config.llm.model.trim().length === 0) {
    issues.push({
      id: 'llm.model.empty',
      file: 'settings',
      section: 'llm',
      field: 'llm.model',
      severity: 'error',
      message: {
        zh: 'llm.model 不能为空。',
        en: 'llm.model must not be empty.',
      },
    });
  }

  if (!isHttpUrl(config.llm.base_url)) {
    issues.push({
      id: 'llm.base_url.invalid',
      file: 'settings',
      section: 'llm',
      field: 'llm.base_url',
      severity: 'error',
      message: {
        zh: 'llm.base_url 必须是合法的 http:// 或 https:// URL。',
        en: 'llm.base_url must be a valid http:// or https:// URL.',
      },
    });
  }

  if (
    !Number.isSafeInteger(config.llm.max_context_turns) ||
    config.llm.max_context_turns < 0
  ) {
    issues.push({
      id: 'llm.max_context_turns.invalid',
      file: 'settings',
      section: 'llm',
      field: 'llm.max_context_turns',
      severity: 'error',
      message: {
        zh: `llm.max_context_turns 必须是 0 到 ${Number.MAX_SAFE_INTEGER} 之间的整数。`,
        en: `llm.max_context_turns must be an integer between 0 and ${Number.MAX_SAFE_INTEGER}.`,
      },
    });
  }

  // [web_search]
  if (
    !(WEB_SEARCH_PROVIDERS as readonly string[]).includes(
      config.web_search.provider,
    )
  ) {
    issues.push({
      id: 'web_search.provider.invalid',
      file: 'settings',
      section: 'web_search',
      field: 'web_search.provider',
      severity: 'error',
      message: {
        zh: 'web_search.provider 必须是 exa 或 parallel。',
        en: 'web_search.provider must be exa or parallel.',
      },
    });
  }

  // [headless]
  if (
    !Number.isInteger(config.headless.server_port) ||
    config.headless.server_port < 1 ||
    config.headless.server_port > 65535
  ) {
    issues.push({
      id: 'headless.server_port.range',
      file: 'settings',
      section: 'headless',
      field: 'headless.server_port',
      severity: 'error',
      message: {
        zh: 'headless.server_port 必须是 1 到 65535 之间的整数。',
        en: 'headless.server_port must be an integer between 1 and 65535.',
      },
    });
  }

  if (config.llm.omni_model && config.headless.stt.enabled) {
    issues.push({
      id: 'headless.voice_input_conflict',
      file: 'settings',
      section: 'headless',
      field: 'headless.stt.enabled',
      severity: 'warning',
      message: {
        zh: '已开启 llm.omni_model：音频将直接送入多模态模型，headless.stt.enabled 会被忽略。',
        en: 'llm.omni_model is enabled: audio goes to the multimodal model directly, so headless.stt.enabled is ignored.',
      },
    });
  }

  // [headless.wakeword]
  const ww = config.headless.wakeword;
  if (
    !Number.isInteger(ww.window_secs) ||
    ww.window_secs < 1 ||
    ww.window_secs > 300
  ) {
    issues.push({
      id: 'headless.wakeword.window_secs.range',
      file: 'settings',
      section: 'headless',
      field: 'headless.wakeword.window_secs',
      severity: 'error',
      message: {
        zh: 'headless.wakeword.window_secs 必须在 1 到 300 秒之间。',
        en: 'headless.wakeword.window_secs must be in 1..=300.',
      },
    });
  }

  if (ww.enabled) {
    if (ww.model.trim().length === 0) {
      issues.push({
        id: 'headless.wakeword.model.empty',
        file: 'settings',
        section: 'headless',
        field: 'headless.wakeword.model',
        severity: 'error',
        message: {
          zh: '启用语音唤醒时，headless.wakeword.model 不能为空。',
          en: 'headless.wakeword.model must not be empty when wakeword is enabled.',
        },
      });
    }
    if (!(config.headless.stt.enabled || config.llm.omni_model)) {
      issues.push({
        id: 'headless.wakeword.requires_voice_input',
        file: 'settings',
        section: 'headless',
        field: 'headless.wakeword.enabled',
        severity: 'error',
        message: {
          zh: '启用语音唤醒前，必须同时启用 headless.stt.enabled 或 llm.omni_model。',
          en: 'headless.wakeword.enabled requires headless.stt.enabled or llm.omni_model.',
        },
      });
    }
  }

  // [headless.tts]
  if (
    !(TTS_PROVIDERS as readonly string[]).includes(config.headless.tts.provider)
  ) {
    issues.push({
      id: 'headless.tts.provider.invalid',
      file: 'settings',
      section: 'headless',
      field: 'headless.tts.provider',
      severity: 'error',
      message: {
        zh: 'headless.tts.provider 必须是 mimo 或 openai-compatibility。',
        en: 'headless.tts.provider must be mimo or openai-compatibility.',
      },
    });
  }

  // [voice_replay]
  if (
    !Number.isInteger(config.voice_replay.window_secs) ||
    config.voice_replay.window_secs < 1 ||
    config.voice_replay.window_secs > 120
  ) {
    issues.push({
      id: 'voice_replay.window_secs.range',
      file: 'settings',
      section: 'voice_replay',
      field: 'voice_replay.window_secs',
      severity: 'error',
      message: {
        zh: 'voice_replay.window_secs 必须在 1 到 120 秒之间。',
        en: 'voice_replay.window_secs must be in 1..=120.',
      },
    });
  }

  // [music_backend]
  if (config.music_backend.enabled) {
    if (
      !(MUSIC_BACKENDS as readonly string[]).includes(
        config.music_backend.backend,
      )
    ) {
      issues.push({
        id: 'music_backend.backend.invalid',
        file: 'settings',
        section: 'music_backend',
        field: 'music_backend.backend',
        severity: 'error',
        message: {
          zh: `不支持的音乐后端 "${config.music_backend.backend}"，可选值：${MUSIC_BACKENDS.join(', ')}。`,
          en: `Unsupported music backend "${config.music_backend.backend}". Supported: ${MUSIC_BACKENDS.join(', ')}.`,
        },
      });
    }
    if (
      config.music_backend.backend === 'tsbot_backend' &&
      config.music_backend.base_url.trim().length === 0
    ) {
      issues.push({
        id: 'music_backend.base_url.required',
        file: 'settings',
        section: 'music_backend',
        field: 'music_backend.base_url',
        severity: 'error',
        message: {
          zh: '选择 tsbot_backend 时，music_backend.base_url 不能为空。',
          en: 'music_backend.base_url is required for tsbot_backend.',
        },
      });
    }
  }

  // [[im_connectors]]
  const seenConnectorIds = new Set<string>();
  for (let idx = 0; idx < config.im_connectors.length; idx += 1) {
    const connector = config.im_connectors[idx];
    const fieldPrefix = `im_connectors[${idx}]`;

    if (connector.id.length === 0) {
      issues.push({
        id: `im_connectors.${idx}.id.empty`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.id`,
        severity: 'error',
        message: {
          zh: 'IM 连接器 ID 不能为空。',
          en: 'IM connector id must not be empty.',
        },
      });
    } else if (!CONNECTOR_ID_RE.test(connector.id)) {
      issues.push({
        id: `im_connectors.${idx}.id.format`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.id`,
        severity: 'error',
        message: {
          zh: `IM 连接器 ID "${connector.id}" 只能包含 ASCII 字母、数字、- 或 _。`,
          en: `IM connector id "${connector.id}" must contain only ASCII letters, digits, '-' or '_'.`,
        },
      });
    } else if (seenConnectorIds.has(connector.id)) {
      issues.push({
        id: `im_connectors.${idx}.id.duplicate`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.id`,
        severity: 'error',
        message: {
          zh: `IM 连接器 ID "${connector.id}" 重复。`,
          en: `Duplicate IM connector id "${connector.id}".`,
        },
      });
    } else {
      seenConnectorIds.add(connector.id);
    }

    const listFields: Array<
      ['allowed_chats' | 'allowed_users' | 'trusted_users' | 'trigger_prefixes', string[]]
    > = [
      ['allowed_chats', connector.allowed_chats],
      ['allowed_users', connector.allowed_users],
      ['trusted_users', connector.trusted_users],
      ['trigger_prefixes', connector.trigger_prefixes],
    ];
    for (const [listField, items] of listFields) {
      if (hasBlankOrPaddedEntry(items)) {
        issues.push({
          id: `im_connectors.${idx}.${listField}.blank_or_padded`,
          file: 'settings',
          section: 'im_connectors',
          field: `${fieldPrefix}.${listField}`,
          severity: 'error',
          message: {
            zh: `${listField} 不能包含空白或带首尾空格的条目。`,
            en: `${listField} must not contain blank or whitespace-padded entries.`,
          },
        });
      }
    }

    const trustedRole = connector.trusted_role;
    if (trustedRole.trim().length === 0 || trustedRole.trim() !== trustedRole) {
      issues.push({
        id: `im_connectors.${idx}.trusted_role.empty`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.trusted_role`,
        severity: 'error',
        message: {
          zh: 'trusted_role 不能为空或包含首尾空格（默认 "admin"，或填写 acl.toml 中已定义的 [[roles]].name）。',
          en: 'trusted_role must not be empty or whitespace-padded (use "admin" or a [[roles]].name defined in acl.toml).',
        },
      });
    } else if (trustedRole.toLowerCase() === 'default') {
      issues.push({
        id: `im_connectors.${idx}.trusted_role.reserved_default`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.trusted_role`,
        severity: 'error',
        message: {
          zh: 'trusted_role 不能为保留名 "default"；请填写 "admin" 或自定义 [[roles]].name。',
          en: 'trusted_role cannot be the reserved name "default"; use "admin" or a custom [[roles]].name.',
        },
      });
    } else if (!ROLE_NAME_RE.test(trustedRole)) {
      issues.push({
        id: `im_connectors.${idx}.trusted_role.format`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.trusted_role`,
        severity: 'error',
        message: {
          zh: `trusted_role "${trustedRole}" 只能包含 ASCII 字母、数字、- 或 _。`,
          en: `trusted_role "${trustedRole}" must contain only ASCII letters, digits, '-' or '_'.`,
        },
      });
    } else if (
      acl &&
      trustedRole !== 'admin' &&
      !acl.roles.some((role) => role.name === trustedRole)
    ) {
      issues.push({
        id: `im_connectors.${idx}.trusted_role.unknown`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.trusted_role`,
        severity: 'error',
        message: {
          zh: `acl.toml 中未定义角色 "${trustedRole}"；请改用 "admin" 或在 acl.toml 的 [[roles]] 中定义该角色。`,
          en: `Role "${trustedRole}" is not defined in acl.toml; use "admin" or add a matching [[roles]] entry.`,
        },
      });
    }

    if (
      connector.enabled &&
      connector.writable &&
      connector.allowed_chats.length === 0
    ) {
      issues.push({
        id: `im_connectors.${idx}.allowed_chats.required_for_writable`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.allowed_chats`,
        severity: 'error',
        message: {
          zh: '连接器启用且开启 writable 时，allowed_chats 不能为空。',
          en: 'writable = true requires non-empty allowed_chats when the connector is enabled.',
        },
      });
    }

    if (!(IM_PLATFORMS as readonly string[]).includes(connector.platform)) {
      issues.push({
        id: `im_connectors.${idx}.platform.invalid`,
        file: 'settings',
        section: 'im_connectors',
        field: `${fieldPrefix}.platform`,
        severity: 'error',
        message: {
          zh: `不支持的 IM 平台 "${connector.platform}"，可选值：telegram、satori。`,
          en: `Unsupported IM platform "${connector.platform}" (expected telegram or satori).`,
        },
      });
    } else if (connector.platform === 'telegram') {
      if (connector.api_base_url.trim().length > 0) {
        const urlErr = validateImBaseUrl(connector.api_base_url);
        if (urlErr) {
          issues.push({
            id: `im_connectors.${idx}.api_base_url.invalid`,
            file: 'settings',
            section: 'im_connectors',
            field: `${fieldPrefix}.api_base_url`,
            severity: 'error',
            message: urlErr,
          });
        }
      }
      if (connector.enabled) {
        if (connector.bot_token.trim().length === 0) {
          issues.push({
            id: `im_connectors.${idx}.bot_token.required`,
            file: 'settings',
            section: 'im_connectors',
            field: `${fieldPrefix}.bot_token`,
            severity: 'error',
            message: {
              zh: '启用 Telegram 连接器时必须填写 bot_token。',
              en: 'bot_token is required when the Telegram connector is enabled.',
            },
          });
        }
        if (connector.api_base_url.trim().length === 0) {
          issues.push({
            id: `im_connectors.${idx}.api_base_url.required`,
            file: 'settings',
            section: 'im_connectors',
            field: `${fieldPrefix}.api_base_url`,
            severity: 'error',
            message: {
              zh: '启用 Telegram 连接器时 api_base_url 不能为空。',
              en: 'api_base_url must not be empty when the Telegram connector is enabled.',
            },
          });
        }
      }
    } else if (connector.platform === 'satori') {
      if (connector.endpoint.trim().length > 0) {
        const urlErr = validateImBaseUrl(connector.endpoint);
        if (urlErr) {
          issues.push({
            id: `im_connectors.${idx}.endpoint.invalid`,
            file: 'settings',
            section: 'im_connectors',
            field: `${fieldPrefix}.endpoint`,
            severity: 'error',
            message: urlErr,
          });
        }
      }
      if (connector.enabled) {
        if (connector.endpoint.trim().length === 0) {
          issues.push({
            id: `im_connectors.${idx}.endpoint.required`,
            file: 'settings',
            section: 'im_connectors',
            field: `${fieldPrefix}.endpoint`,
            severity: 'error',
            message: {
              zh: '启用 Satori 连接器时必须填写 endpoint。',
              en: 'endpoint is required when the Satori connector is enabled.',
            },
          });
        }
        if (connector.token.trim().length === 0) {
          issues.push({
            id: `im_connectors.${idx}.token.required`,
            file: 'settings',
            section: 'im_connectors',
            field: `${fieldPrefix}.token`,
            severity: 'error',
            message: {
              zh: '启用 Satori 连接器时必须填写 token。',
              en: 'token is required when the Satori connector is enabled.',
            },
          });
        }
      }
    }
  }

  // [[mcp_servers]]
  const seenMcpNames = new Set<string>();
  for (let idx = 0; idx < config.mcp_servers.length; idx += 1) {
    const server = config.mcp_servers[idx];
    const fieldPrefix = `mcp_servers[${idx}]`;

    if (server.kind === 'local') {
      if (!isValidMcpServerName(server.name)) {
        issues.push({
          id: `mcp_servers.${idx}.name.invalid`,
          file: 'settings',
          section: 'mcp_servers',
          field: `${fieldPrefix}.name`,
          severity: 'error',
          message: {
            zh: '本地 MCP 服务器名称长度必须为 1-32，且仅含 ASCII 字母、数字、- 或 _。',
            en: 'Local MCP server name must be 1-32 ASCII letters, digits, "-" or "_".',
          },
        });
      } else if (seenMcpNames.has(server.name)) {
        issues.push({
          id: `mcp_servers.${idx}.name.duplicate`,
          file: 'settings',
          section: 'mcp_servers',
          field: `${fieldPrefix}.name`,
          severity: 'error',
          message: {
            zh: `MCP 服务器名称 "${server.name}" 与其他本地或云端条目重复。`,
            en: `Duplicate MCP server name "${server.name}" across local and cloud servers.`,
          },
        });
      } else {
        seenMcpNames.add(server.name);
      }

      const cmdResult = parseStdioCommand(server.command);
      if (!cmdResult.ok) {
        issues.push({
          id: `mcp_servers.${idx}.command.${cmdResult.code}`,
          file: 'settings',
          section: 'mcp_servers',
          field: `${fieldPrefix}.command`,
          severity: 'error',
          message: cmdResult.message,
        });
      }
    } else {
      const urlResult = validateMcpHttpUrl(server.url);
      if (!urlResult.ok) {
        issues.push({
          id: `mcp_servers.${idx}.url.${urlResult.code}`,
          file: 'settings',
          section: 'mcp_servers',
          field: `${fieldPrefix}.url`,
          severity: 'error',
          message: mcpUrlErrorMessage(urlResult.code, urlResult.detail),
        });
      } else {
        const derivedName = deriveCloudMcpNameFromUrl(urlResult.url);
        if (seenMcpNames.has(derivedName)) {
          issues.push({
            id: `mcp_servers.${idx}.url.duplicate_name`,
            file: 'settings',
            section: 'mcp_servers',
            field: `${fieldPrefix}.url`,
            severity: 'error',
            message: {
              zh: `云端 MCP 推导名称 "${derivedName}" 与其他条目冲突（同域名不能重复配置）。`,
              en: `Derived cloud MCP server name "${derivedName}" conflicts with another entry.`,
            },
          });
        } else {
          seenMcpNames.add(derivedName);
        }
      }

      const hasClientId = server.client_id.trim().length > 0;
      const hasClientSecret = server.client_secret.trim().length > 0;
      if (hasClientId !== hasClientSecret) {
        issues.push({
          id: `mcp_servers.${idx}.oauth.unpaired`,
          file: 'settings',
          section: 'mcp_servers',
          field: hasClientId
            ? `${fieldPrefix}.client_secret`
            : `${fieldPrefix}.client_id`,
          severity: 'error',
          message: {
            zh: 'OAuth client_id 与 client_secret 必须同时填写或同时留空。',
            en: 'client_id and client_secret must both be set or both be empty.',
          },
        });
      }
    }
  }

  // [logging]
  if (!(LOG_LEVELS as readonly string[]).includes(config.logging.file_level)) {
    issues.push({
      id: 'logging.file_level.invalid',
      file: 'settings',
      section: 'logging',
      field: 'logging.file_level',
      severity: 'error',
      message: {
        zh: `logging.file_level 必须是 ${LOG_LEVELS.join(' / ')} 之一。`,
        en: `logging.file_level must be one of: ${LOG_LEVELS.join(', ')}.`,
      },
    });
  }

  if (
    !Number.isSafeInteger(config.logging.max_log_days) ||
    config.logging.max_log_days < 1 ||
    config.logging.max_log_days > MAX_U32
  ) {
    issues.push({
      id: 'logging.max_log_days.invalid',
      file: 'settings',
      section: 'logging',
      field: 'logging.max_log_days',
      severity: 'error',
      message: {
        zh: `logging.max_log_days 必须是 1 到 ${MAX_U32} 之间的整数。`,
        en: `logging.max_log_days must be an integer between 1 and ${MAX_U32}.`,
      },
    });
  }

  return issues;
}

function validateAclToolList(
  tools: readonly string[],
  section: 'default' | 'admin' | 'roles',
  fieldPrefix: string,
  idPrefix: string,
  issues: ValidationIssue[],
): void {
  for (let i = 0; i < tools.length; i += 1) {
    const tool = tools[i];
    const field = `${fieldPrefix}[${i}]`;

    if (tool.trim().length === 0 || tool.trim() !== tool) {
      issues.push({
        id: `${idPrefix}.${i}.empty`,
        file: 'acl',
        section,
        field,
        severity: 'error',
        message: {
          zh: '工具权限条目不能为空或包含首尾空格。',
          en: 'Tool permission entries must not be empty or whitespace-padded.',
        },
      });
    } else if (tool === '*') {
      issues.push({
        id: `${idPrefix}.${i}.bare_wildcard`,
        file: 'acl',
        section,
        field,
        severity: 'error',
        message: {
          zh: '不再允许裸写 "*"；[admin] 已自动包含全部内置工具，外部 MCP 请显式填写 "mcp:*" 或 "mcp:<server>:*"。',
          en: 'Bare "*" is not allowed; [admin] automatically grants all built-in tools, and MCP requires explicit "mcp:*" or "mcp:<server>:*".',
        },
      });
    } else if (tool === 'mcp_tools') {
      issues.push({
        id: `${idPrefix}.${i}.bare_mcp_tools`,
        file: 'acl',
        section,
        field,
        severity: 'error',
        message: {
          zh: '裸写 "mcp_tools" 无效；请改用 "mcp:*"、"mcp:<server>:*" 或 "mcp:<server>:<raw_tool>"。',
          en: 'Bare "mcp_tools" is invalid; use "mcp:*", "mcp:<server>:*", or "mcp:<server>:<raw_tool>" instead.',
        },
      });
    } else if (tool.startsWith('mcp:')) {
      if (!isValidMcpAclPattern(tool)) {
        issues.push({
          id: `${idPrefix}.${i}.invalid_mcp_pattern`,
          file: 'acl',
          section,
          field,
          severity: 'error',
          message: {
            zh: `无效的 MCP 权限模式 "${tool}"，格式应为 mcp:*、mcp:<server>:* 或 mcp:<server>:<raw_tool>（server 为 1-32 位 ASCII 字母/数字/-/_）。`,
            en: `Malformed MCP pattern "${tool}". Expected mcp:*, mcp:<server>:*, or mcp:<server>:<raw_tool> with a valid 1-32 char server name.`,
          },
        });
      }
    } else if (!isKnownBuiltinTool(tool)) {
      issues.push({
        id: `${idPrefix}.${i}.unknown_tool`,
        file: 'acl',
        section,
        field,
        severity: 'error',
        message: {
          zh: `未知的工具或子权限名称 "${tool}"。仅允许已知内置工具/子权限（含 memory:bind、schedule:tts）或 mcp:* / mcp:<server>:* / mcp:<server>:<raw_tool>。`,
          en: `Unknown tool or sub-permission "${tool}". Expected a built-in tool/sub-permission or mcp:* / mcp:<server>:* / mcp:<server>:<raw_tool>.`,
        },
      });
    }
  }
}

function validateGroupMatchers(
  items: readonly GroupMatcher[],
  side: 'server_groups' | 'channel_groups',
  section: 'admin' | 'roles',
  fieldPrefix: string,
  idPrefix: string,
  issues: ValidationIssue[],
): void {
  for (let i = 0; i < items.length; i += 1) {
    const item = items[i];
    const field = `${fieldPrefix}[${i}]`;

    if (typeof item === 'number') {
      if (!isValidPositiveU32(item)) {
        issues.push({
          id: `${idPrefix}.${i}.non_positive_id`,
          file: 'acl',
          section,
          field,
          severity: 'error',
          message: {
            zh: `组 ID 必须是大于 0 的整数（1–${MAX_U32}），当前值：${item}。`,
            en: `Group ID must be a positive integer (1–${MAX_U32}), got ${item}.`,
          },
        });
      }
      continue;
    }

    if (item.trim().length === 0 || item.trim() !== item) {
      issues.push({
        id: `${idPrefix}.${i}.blank_or_padded`,
        file: 'acl',
        section,
        field,
        severity: 'error',
        message: {
          zh: '组名称不能为空或包含首尾空格。',
          en: 'Group name must not be empty or whitespace-padded.',
        },
      });
    } else if (item.startsWith('@')) {
      if (side === 'server_groups') {
        issues.push({
          id: `${idPrefix}.${i}.alias_in_server_groups`,
          file: 'acl',
          section,
          field,
          severity: 'error',
          message: {
            zh: `server_groups 不支持别名 "${item}"；${DEFAULT_CHANNEL_ADMIN_ALIAS} 仅可用于 channel_groups。`,
            en: `Alias "${item}" is not allowed in server_groups; ${DEFAULT_CHANNEL_ADMIN_ALIAS} is only supported in channel_groups.`,
          },
        });
      } else if (item !== DEFAULT_CHANNEL_ADMIN_ALIAS) {
        issues.push({
          id: `${idPrefix}.${i}.unknown_alias`,
          file: 'acl',
          section,
          field,
          severity: 'error',
          message: {
            zh: `未知的频道组别名 "${item}"；仅支持 "${DEFAULT_CHANNEL_ADMIN_ALIAS}"。`,
            en: `Unknown channel group alias "${item}"; only "${DEFAULT_CHANNEL_ADMIN_ALIAS}" is supported.`,
          },
        });
      }
    } else if (/^\d+$/.test(item)) {
      const parsed = Number(item);
      if (!isValidPositiveU32(parsed)) {
        issues.push({
          id: `${idPrefix}.${i}.non_positive_id`,
          file: 'acl',
          section,
          field,
          severity: 'error',
          message: {
            zh: `数字组 ID "${item}" 必须是大于 0 的整数（1–${MAX_U32}）。`,
            en: `Numeric group ID "${item}" must be a positive integer (1–${MAX_U32}).`,
          },
        });
      }
    }
  }
}

function validateUidList(
  uids: readonly string[],
  section: 'admin' | 'roles',
  fieldPrefix: string,
  idPrefix: string,
  issues: ValidationIssue[],
): void {
  for (let i = 0; i < uids.length; i += 1) {
    const uid = uids[i];
    if (uid.trim().length === 0 || uid.trim() !== uid) {
      issues.push({
        id: `${idPrefix}.${i}.blank_or_padded`,
        file: 'acl',
        section,
        field: `${fieldPrefix}[${i}]`,
        severity: 'error',
        message: {
          zh: 'UID 不能为空或包含首尾空格。',
          en: 'UID entries must not be empty or whitespace-padded.',
        },
      });
    }
  }
}

export function validateAcl(config: AclConfig): ValidationIssue[] {
  const issues: ValidationIssue[] = [];

  // [default]
  validateAclToolList(
    config.default.deny_tools,
    'default',
    'default.deny_tools',
    'acl.default.deny_tools',
    issues,
  );
  validateAclToolList(
    config.default.extra_tools,
    'default',
    'default.extra_tools',
    'acl.default.extra_tools',
    issues,
  );

  // [admin]
  validateGroupMatchers(
    config.admin.server_groups,
    'server_groups',
    'admin',
    'admin.server_groups',
    'acl.admin.server_groups',
    issues,
  );
  validateGroupMatchers(
    config.admin.channel_groups,
    'channel_groups',
    'admin',
    'admin.channel_groups',
    'acl.admin.channel_groups',
    issues,
  );
  validateUidList(
    config.admin.uids,
    'admin',
    'admin.uids',
    'acl.admin.uids',
    issues,
  );
  validateAclToolList(
    config.admin.extra_tools,
    'admin',
    'admin.extra_tools',
    'acl.admin.extra_tools',
    issues,
  );

  // [[roles]]
  const seenRoleNames = new Set<string>();
  for (let idx = 0; idx < config.roles.length; idx += 1) {
    const role = config.roles[idx];
    const prefix = `roles[${idx}]`;
    const idPrefix = `acl.roles.${idx}`;

    if (role.name.length === 0) {
      issues.push({
        id: `${idPrefix}.name.empty`,
        file: 'acl',
        section: 'roles',
        field: `${prefix}.name`,
        severity: 'error',
        message: {
          zh: '角色名称不能为空。',
          en: 'Role name must not be empty.',
        },
      });
    } else if (!ROLE_NAME_RE.test(role.name)) {
      issues.push({
        id: `${idPrefix}.name.format`,
        file: 'acl',
        section: 'roles',
        field: `${prefix}.name`,
        severity: 'error',
        message: {
          zh: `角色名称 "${role.name}" 只能包含 ASCII 字母、数字、- 或 _。`,
          en: `Role name "${role.name}" must contain only ASCII letters, digits, '-' or '_'.`,
        },
      });
    } else {
      const lower = role.name.toLowerCase();
      if (lower === 'admin' || lower === 'default') {
        issues.push({
          id: `${idPrefix}.name.reserved`,
          file: 'acl',
          section: 'roles',
          field: `${prefix}.name`,
          severity: 'error',
          message: {
            zh: `角色名称不能使用保留字 "${role.name}"（不区分大小写禁用 admin 与 default）。`,
            en: `Role name "${role.name}" is reserved ("admin" and "default" cannot be used case-insensitively).`,
          },
        });
      } else if (seenRoleNames.has(lower)) {
        issues.push({
          id: `${idPrefix}.name.duplicate`,
          file: 'acl',
          section: 'roles',
          field: `${prefix}.name`,
          severity: 'error',
          message: {
            zh: `角色名称 "${role.name}" 与其他角色重复。`,
            en: `Duplicate role name "${role.name}".`,
          },
        });
      } else {
        seenRoleNames.add(lower);
      }
    }

    validateGroupMatchers(
      role.server_groups,
      'server_groups',
      'roles',
      `${prefix}.server_groups`,
      `${idPrefix}.server_groups`,
      issues,
    );
    validateGroupMatchers(
      role.channel_groups,
      'channel_groups',
      'roles',
      `${prefix}.channel_groups`,
      `${idPrefix}.channel_groups`,
      issues,
    );
    validateUidList(
      role.uids,
      'roles',
      `${prefix}.uids`,
      `${idPrefix}.uids`,
      issues,
    );
    validateAclToolList(
      role.allow_tools,
      'roles',
      `${prefix}.allow_tools`,
      `${idPrefix}.allow_tools`,
      issues,
    );
  }

  return issues;
}
