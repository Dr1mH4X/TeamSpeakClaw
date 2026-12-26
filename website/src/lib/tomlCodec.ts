import {
  type AclConfig,
  type AclRoleConfig,
  DEFAULT_TELEGRAM_API_BASE_URL,
  DEFAULT_TRUSTED_ROLE,
  type GroupMatcher,
  IM_PLATFORMS,
  type ImConnectorConfig,
  type ImPlatform,
  LOG_LEVELS,
  type LogLevel,
  MUSIC_BACKENDS,
  type McpServerConfig,
  type MusicBackendType,
  REPLY_MODES,
  type ReplyMode,
  type SettingsConfig,
  TTS_PROVIDERS,
  type TtsProvider,
  WEB_SEARCH_PROVIDERS,
  type WebSearchProvider,
  createRustDefaultAcl,
  createRustDefaultSettings,
} from './configSchema';

export interface TomlParseError {
  line: number;
  message: string;
}

export type ParseResult<T> =
  | { ok: true; value: T; error?: undefined; warnings: string[] }
  | { ok: false; value?: undefined; error: TomlParseError; warnings: string[] };

// ---------------------------------------------------------------------------
// TOML Serializer
// ---------------------------------------------------------------------------

function formatTomlString(value: string): string {
  let out = '"';
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code === 0x5c) {
      out += '\\\\';
    } else if (code === 0x22) {
      out += '\\"';
    } else if (code === 0x08) {
      out += '\\b';
    } else if (code === 0x09) {
      out += '\\t';
    } else if (code === 0x0a) {
      out += '\\n';
    } else if (code === 0x0c) {
      out += '\\f';
    } else if (code === 0x0d) {
      out += '\\r';
    } else if (code < 0x20 || code === 0x7f) {
      out += `\\u${code.toString(16).toUpperCase().padStart(4, '0')}`;
    } else {
      out += value[i];
    }
  }
  out += '"';
  return out;
}

function formatTomlInt(value: number): string {
  if (!Number.isFinite(value)) {
    return '0';
  }
  const normalized = Math.trunc(value);
  if (normalized === 0) {
    return '0';
  }
  if (Number.isSafeInteger(normalized)) {
    return String(normalized);
  }
  return BigInt(normalized).toString();
}

function formatTomlBool(value: boolean): string {
  return value ? 'true' : 'false';
}

function formatStringArray(values: readonly string[], multiline = false): string {
  if (values.length === 0) {
    return '[]';
  }
  if (!multiline) {
    return `[${values.map((v) => formatTomlString(v)).join(', ')}]`;
  }
  const inner = values.map((v) => `  ${formatTomlString(v)}`).join(',\n');
  return `[\n${inner}\n]`;
}

function formatGroupMatcherArray(values: readonly GroupMatcher[]): string {
  if (values.length === 0) {
    return '[]';
  }
  return `[${values
    .map((v) =>
      typeof v === 'number' ? formatTomlInt(v) : formatTomlString(v),
    )
    .join(', ')}]`;
}

export function serializeSettingsToml(config: SettingsConfig): string {
  const blocks: string[] = [];

  blocks.push(
    [
      '[bot]',
      `nickname = ${formatTomlString(config.bot.nickname)}`,
      `trigger_prefixes = ${formatStringArray(config.bot.trigger_prefixes)}`,
      `respond_to_private = ${formatTomlBool(config.bot.respond_to_private)}`,
      `default_reply_mode = ${formatTomlString(config.bot.default_reply_mode)}`,
    ].join('\n'),
  );

  blocks.push(
    [
      '[llm]',
      `api_key = ${formatTomlString(config.llm.api_key)}`,
      `base_url = ${formatTomlString(config.llm.base_url)}`,
      `model = ${formatTomlString(config.llm.model)}`,
      `omni_model = ${formatTomlBool(config.llm.omni_model)}`,
      `max_context_turns = ${formatTomlInt(config.llm.max_context_turns)}`,
    ].join('\n'),
  );

  blocks.push(
    ['[web_search]', `provider = ${formatTomlString(config.web_search.provider)}`].join(
      '\n',
    ),
  );

  blocks.push(
    [
      '[headless]',
      `server_address = ${formatTomlString(config.headless.server_address)}`,
      `server_port = ${formatTomlInt(config.headless.server_port)}`,
      `server_password = ${formatTomlString(config.headless.server_password)}`,
      `channel_password = ${formatTomlString(config.headless.channel_password)}`,
      `channel_id = ${formatTomlString(config.headless.channel_id)}`,
    ].join('\n'),
  );

  blocks.push(
    [
      '[headless.stt]',
      `enabled = ${formatTomlBool(config.headless.stt.enabled)}`,
      `provider = ${formatTomlString(config.headless.stt.provider)}`,
      `base_url = ${formatTomlString(config.headless.stt.base_url)}`,
      `api_key = ${formatTomlString(config.headless.stt.api_key)}`,
      `model = ${formatTomlString(config.headless.stt.model)}`,
      `language = ${formatTomlString(config.headless.stt.language)}`,
    ].join('\n'),
  );

  blocks.push(
    [
      '[headless.wakeword]',
      `enabled = ${formatTomlBool(config.headless.wakeword.enabled)}`,
      `model = ${formatTomlString(config.headless.wakeword.model)}`,
      `window_secs = ${formatTomlInt(config.headless.wakeword.window_secs)}`,
    ].join('\n'),
  );

  blocks.push(
    [
      '[headless.tts]',
      `enabled = ${formatTomlBool(config.headless.tts.enabled)}`,
      `provider = ${formatTomlString(config.headless.tts.provider)}`,
      `base_url = ${formatTomlString(config.headless.tts.base_url)}`,
      `api_key = ${formatTomlString(config.headless.tts.api_key)}`,
      `model = ${formatTomlString(config.headless.tts.model)}`,
      `voice = ${formatTomlString(config.headless.tts.voice)}`,
    ].join('\n'),
  );

  blocks.push(
    [
      '[voice_replay]',
      `enabled = ${formatTomlBool(config.voice_replay.enabled)}`,
      `window_secs = ${formatTomlInt(config.voice_replay.window_secs)}`,
      `direct_commands = ${formatStringArray(config.voice_replay.direct_commands)}`,
    ].join('\n'),
  );

  if (config.music_backend.enabled) {
    const musicLines = [
      '[music_backend]',
      `backend = ${formatTomlString(config.music_backend.backend)}`,
    ];
    if (
      config.music_backend.backend === 'tsbot_backend' ||
      config.music_backend.base_url.length > 0
    ) {
      musicLines.push(
        `base_url = ${formatTomlString(config.music_backend.base_url)}`,
      );
    }
    musicLines.push(
      `musicbot_name = ${formatTomlString(config.music_backend.musicbot_name)}`,
    );
    blocks.push(musicLines.join('\n'));
  }

  for (const connector of config.im_connectors) {
    const lines = [
      '[[im_connectors]]',
      `id = ${formatTomlString(connector.id)}`,
      `platform = ${formatTomlString(connector.platform)}`,
      `enabled = ${formatTomlBool(connector.enabled)}`,
      `writable = ${formatTomlBool(connector.writable)}`,
      `allowed_chats = ${formatStringArray(connector.allowed_chats)}`,
      `allowed_users = ${formatStringArray(connector.allowed_users)}`,
      `trigger_prefixes = ${formatStringArray(connector.trigger_prefixes)}`,
      `trusted_users = ${formatStringArray(connector.trusted_users)}`,
      `trusted_role = ${formatTomlString(connector.trusted_role)}`,
    ];
    if (connector.platform === 'telegram') {
      lines.push(`bot_token = ${formatTomlString(connector.bot_token)}`);
      lines.push(`api_base_url = ${formatTomlString(connector.api_base_url)}`);
    } else {
      lines.push(`endpoint = ${formatTomlString(connector.endpoint)}`);
      lines.push(`token = ${formatTomlString(connector.token)}`);
      lines.push(
        `satori_platform = ${formatTomlString(connector.satori_platform)}`,
      );
      lines.push(
        `satori_self_id = ${formatTomlString(connector.satori_self_id)}`,
      );
    }
    blocks.push(lines.join('\n'));
  }

  for (const server of config.mcp_servers) {
    if (server.kind === 'local') {
      blocks.push(
        [
          '[[mcp_servers]]',
          `name = ${formatTomlString(server.name)}`,
          `description = ${formatTomlString(server.description)}`,
          `command = ${formatTomlString(server.command)}`,
        ].join('\n'),
      );
    } else {
      blocks.push(
        [
          '[[mcp_servers]]',
          `url = ${formatTomlString(server.url)}`,
          `client_id = ${formatTomlString(server.client_id)}`,
          `client_secret = ${formatTomlString(server.client_secret)}`,
        ].join('\n'),
      );
    }
  }

  blocks.push(
    ['[memory]', `enabled = ${formatTomlBool(config.memory.enabled)}`].join(
      '\n',
    ),
  );

  blocks.push(
    ['[schedule]', `enabled = ${formatTomlBool(config.schedule.enabled)}`].join(
      '\n',
    ),
  );

  blocks.push(
    [
      '[logging]',
      `file_level = ${formatTomlString(config.logging.file_level)}`,
      `max_log_days = ${formatTomlInt(config.logging.max_log_days)}`,
    ].join('\n'),
  );

  return `${blocks.join('\n\n')}\n`;
}

export function serializeAclToml(config: AclConfig): string {
  const blocks: string[] = [];

  blocks.push(
    [
      '[default]',
      `deny_tools = ${formatStringArray(config.default.deny_tools, config.default.deny_tools.length > 3)}`,
      `extra_tools = ${formatStringArray(config.default.extra_tools, config.default.extra_tools.length > 3)}`,
    ].join('\n'),
  );

  blocks.push(
    [
      '[admin]',
      `server_groups = ${formatGroupMatcherArray(config.admin.server_groups)}`,
      `channel_groups = ${formatGroupMatcherArray(config.admin.channel_groups)}`,
      `uids = ${formatStringArray(config.admin.uids)}`,
      `extra_tools = ${formatStringArray(config.admin.extra_tools, config.admin.extra_tools.length > 3)}`,
    ].join('\n'),
  );

  for (const role of config.roles) {
    const multilineTools = role.allow_tools.length > 3;
    blocks.push(
      [
        '[[roles]]',
        `name = ${formatTomlString(role.name)}`,
        `server_groups = ${formatGroupMatcherArray(role.server_groups)}`,
        `channel_groups = ${formatGroupMatcherArray(role.channel_groups)}`,
        `uids = ${formatStringArray(role.uids)}`,
        `allow_tools = ${formatStringArray(role.allow_tools, multilineTools)}`,
        `can_target_admins = ${formatTomlBool(role.can_target_admins)}`,
      ].join('\n'),
    );
  }

  return `${blocks.join('\n\n')}\n`;
}

// ---------------------------------------------------------------------------
// Pure-TS Low-Level TOML Parser (with line tracking)
// ---------------------------------------------------------------------------

type TomlNode =
  | { kind: 'string'; value: string; line: number }
  | { kind: 'integer'; value: number; line: number }
  | { kind: 'float'; value: number; line: number }
  | { kind: 'boolean'; value: boolean; line: number }
  | { kind: 'array'; items: TomlNode[]; line: number }
  | { kind: 'table'; entries: Map<string, TomlNode>; line: number; explicit: boolean; inline?: boolean }
  | { kind: 'array_of_tables'; items: TomlTableNode[]; line: number };

type TomlTableNode = Extract<TomlNode, { kind: 'table' }>;

class TomlSyntaxError extends Error {
  readonly line: number;

  constructor(line: number, message: string) {
    super(message);
    this.line = line;
  }
}

class TomlScanner {
  private readonly src: string;
  private pos = 0;
  line = 1;

  constructor(source: string) {
    const withoutBom = source.startsWith('\uFEFF') ? source.slice(1) : source;
    this.src = withoutBom.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
  }

  parseDocument(): TomlTableNode {
    const root: TomlTableNode = {
      kind: 'table',
      entries: new Map(),
      line: 1,
      explicit: false,
    };
    let currentTable = root;

    while (!this.eof()) {
      this.skipWsAndCommentsAndNewlines();
      if (this.eof()) {
        break;
      }

      const startLine = this.line;
      if (this.peek() === '[') {
        if (this.peek(1) === '[') {
          this.advance();
          this.advance();
          const path = this.parseKeyPath();
          this.skipHorizontalWs();
          if (this.peek() !== ']' || this.peek(1) !== ']') {
            throw new TomlSyntaxError(
              startLine,
              'Expected closing "]]" for array-of-tables header',
            );
          }
          this.advance();
          this.advance();
          this.expectEndOfLine(startLine);
          currentTable = this.openArrayOfTables(root, path, startLine);
        } else {
          this.advance();
          const path = this.parseKeyPath();
          this.skipHorizontalWs();
          if (this.peek() !== ']') {
            throw new TomlSyntaxError(
              startLine,
              'Expected closing "]" for table header',
            );
          }
          this.advance();
          this.expectEndOfLine(startLine);
          currentTable = this.openTable(root, path, startLine);
        }
      } else {
        this.parseKeyValue(currentTable);
        this.expectEndOfLine(this.line);
      }
    }

    return root;
  }

  private eof(): boolean {
    return this.pos >= this.src.length;
  }

  private peek(offset = 0): string {
    return this.src[this.pos + offset] ?? '';
  }

  private advance(): string {
    const ch = this.src[this.pos] ?? '';
    this.pos += 1;
    if (ch === '\n') {
      this.line += 1;
    }
    return ch;
  }

  private skipHorizontalWs(): void {
    while (!this.eof()) {
      const ch = this.peek();
      if (ch === ' ' || ch === '\t') {
        this.advance();
      } else {
        break;
      }
    }
  }

  private skipComment(): void {
    if (this.peek() === '#') {
      while (!this.eof() && this.peek() !== '\n') {
        this.advance();
      }
    }
  }

  private skipWsAndCommentsAndNewlines(): void {
    while (!this.eof()) {
      const ch = this.peek();
      if (ch === ' ' || ch === '\t' || ch === '\n') {
        this.advance();
      } else if (ch === '#') {
        this.skipComment();
      } else {
        break;
      }
    }
  }

  private expectEndOfLine(errLine: number): void {
    this.skipHorizontalWs();
    if (this.peek() === '#') {
      this.skipComment();
    }
    if (!this.eof() && this.peek() !== '\n') {
      throw new TomlSyntaxError(
        errLine,
        `Unexpected trailing token "${this.peek()}"`,
      );
    }
    if (this.peek() === '\n') {
      this.advance();
    }
  }

  private parseKeyPath(): string[] {
    const segments: string[] = [];
    this.skipHorizontalWs();
    segments.push(this.parseSimpleKey());
    while (true) {
      this.skipHorizontalWs();
      if (this.peek() === '.') {
        this.advance();
        this.skipHorizontalWs();
        segments.push(this.parseSimpleKey());
      } else {
        break;
      }
    }
    return segments;
  }

  private parseSimpleKey(): string {
    const line = this.line;
    const ch = this.peek();
    if (ch === '"') {
      return this.parseBasicString();
    }
    if (ch === "'") {
      return this.parseLiteralString();
    }
    let key = '';
    while (!this.eof() && /^[A-Za-z0-9_-]$/.test(this.peek())) {
      key += this.advance();
    }
    if (!key) {
      throw new TomlSyntaxError(line, 'Expected key name');
    }
    return key;
  }

  private parseKeyValue(targetTable: TomlTableNode): void {
    const startLine = this.line;
    const path = this.parseKeyPath();
    this.skipHorizontalWs();
    if (this.peek() !== '=') {
      throw new TomlSyntaxError(
        startLine,
        `Expected "=" after key "${path.join('.')}"`,
      );
    }
    this.advance();
    this.skipHorizontalWs();
    const value = this.parseValue();

    let table = targetTable;
    for (let i = 0; i < path.length - 1; i += 1) {
      const seg = path[i];
      const existing = table.entries.get(seg);
      if (!existing) {
        const sub: TomlTableNode = {
          kind: 'table',
          entries: new Map(),
          line: startLine,
          explicit: false,
        };
        table.entries.set(seg, sub);
        table = sub;
      } else if (existing.kind === 'table' && !existing.inline) {
        table = existing;
      } else {
        throw new TomlSyntaxError(
          startLine,
          `Cannot define dotted key "${path.join('.')}" over existing non-table key "${seg}"`,
        );
      }
    }

    const leaf = path[path.length - 1];
    if (table.entries.has(leaf)) {
      throw new TomlSyntaxError(
        startLine,
        `Duplicate key "${path.join('.')}"`,
      );
    }
    table.entries.set(leaf, value);
  }

  private openTable(
    root: TomlTableNode,
    path: string[],
    line: number,
  ): TomlTableNode {
    let table = root;
    for (let i = 0; i < path.length - 1; i += 1) {
      const seg = path[i];
      const existing = table.entries.get(seg);
      if (!existing) {
        const sub: TomlTableNode = {
          kind: 'table',
          entries: new Map(),
          line,
          explicit: false,
        };
        table.entries.set(seg, sub);
        table = sub;
      } else if (existing.kind === 'table') {
        table = existing;
      } else if (
        existing.kind === 'array_of_tables' &&
        existing.items.length > 0
      ) {
        table = existing.items[existing.items.length - 1];
      } else {
        throw new TomlSyntaxError(
          line,
          `Cannot define table "[${path.join('.')}]" because "${seg}" is not a table`,
        );
      }
    }

    const leaf = path[path.length - 1];
    const existing = table.entries.get(leaf);
    if (!existing) {
      const created: TomlTableNode = {
        kind: 'table',
        entries: new Map(),
        line,
        explicit: true,
      };
      table.entries.set(leaf, created);
      return created;
    }
    if (existing.kind === 'table' && !existing.explicit && !existing.inline) {
      existing.explicit = true;
      return existing;
    }
    throw new TomlSyntaxError(
      line,
      `Duplicate or conflicting table header "[${path.join('.')}]"`,
    );
  }

  private openArrayOfTables(
    root: TomlTableNode,
    path: string[],
    line: number,
  ): TomlTableNode {
    let table = root;
    for (let i = 0; i < path.length - 1; i += 1) {
      const seg = path[i];
      const existing = table.entries.get(seg);
      if (!existing) {
        const sub: TomlTableNode = {
          kind: 'table',
          entries: new Map(),
          line,
          explicit: false,
        };
        table.entries.set(seg, sub);
        table = sub;
      } else if (existing.kind === 'table') {
        table = existing;
      } else if (
        existing.kind === 'array_of_tables' &&
        existing.items.length > 0
      ) {
        table = existing.items[existing.items.length - 1];
      } else {
        throw new TomlSyntaxError(
          line,
          `Cannot define "[[${path.join('.')}]]" because "${seg}" is not a table`,
        );
      }
    }

    const leaf = path[path.length - 1];
    const existing = table.entries.get(leaf);
    const newEntry: TomlTableNode = {
      kind: 'table',
      entries: new Map(),
      line,
      explicit: true,
    };
    if (!existing) {
      table.entries.set(leaf, {
        kind: 'array_of_tables',
        items: [newEntry],
        line,
      });
      return newEntry;
    }
    if (existing.kind === 'array_of_tables') {
      existing.items.push(newEntry);
      return newEntry;
    }
    throw new TomlSyntaxError(
      line,
      `Cannot define array-of-tables "[[${path.join('.')}]]" over existing non-array key "${leaf}"`,
    );
  }

  private parseValue(): TomlNode {
    const line = this.line;
    const ch = this.peek();
    if (!ch || ch === '\n' || ch === '#') {
      throw new TomlSyntaxError(line, 'Expected a value after "="');
    }
    if (ch === '"') {
      if (this.peek(1) === '"' && this.peek(2) === '"') {
        return { kind: 'string', value: this.parseMultilineBasicString(), line };
      }
      return { kind: 'string', value: this.parseBasicString(), line };
    }
    if (ch === "'") {
      if (this.peek(1) === "'" && this.peek(2) === "'") {
        return {
          kind: 'string',
          value: this.parseMultilineLiteralString(),
          line,
        };
      }
      return { kind: 'string', value: this.parseLiteralString(), line };
    }
    if (ch === '[') {
      return this.parseArray();
    }
    if (ch === '{') {
      return this.parseInlineTable();
    }
    return this.parseScalar(line);
  }

  private parseBasicString(): string {
    const startLine = this.line;
    this.advance(); // opening "
    let result = '';
    while (!this.eof()) {
      const ch = this.advance();
      if (ch === '"') {
        return result;
      }
      if (ch === '\n') {
        throw new TomlSyntaxError(
          startLine,
          'Unclosed basic string (newline inside single-line string)',
        );
      }
      if (ch === '\\') {
        result += this.parseEscapeSequence(startLine);
      } else {
        result += ch;
      }
    }
    throw new TomlSyntaxError(startLine, 'Unclosed basic string');
  }

  private parseMultilineBasicString(): string {
    const startLine = this.line;
    this.advance();
    this.advance();
    this.advance();
    if (this.peek() === '\n') {
      this.advance();
    }
    let result = '';
    while (!this.eof()) {
      if (this.peek() === '"' && this.peek(1) === '"' && this.peek(2) === '"') {
        let quotes = 0;
        while (this.peek() === '"') {
          this.advance();
          quotes += 1;
        }
        if (quotes > 5) {
          throw new TomlSyntaxError(
            this.line,
            'Too many consecutive quotes in multiline basic string',
          );
        }
        if (quotes > 3) {
          result += '"'.repeat(quotes - 3);
        }
        return result;
      }
      const ch = this.advance();
      if (ch === '\\') {
        if (this.peek() === '\n' || this.peek() === ' ' || this.peek() === '\t') {
          let sawNewline = false;
          while (
            !this.eof() &&
            (this.peek() === ' ' || this.peek() === '\t' || this.peek() === '\n')
          ) {
            if (this.advance() === '\n') {
              sawNewline = true;
            }
          }
          if (!sawNewline) {
            throw new TomlSyntaxError(
              this.line,
              'Invalid line-ending backslash in multiline basic string',
            );
          }
        } else {
          result += this.parseEscapeSequence(this.line);
        }
      } else {
        result += ch;
      }
    }
    throw new TomlSyntaxError(startLine, 'Unclosed multiline basic string');
  }

  private parseEscapeSequence(line: number): string {
    if (this.eof()) {
      throw new TomlSyntaxError(line, 'Incomplete escape sequence in string');
    }
    const esc = this.advance();
    switch (esc) {
      case '"':
        return '"';
      case '\\':
        return '\\';
      case 'b':
        return '\b';
      case 'f':
        return '\f';
      case 'n':
        return '\n';
      case 'r':
        return '\r';
      case 't':
        return '\t';
      case 'u':
        return this.parseUnicodeEscape(4, line);
      case 'U':
        return this.parseUnicodeEscape(8, line);
      default:
        throw new TomlSyntaxError(
          line,
          `Invalid escape sequence "\\${esc}" in string`,
        );
    }
  }

  private parseUnicodeEscape(digits: number, line: number): string {
    let hex = '';
    for (let i = 0; i < digits; i += 1) {
      const ch = this.advance();
      if (!/^[0-9a-fA-F]$/.test(ch)) {
        throw new TomlSyntaxError(
          line,
          `Invalid Unicode escape sequence "\\${digits === 4 ? 'u' : 'U'}${hex}${ch}"`,
        );
      }
      hex += ch;
    }
    const codePoint = parseInt(hex, 16);
    if (
      codePoint > 0x10ffff ||
      (codePoint >= 0xd800 && codePoint <= 0xdfff)
    ) {
      throw new TomlSyntaxError(
        line,
        `Invalid Unicode scalar value U+${hex.toUpperCase()}`,
      );
    }
    return String.fromCodePoint(codePoint);
  }

  private parseLiteralString(): string {
    const startLine = this.line;
    this.advance(); // opening '
    let result = '';
    while (!this.eof()) {
      const ch = this.advance();
      if (ch === "'") {
        return result;
      }
      if (ch === '\n') {
        throw new TomlSyntaxError(
          startLine,
          'Unclosed literal string (newline inside single-line string)',
        );
      }
      result += ch;
    }
    throw new TomlSyntaxError(startLine, 'Unclosed literal string');
  }

  private parseMultilineLiteralString(): string {
    const startLine = this.line;
    this.advance();
    this.advance();
    this.advance();
    if (this.peek() === '\n') {
      this.advance();
    }
    let result = '';
    while (!this.eof()) {
      if (this.peek() === "'" && this.peek(1) === "'" && this.peek(2) === "'") {
        let quotes = 0;
        while (this.peek() === "'") {
          this.advance();
          quotes += 1;
        }
        if (quotes > 5) {
          throw new TomlSyntaxError(
            this.line,
            'Too many consecutive quotes in multiline literal string',
          );
        }
        if (quotes > 3) {
          result += "'".repeat(quotes - 3);
        }
        return result;
      }
      result += this.advance();
    }
    throw new TomlSyntaxError(startLine, 'Unclosed multiline literal string');
  }

  private parseArray(): TomlNode {
    const startLine = this.line;
    this.advance(); // [
    const items: TomlNode[] = [];

    while (true) {
      this.skipWsAndCommentsAndNewlines();
      if (this.eof()) {
        throw new TomlSyntaxError(startLine, 'Unclosed array "["');
      }
      if (this.peek() === ']') {
        this.advance();
        return { kind: 'array', items, line: startLine };
      }
      if (this.peek() === ',') {
        throw new TomlSyntaxError(
          this.line,
          'Unexpected "," in array before value',
        );
      }
      items.push(this.parseValue());
      this.skipWsAndCommentsAndNewlines();
      if (this.peek() === ',') {
        this.advance();
        continue;
      }
      if (this.peek() === ']') {
        this.advance();
        return { kind: 'array', items, line: startLine };
      }
      throw new TomlSyntaxError(
        this.line,
        'Expected "," or "]" after array element',
      );
    }
  }

  private parseInlineTable(): TomlTableNode {
    const startLine = this.line;
    this.advance(); // {
    const table: TomlTableNode = {
      kind: 'table',
      entries: new Map(),
      line: startLine,
      explicit: true,
      inline: true,
    };

    this.skipHorizontalWs();
    if (this.peek() === '}') {
      this.advance();
      return table;
    }

    while (true) {
      this.skipHorizontalWs();
      if (this.eof() || this.peek() === '\n') {
        throw new TomlSyntaxError(startLine, 'Unclosed inline table "{"');
      }
      this.parseKeyValue(table);
      this.skipHorizontalWs();
      if (this.peek() === ',') {
        this.advance();
        this.skipHorizontalWs();
        if (this.peek() === '}') {
          throw new TomlSyntaxError(
            this.line,
            'Trailing comma is not allowed in inline tables',
          );
        }
        continue;
      }
      if (this.peek() === '}') {
        this.advance();
        return table;
      }
      throw new TomlSyntaxError(
        this.line,
        'Expected "," or "}" in inline table',
      );
    }
  }

  private parseScalar(line: number): TomlNode {
    let raw = '';
    while (!this.eof()) {
      const ch = this.peek();
      if (
        ch === ' ' ||
        ch === '\t' ||
        ch === '\n' ||
        ch === '#' ||
        ch === ',' ||
        ch === ']' ||
        ch === '}'
      ) {
        break;
      }
      raw += this.advance();
    }

    if (raw === 'true') {
      return { kind: 'boolean', value: true, line };
    }
    if (raw === 'false') {
      return { kind: 'boolean', value: false, line };
    }

    if (/^[+-]?(?:0|[1-9](?:_?[0-9])*)$/.test(raw)) {
      const parsed = Number(raw.replace(/_/g, ''));
      if (!Number.isSafeInteger(parsed)) {
        throw new TomlSyntaxError(
          line,
          `Integer "${raw}" is outside safe integer range`,
        );
      }
      return { kind: 'integer', value: parsed, line };
    }

    if (/^0x[0-9a-fA-F](?:_?[0-9a-fA-F])*$/.test(raw)) {
      const parsed = Number.parseInt(raw.slice(2).replace(/_/g, ''), 16);
      if (!Number.isSafeInteger(parsed)) {
        throw new TomlSyntaxError(line, `Hex integer "${raw}" out of range`);
      }
      return { kind: 'integer', value: parsed, line };
    }

    if (/^0o[0-7](?:_?[0-7])*$/.test(raw)) {
      const parsed = Number.parseInt(raw.slice(2).replace(/_/g, ''), 8);
      if (!Number.isSafeInteger(parsed)) {
        throw new TomlSyntaxError(line, `Octal integer "${raw}" out of range`);
      }
      return { kind: 'integer', value: parsed, line };
    }

    if (/^0b[01](?:_?[01])*$/.test(raw)) {
      const parsed = Number.parseInt(raw.slice(2).replace(/_/g, ''), 2);
      if (!Number.isSafeInteger(parsed)) {
        throw new TomlSyntaxError(line, `Binary integer "${raw}" out of range`);
      }
      return { kind: 'integer', value: parsed, line };
    }

    if (
      /^[+-]?(?:0|[1-9](?:_?[0-9])*)(?:\.[0-9](?:_?[0-9])*(?:[eE][+-]?[0-9](?:_?[0-9])*)?|[eE][+-]?[0-9](?:_?[0-9])*)$/.test(
        raw,
      )
    ) {
      const parsed = Number(raw.replace(/_/g, ''));
      if (Number.isNaN(parsed)) {
        throw new TomlSyntaxError(line, `Invalid float "${raw}"`);
      }
      return { kind: 'float', value: parsed, line };
    }

    throw new TomlSyntaxError(line, `Invalid TOML value "${raw}"`);
  }
}

// ---------------------------------------------------------------------------
// Typed Extraction Helpers
// ---------------------------------------------------------------------------

function expectTable(node: TomlNode, path: string): TomlTableNode {
  if (node.kind !== 'table') {
    throw new TomlSyntaxError(
      node.line,
      `Expected table for "${path}", got ${node.kind}`,
    );
  }
  return node;
}

function expectTableArray(node: TomlNode, path: string): TomlTableNode[] {
  if (node.kind === 'array_of_tables') {
    return node.items;
  }
  if (node.kind === 'array') {
    return node.items.map((item, idx) => expectTable(item, `${path}[${idx}]`));
  }
  throw new TomlSyntaxError(
    node.line,
    `Expected array of tables for "${path}", got ${node.kind}`,
  );
}

function expectString(node: TomlNode, path: string): string {
  if (node.kind !== 'string') {
    throw new TomlSyntaxError(
      node.line,
      `Expected string for "${path}", got ${node.kind}`,
    );
  }
  return node.value;
}

function expectBoolean(node: TomlNode, path: string): boolean {
  if (node.kind !== 'boolean') {
    throw new TomlSyntaxError(
      node.line,
      `Expected boolean for "${path}", got ${node.kind}`,
    );
  }
  return node.value;
}

function expectInteger(node: TomlNode, path: string): number {
  if (node.kind !== 'integer') {
    throw new TomlSyntaxError(
      node.line,
      `Expected integer for "${path}", got ${node.kind}`,
    );
  }
  return node.value;
}

function expectStringArray(node: TomlNode, path: string): string[] {
  if (node.kind !== 'array') {
    throw new TomlSyntaxError(
      node.line,
      `Expected array of strings for "${path}", got ${node.kind}`,
    );
  }
  return node.items.map((item, idx) => expectString(item, `${path}[${idx}]`));
}

function expectGroupMatcherArray(node: TomlNode, path: string): GroupMatcher[] {
  if (node.kind !== 'array') {
    throw new TomlSyntaxError(
      node.line,
      `Expected array of group names or positive integer IDs for "${path}", got ${node.kind}`,
    );
  }
  return node.items.map((item, idx) => {
    if (item.kind === 'string' || item.kind === 'integer') {
      return item.value;
    }
    throw new TomlSyntaxError(
      item.line,
      `Expected group name (string) or group ID (integer) for "${path}[${idx}]", got ${item.kind}`,
    );
  });
}

function expectEnum<T extends string>(
  node: TomlNode,
  path: string,
  allowed: readonly T[],
): T {
  const value = expectString(node, path);
  if (!(allowed as readonly string[]).includes(value)) {
    throw new TomlSyntaxError(
      node.line,
      `Invalid value "${value}" for "${path}" (expected one of: ${allowed.join(', ')})`,
    );
  }
  return value as T;
}

function warnUnknownKeys(
  table: TomlTableNode,
  knownKeys: ReadonlySet<string>,
  prefix: string,
  warnings: string[],
): void {
  for (const key of table.entries.keys()) {
    if (!knownKeys.has(key)) {
      const fullKey = prefix ? `${prefix}.${key}` : key;
      warnings.push(`Unrecognized key: ${fullKey}`);
    }
  }
}

// ---------------------------------------------------------------------------
// High-Level Parsers: parseSettingsToml & parseAclToml
// ---------------------------------------------------------------------------

const SETTINGS_TOP_KEYS = new Set([
  'bot',
  'llm',
  'web_search',
  'headless',
  'voice_replay',
  'music_backend',
  'im_connectors',
  'mcp_servers',
  'memory',
  'schedule',
  'logging',
]);
const BOT_KEYS = new Set([
  'nickname',
  'trigger_prefixes',
  'respond_to_private',
  'default_reply_mode',
]);
const LLM_KEYS = new Set([
  'api_key',
  'base_url',
  'model',
  'omni_model',
  'max_context_turns',
]);
const WEB_SEARCH_KEYS = new Set(['provider']);
const HEADLESS_KEYS = new Set([
  'server_address',
  'server_port',
  'server_password',
  'channel_password',
  'channel_id',
  'stt',
  'wakeword',
  'tts',
]);
const HEADLESS_STT_KEYS = new Set([
  'enabled',
  'provider',
  'base_url',
  'api_key',
  'model',
  'language',
]);
const HEADLESS_WAKEWORD_KEYS = new Set(['enabled', 'model', 'window_secs']);
const HEADLESS_TTS_KEYS = new Set([
  'enabled',
  'provider',
  'base_url',
  'api_key',
  'model',
  'voice',
]);
const VOICE_REPLAY_KEYS = new Set(['enabled', 'window_secs', 'direct_commands']);
const MUSIC_BACKEND_KEYS = new Set(['backend', 'base_url', 'musicbot_name']);
const IM_CONNECTOR_KEYS = new Set([
  'id',
  'platform',
  'enabled',
  'writable',
  'allowed_chats',
  'allowed_users',
  'trigger_prefixes',
  'trusted_users',
  'trusted_role',
  'bot_token',
  'api_base_url',
  'endpoint',
  'token',
  'satori_platform',
  'satori_self_id',
]);
const MCP_SERVER_KEYS = new Set([
  'name',
  'description',
  'command',
  'url',
  'client_id',
  'client_secret',
]);
const MEMORY_KEYS = new Set(['enabled']);
const SCHEDULE_KEYS = new Set(['enabled']);
const LOGGING_KEYS = new Set(['file_level', 'max_log_days']);

export function parseSettingsToml(source: string): ParseResult<SettingsConfig> {
  const warnings: string[] = [];
  try {
    const root = new TomlScanner(source).parseDocument();
    const config = createRustDefaultSettings();

    warnUnknownKeys(root, SETTINGS_TOP_KEYS, '', warnings);

    const botNode = root.entries.get('bot');
    if (botNode) {
      const t = expectTable(botNode, 'bot');
      warnUnknownKeys(t, BOT_KEYS, 'bot', warnings);
      const nickname = t.entries.get('nickname');
      if (nickname) config.bot.nickname = expectString(nickname, 'bot.nickname');
      const triggerPrefixes = t.entries.get('trigger_prefixes');
      if (triggerPrefixes) {
        config.bot.trigger_prefixes = expectStringArray(
          triggerPrefixes,
          'bot.trigger_prefixes',
        );
      }
      const respondToPrivate = t.entries.get('respond_to_private');
      if (respondToPrivate) {
        config.bot.respond_to_private = expectBoolean(
          respondToPrivate,
          'bot.respond_to_private',
        );
      }
      const defaultReplyMode = t.entries.get('default_reply_mode');
      if (defaultReplyMode) {
        config.bot.default_reply_mode = expectEnum<ReplyMode>(
          defaultReplyMode,
          'bot.default_reply_mode',
          REPLY_MODES,
        );
      }
    }

    const llmNode = root.entries.get('llm');
    if (llmNode) {
      const t = expectTable(llmNode, 'llm');
      warnUnknownKeys(t, LLM_KEYS, 'llm', warnings);
      const apiKey = t.entries.get('api_key');
      if (apiKey) config.llm.api_key = expectString(apiKey, 'llm.api_key');
      const baseUrl = t.entries.get('base_url');
      if (baseUrl) config.llm.base_url = expectString(baseUrl, 'llm.base_url');
      const model = t.entries.get('model');
      if (model) config.llm.model = expectString(model, 'llm.model');
      const omniModel = t.entries.get('omni_model');
      if (omniModel) {
        config.llm.omni_model = expectBoolean(omniModel, 'llm.omni_model');
      }
      const maxContextTurns = t.entries.get('max_context_turns');
      if (maxContextTurns) {
        config.llm.max_context_turns = expectInteger(
          maxContextTurns,
          'llm.max_context_turns',
        );
      }
    }

    const webSearchNode = root.entries.get('web_search');
    if (webSearchNode) {
      const t = expectTable(webSearchNode, 'web_search');
      warnUnknownKeys(t, WEB_SEARCH_KEYS, 'web_search', warnings);
      const provider = t.entries.get('provider');
      if (provider) {
        config.web_search.provider = expectEnum<WebSearchProvider>(
          provider,
          'web_search.provider',
          WEB_SEARCH_PROVIDERS,
        );
      }
    }

    const headlessNode = root.entries.get('headless');
    if (headlessNode) {
      const t = expectTable(headlessNode, 'headless');
      warnUnknownKeys(t, HEADLESS_KEYS, 'headless', warnings);
      const serverAddress = t.entries.get('server_address');
      if (serverAddress) {
        config.headless.server_address = expectString(
          serverAddress,
          'headless.server_address',
        );
      }
      const serverPort = t.entries.get('server_port');
      if (serverPort) {
        config.headless.server_port = expectInteger(
          serverPort,
          'headless.server_port',
        );
      }
      const serverPassword = t.entries.get('server_password');
      if (serverPassword) {
        config.headless.server_password = expectString(
          serverPassword,
          'headless.server_password',
        );
      }
      const channelPassword = t.entries.get('channel_password');
      if (channelPassword) {
        config.headless.channel_password = expectString(
          channelPassword,
          'headless.channel_password',
        );
      }
      const channelId = t.entries.get('channel_id');
      if (channelId) {
        config.headless.channel_id = expectString(
          channelId,
          'headless.channel_id',
        );
      }

      const sttNode = t.entries.get('stt');
      if (sttNode) {
        const stt = expectTable(sttNode, 'headless.stt');
        warnUnknownKeys(stt, HEADLESS_STT_KEYS, 'headless.stt', warnings);
        const enabled = stt.entries.get('enabled');
        if (enabled) {
          config.headless.stt.enabled = expectBoolean(
            enabled,
            'headless.stt.enabled',
          );
        }
        const provider = stt.entries.get('provider');
        if (provider) {
          config.headless.stt.provider = expectString(
            provider,
            'headless.stt.provider',
          );
        }
        const baseUrl = stt.entries.get('base_url');
        if (baseUrl) {
          config.headless.stt.base_url = expectString(
            baseUrl,
            'headless.stt.base_url',
          );
        }
        const apiKey = stt.entries.get('api_key');
        if (apiKey) {
          config.headless.stt.api_key = expectString(
            apiKey,
            'headless.stt.api_key',
          );
        }
        const model = stt.entries.get('model');
        if (model) {
          config.headless.stt.model = expectString(model, 'headless.stt.model');
        }
        const language = stt.entries.get('language');
        if (language) {
          config.headless.stt.language = expectString(
            language,
            'headless.stt.language',
          );
        }
      }

      const wakewordNode = t.entries.get('wakeword');
      if (wakewordNode) {
        const ww = expectTable(wakewordNode, 'headless.wakeword');
        warnUnknownKeys(
          ww,
          HEADLESS_WAKEWORD_KEYS,
          'headless.wakeword',
          warnings,
        );
        const enabled = ww.entries.get('enabled');
        if (enabled) {
          config.headless.wakeword.enabled = expectBoolean(
            enabled,
            'headless.wakeword.enabled',
          );
        }
        const model = ww.entries.get('model');
        if (model) {
          config.headless.wakeword.model = expectString(
            model,
            'headless.wakeword.model',
          );
        }
        const windowSecs = ww.entries.get('window_secs');
        if (windowSecs) {
          config.headless.wakeword.window_secs = expectInteger(
            windowSecs,
            'headless.wakeword.window_secs',
          );
        }
      }

      const ttsNode = t.entries.get('tts');
      if (ttsNode) {
        const tts = expectTable(ttsNode, 'headless.tts');
        warnUnknownKeys(tts, HEADLESS_TTS_KEYS, 'headless.tts', warnings);
        const enabled = tts.entries.get('enabled');
        if (enabled) {
          config.headless.tts.enabled = expectBoolean(
            enabled,
            'headless.tts.enabled',
          );
        }
        const provider = tts.entries.get('provider');
        if (provider) {
          config.headless.tts.provider = expectEnum<TtsProvider>(
            provider,
            'headless.tts.provider',
            TTS_PROVIDERS,
          );
        }
        const baseUrl = tts.entries.get('base_url');
        if (baseUrl) {
          config.headless.tts.base_url = expectString(
            baseUrl,
            'headless.tts.base_url',
          );
        }
        const apiKey = tts.entries.get('api_key');
        if (apiKey) {
          config.headless.tts.api_key = expectString(
            apiKey,
            'headless.tts.api_key',
          );
        }
        const model = tts.entries.get('model');
        if (model) {
          config.headless.tts.model = expectString(model, 'headless.tts.model');
        }
        const voice = tts.entries.get('voice');
        if (voice) {
          config.headless.tts.voice = expectString(voice, 'headless.tts.voice');
        }
      }
    }

    const voiceReplayNode = root.entries.get('voice_replay');
    if (voiceReplayNode) {
      const t = expectTable(voiceReplayNode, 'voice_replay');
      warnUnknownKeys(t, VOICE_REPLAY_KEYS, 'voice_replay', warnings);
      const enabled = t.entries.get('enabled');
      if (enabled) {
        config.voice_replay.enabled = expectBoolean(
          enabled,
          'voice_replay.enabled',
        );
      }
      const windowSecs = t.entries.get('window_secs');
      if (windowSecs) {
        config.voice_replay.window_secs = expectInteger(
          windowSecs,
          'voice_replay.window_secs',
        );
      }
      const directCommands = t.entries.get('direct_commands');
      if (directCommands) {
        config.voice_replay.direct_commands = expectStringArray(
          directCommands,
          'voice_replay.direct_commands',
        );
      }
    }

    const musicNode = root.entries.get('music_backend');
    if (musicNode) {
      const t = expectTable(musicNode, 'music_backend');
      warnUnknownKeys(t, MUSIC_BACKEND_KEYS, 'music_backend', warnings);
      const backendNode = t.entries.get('backend');
      if (!backendNode) {
        throw new TomlSyntaxError(
          t.line,
          'Missing required key "music_backend.backend"',
        );
      }
      const backend = expectEnum<MusicBackendType>(
        backendNode,
        'music_backend.backend',
        MUSIC_BACKENDS,
      );
      const baseUrlNode = t.entries.get('base_url');
      const baseUrl = baseUrlNode
        ? expectString(baseUrlNode, 'music_backend.base_url')
        : '';
      const botNameNode = t.entries.get('musicbot_name');
      const musicbotName = botNameNode
        ? expectString(botNameNode, 'music_backend.musicbot_name')
        : '';
      config.music_backend = {
        enabled: true,
        backend,
        base_url: baseUrl,
        musicbot_name: musicbotName,
      };
    }

    const imNode = root.entries.get('im_connectors');
    if (imNode) {
      const items = expectTableArray(imNode, 'im_connectors');
      const connectors: ImConnectorConfig[] = [];
      for (let i = 0; i < items.length; i += 1) {
        const t = items[i];
        const prefix = `im_connectors[${i}]`;

        const legacyAclGroups = t.entries.get('acl_groups');
        if (legacyAclGroups) {
          throw new TomlSyntaxError(
            legacyAclGroups.line,
            `Legacy key "${prefix}.acl_groups" is no longer supported. Admitted IM users now use [default] in acl.toml automatically; remove acl_groups and configure trusted_users + trusted_role (default "admin") instead.`,
          );
        }
        const legacyTrustedGroups = t.entries.get('trusted_acl_groups');
        if (legacyTrustedGroups) {
          throw new TomlSyntaxError(
            legacyTrustedGroups.line,
            `Legacy key "${prefix}.trusted_acl_groups" is no longer supported. Use trusted_role = "admin" (or a [[roles]].name from acl.toml) instead.`,
          );
        }

        warnUnknownKeys(t, IM_CONNECTOR_KEYS, prefix, warnings);

        const platformNode = t.entries.get('platform');
        if (!platformNode) {
          throw new TomlSyntaxError(
            t.line,
            `Missing required key "${prefix}.platform"`,
          );
        }
        const platform = expectEnum<ImPlatform>(
          platformNode,
          `${prefix}.platform`,
          IM_PLATFORMS,
        );
        const idNode = t.entries.get('id');
        const id = idNode ? expectString(idNode, `${prefix}.id`) : '';

        const entry: ImConnectorConfig = {
          id,
          platform,
          enabled: t.entries.has('enabled')
            ? expectBoolean(t.entries.get('enabled')!, `${prefix}.enabled`)
            : false,
          writable: t.entries.has('writable')
            ? expectBoolean(t.entries.get('writable')!, `${prefix}.writable`)
            : false,
          allowed_chats: t.entries.has('allowed_chats')
            ? expectStringArray(
                t.entries.get('allowed_chats')!,
                `${prefix}.allowed_chats`,
              )
            : [],
          allowed_users: t.entries.has('allowed_users')
            ? expectStringArray(
                t.entries.get('allowed_users')!,
                `${prefix}.allowed_users`,
              )
            : [],
          trigger_prefixes: t.entries.has('trigger_prefixes')
            ? expectStringArray(
                t.entries.get('trigger_prefixes')!,
                `${prefix}.trigger_prefixes`,
              )
            : ['!claw', '!bot'],
          trusted_users: t.entries.has('trusted_users')
            ? expectStringArray(
                t.entries.get('trusted_users')!,
                `${prefix}.trusted_users`,
              )
            : [],
          trusted_role: t.entries.has('trusted_role')
            ? expectString(
                t.entries.get('trusted_role')!,
                `${prefix}.trusted_role`,
              )
            : DEFAULT_TRUSTED_ROLE,
          bot_token: t.entries.has('bot_token')
            ? expectString(t.entries.get('bot_token')!, `${prefix}.bot_token`)
            : '',
          api_base_url: t.entries.has('api_base_url')
            ? expectString(
                t.entries.get('api_base_url')!,
                `${prefix}.api_base_url`,
              )
            : DEFAULT_TELEGRAM_API_BASE_URL,
          endpoint: t.entries.has('endpoint')
            ? expectString(t.entries.get('endpoint')!, `${prefix}.endpoint`)
            : '',
          token: t.entries.has('token')
            ? expectString(t.entries.get('token')!, `${prefix}.token`)
            : '',
          satori_platform: t.entries.has('satori_platform')
            ? expectString(
                t.entries.get('satori_platform')!,
                `${prefix}.satori_platform`,
              )
            : '',
          satori_self_id: t.entries.has('satori_self_id')
            ? expectString(
                t.entries.get('satori_self_id')!,
                `${prefix}.satori_self_id`,
              )
            : '',
        };
        connectors.push(entry);
      }
      config.im_connectors = connectors;
    }

    const mcpNode = root.entries.get('mcp_servers');
    if (mcpNode) {
      const items = expectTableArray(mcpNode, 'mcp_servers');
      const servers: McpServerConfig[] = [];
      for (let i = 0; i < items.length; i += 1) {
        const t = items[i];
        const prefix = `mcp_servers[${i}]`;
        warnUnknownKeys(t, MCP_SERVER_KEYS, prefix, warnings);

        const name = t.entries.has('name')
          ? expectString(t.entries.get('name')!, `${prefix}.name`)
          : '';
        const description = t.entries.has('description')
          ? expectString(t.entries.get('description')!, `${prefix}.description`)
          : '';
        const command = t.entries.has('command')
          ? expectString(t.entries.get('command')!, `${prefix}.command`)
          : '';
        const url = t.entries.has('url')
          ? expectString(t.entries.get('url')!, `${prefix}.url`)
          : '';
        const client_id = t.entries.has('client_id')
          ? expectString(t.entries.get('client_id')!, `${prefix}.client_id`)
          : '';
        const client_secret = t.entries.has('client_secret')
          ? expectString(
              t.entries.get('client_secret')!,
              `${prefix}.client_secret`,
            )
          : '';

        const hasCommand = command.trim().length > 0;
        const hasUrl = url.trim().length > 0;

        if (hasCommand && hasUrl) {
          throw new TomlSyntaxError(
            t.line,
            `${prefix} cannot specify both "command" and "url"`,
          );
        }

        const hasLocalKey =
          t.entries.has('command') ||
          t.entries.has('name') ||
          t.entries.has('description');
        const hasCloudKey =
          t.entries.has('url') ||
          t.entries.has('client_id') ||
          t.entries.has('client_secret');

        if (hasCommand || (!hasUrl && hasLocalKey && !hasCloudKey)) {
          if (client_id.trim().length > 0 || client_secret.trim().length > 0) {
            const errLine =
              client_id.trim().length > 0
                ? (t.entries.get('client_id')?.line ?? t.line)
                : (t.entries.get('client_secret')?.line ?? t.line);
            throw new TomlSyntaxError(
              errLine,
              `${prefix}: "client_id" and "client_secret" are not allowed for local stdio MCP servers`,
            );
          }
          servers.push({
            kind: 'local',
            name,
            description,
            command,
          });
        } else if (hasUrl || (hasCloudKey && !hasLocalKey)) {
          if (name.trim().length > 0) {
            throw new TomlSyntaxError(
              t.entries.get('name')?.line ?? t.line,
              `${prefix}: "name" is not allowed for cloud MCP servers (derived automatically from url)`,
            );
          }
          if (description.trim().length > 0) {
            throw new TomlSyntaxError(
              t.entries.get('description')?.line ?? t.line,
              `${prefix}: "description" is not allowed for cloud MCP servers`,
            );
          }
          servers.push({
            kind: 'cloud',
            url,
            client_id,
            client_secret,
          });
        } else {
          throw new TomlSyntaxError(
            t.line,
            `${prefix} must specify either "command" (local) or "url" (cloud)`,
          );
        }
      }
      config.mcp_servers = servers;
    }

    const memoryNode = root.entries.get('memory');
    if (memoryNode) {
      const t = expectTable(memoryNode, 'memory');
      warnUnknownKeys(t, MEMORY_KEYS, 'memory', warnings);
      const enabled = t.entries.get('enabled');
      if (enabled) {
        config.memory.enabled = expectBoolean(enabled, 'memory.enabled');
      }
    }

    const scheduleNode = root.entries.get('schedule');
    if (scheduleNode) {
      const t = expectTable(scheduleNode, 'schedule');
      warnUnknownKeys(t, SCHEDULE_KEYS, 'schedule', warnings);
      const enabled = t.entries.get('enabled');
      if (enabled) {
        config.schedule.enabled = expectBoolean(enabled, 'schedule.enabled');
      }
    }

    const loggingNode = root.entries.get('logging');
    if (loggingNode) {
      const t = expectTable(loggingNode, 'logging');
      warnUnknownKeys(t, LOGGING_KEYS, 'logging', warnings);
      const fileLevel = t.entries.get('file_level');
      if (fileLevel) {
        config.logging.file_level = expectEnum<LogLevel>(
          fileLevel,
          'logging.file_level',
          LOG_LEVELS,
        );
      }
      const maxLogDays = t.entries.get('max_log_days');
      if (maxLogDays) {
        config.logging.max_log_days = expectInteger(
          maxLogDays,
          'logging.max_log_days',
        );
      }
    }

    return { ok: true, value: config, warnings };
  } catch (err) {
    if (err instanceof TomlSyntaxError) {
      return {
        ok: false,
        error: { line: err.line, message: err.message },
        warnings,
      };
    }
    return {
      ok: false,
      error: {
        line: 1,
        message: err instanceof Error ? err.message : String(err),
      },
      warnings,
    };
  }
}

const ACL_TOP_KEYS = new Set(['default', 'admin', 'roles']);
const ACL_LEGACY_TOP_KEYS = new Set(['rules', 'acl', 'protected_group_ids']);
const ACL_DEFAULT_KEYS = new Set(['deny_tools', 'extra_tools']);
const ACL_ADMIN_KEYS = new Set([
  'server_groups',
  'channel_groups',
  'uids',
  'extra_tools',
]);
const ACL_ROLE_KEYS = new Set([
  'name',
  'server_groups',
  'channel_groups',
  'uids',
  'allow_tools',
  'can_target_admins',
]);

function rejectUnknownAclKeys(
  table: TomlTableNode,
  knownKeys: ReadonlySet<string>,
  prefix: string,
): void {
  for (const [key, node] of table.entries.entries()) {
    if (!knownKeys.has(key)) {
      const fullKey = prefix ? `${prefix}.${key}` : key;
      throw new TomlSyntaxError(
        node.line,
        `Unknown key "${fullKey}" in acl.toml (allowed keys here: ${Array.from(knownKeys).join(', ')})`,
      );
    }
  }
}

export function parseAclToml(source: string): ParseResult<AclConfig> {
  const warnings: string[] = [];
  try {
    const root = new TomlScanner(source).parseDocument();

    for (const [key, node] of root.entries.entries()) {
      if (ACL_LEGACY_TOP_KEYS.has(key)) {
        throw new TomlSyntaxError(
          node.line,
          `Legacy ACL key "${key}" is no longer supported. Migrate acl.toml to [default], [admin], and [[roles]] (e.g. [admin] server_groups = ["Server Admin"]).`,
        );
      }
      if (!ACL_TOP_KEYS.has(key)) {
        throw new TomlSyntaxError(
          node.line,
          `Unknown top-level key "${key}" in acl.toml (expected [default], [admin], or [[roles]]).`,
        );
      }
    }

    const config = createRustDefaultAcl();

    const defaultNode = root.entries.get('default');
    if (defaultNode) {
      const t = expectTable(defaultNode, 'default');
      rejectUnknownAclKeys(t, ACL_DEFAULT_KEYS, 'default');
      const denyTools = t.entries.get('deny_tools');
      if (denyTools) {
        config.default.deny_tools = expectStringArray(
          denyTools,
          'default.deny_tools',
        );
      }
      const extraTools = t.entries.get('extra_tools');
      if (extraTools) {
        config.default.extra_tools = expectStringArray(
          extraTools,
          'default.extra_tools',
        );
      }
    }

    const adminNode = root.entries.get('admin');
    if (adminNode) {
      const t = expectTable(adminNode, 'admin');
      rejectUnknownAclKeys(t, ACL_ADMIN_KEYS, 'admin');
      const serverGroups = t.entries.get('server_groups');
      if (serverGroups) {
        config.admin.server_groups = expectGroupMatcherArray(
          serverGroups,
          'admin.server_groups',
        );
      }
      const channelGroups = t.entries.get('channel_groups');
      if (channelGroups) {
        config.admin.channel_groups = expectGroupMatcherArray(
          channelGroups,
          'admin.channel_groups',
        );
      }
      const uids = t.entries.get('uids');
      if (uids) {
        config.admin.uids = expectStringArray(uids, 'admin.uids');
      }
      const extraTools = t.entries.get('extra_tools');
      if (extraTools) {
        config.admin.extra_tools = expectStringArray(
          extraTools,
          'admin.extra_tools',
        );
      }
    }

    const rolesNode = root.entries.get('roles');
    if (rolesNode) {
      const items = expectTableArray(rolesNode, 'roles');
      const roles: AclRoleConfig[] = [];
      for (let i = 0; i < items.length; i += 1) {
        const t = items[i];
        const prefix = `roles[${i}]`;
        rejectUnknownAclKeys(t, ACL_ROLE_KEYS, prefix);

        const nameNode = t.entries.get('name');
        if (!nameNode) {
          throw new TomlSyntaxError(
            t.line,
            `Missing required key "${prefix}.name"`,
          );
        }

        roles.push({
          name: expectString(nameNode, `${prefix}.name`),
          server_groups: t.entries.has('server_groups')
            ? expectGroupMatcherArray(
                t.entries.get('server_groups')!,
                `${prefix}.server_groups`,
              )
            : [],
          channel_groups: t.entries.has('channel_groups')
            ? expectGroupMatcherArray(
                t.entries.get('channel_groups')!,
                `${prefix}.channel_groups`,
              )
            : [],
          uids: t.entries.has('uids')
            ? expectStringArray(t.entries.get('uids')!, `${prefix}.uids`)
            : [],
          allow_tools: t.entries.has('allow_tools')
            ? expectStringArray(
                t.entries.get('allow_tools')!,
                `${prefix}.allow_tools`,
              )
            : [],
          can_target_admins: t.entries.has('can_target_admins')
            ? expectBoolean(
                t.entries.get('can_target_admins')!,
                `${prefix}.can_target_admins`,
              )
            : false,
        });
      }
      config.roles = roles;
    }

    return {
      ok: true,
      value: config,
      warnings,
    };
  } catch (err) {
    if (err instanceof TomlSyntaxError) {
      return {
        ok: false,
        error: { line: err.line, message: err.message },
        warnings,
      };
    }
    return {
      ok: false,
      error: {
        line: 1,
        message: err instanceof Error ? err.message : String(err),
      },
      warnings,
    };
  }
}
