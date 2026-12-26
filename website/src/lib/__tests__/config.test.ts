import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import {
  ALL_BUILTIN_TOOLS,
  DEFAULT_ADMIN_SERVER_GROUP,
  DEFAULT_CHANNEL_ADMIN_ALIAS,
  DEFAULT_REGULAR_TOOLS,
  DEFAULT_RESTRICTED_TOOLS,
  DEFAULT_TRUSTED_ROLE,
  type AclConfig,
  type SettingsConfig,
  collectMcpAclSuggestions,
  createChannelAdminRolePreset,
  createDefaultAcl,
  createDefaultAclRole,
  createDefaultImConnector,
  createDefaultMcpServer,
  createDefaultSettings,
  createRustDefaultAcl,
  deriveCloudMcpName,
  normalizeMcpHttpUrl,
  resolvedMcpServerName,
  sha256Hex,
} from '../configSchema';
import {
  isKnownBuiltinTool,
  isValidAclToolEntry,
  isValidMcpAclPattern,
  parseStdioCommand,
  validateAcl,
  validateSettings,
} from '../configValidation';
import {
  parseAclToml,
  parseSettingsToml,
  serializeAclToml,
  serializeSettingsToml,
} from '../tomlCodec';

interface ExpectMatchers<T> {
  toBe(expected: T): void;
  toEqual(expected: unknown): void;
  toContain(item: unknown): void;
  toHaveLength(length: number): void;
  toBeNull(): void;
  toBeGreaterThan(n: number): void;
  not: ExpectMatchers<T>;
}

declare function describe(name: string, fn: () => void): void;
declare function test(name: string, fn: () => void): void;
declare function expect<T>(actual: T): ExpectMatchers<T>;

const REPO_ROOT = resolve(__dirname, '../../../..');
const EXAMPLE_SETTINGS_PATH = resolve(
  REPO_ROOT,
  'examples/config/settings.toml',
);
const EXAMPLE_ACL_PATH = resolve(REPO_ROOT, 'examples/config/acl.toml');

const UNCOMMENT_PREFIXES = [
  '# base_url =',
  '# [[mcp_servers]]',
  '# name =',
  '# description =',
  '# command =',
  '# url =',
  '# client_id =',
  '# client_secret =',
];

function uncommentExampleMcp(raw: string): string {
  return raw
    .split(/\r?\n/)
    .map((line) =>
      UNCOMMENT_PREFIXES.some((prefix) => line.startsWith(prefix))
        ? line.slice(2)
        : line,
    )
    .join('\n');
}

function errorIssues<T extends { severity: string }>(issues: T[]): T[] {
  return issues.filter((issue) => issue.severity === 'error');
}

describe('configSchema defaults and helpers', () => {
  test('tool tiering constants match all 7 regular and 7 restricted built-in capabilities', () => {
    expect(DEFAULT_REGULAR_TOOLS).toEqual([
      'get_client_info',
      'music_control',
      'web_search',
      'web_fetch',
      'send_message',
      'memory',
      'schedule',
    ]);
    expect(DEFAULT_RESTRICTED_TOOLS).toEqual([
      'kick_client',
      'ban_client',
      'move_client',
      'poke_client',
      'voice_replay',
      'memory:bind',
      'schedule:tts',
    ]);
    expect(ALL_BUILTIN_TOOLS).toHaveLength(14);
    for (const tool of ALL_BUILTIN_TOOLS) {
      expect(isKnownBuiltinTool(tool)).toBe(true);
      expect(isValidAclToolEntry(tool)).toBe(true);
    }
  });

  test('default settings serialize, roundtrip, and validate with zero issues', () => {
    const defaults = createDefaultSettings();
    const defaultAcl = createDefaultAcl();
    expect(validateSettings(defaults, defaultAcl)).toEqual([]);

    const toml = serializeSettingsToml(defaults);
    const parsed = parseSettingsToml(toml);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.warnings).toEqual([]);
      expect(parsed.value).toEqual(defaults);
      expect(validateSettings(parsed.value, defaultAcl)).toEqual([]);
    }
  });

  test('default ACL serializes, roundtrips, and validates with zero issues', () => {
    const defaults = createDefaultAcl();
    expect(defaults.admin.server_groups).toEqual([DEFAULT_ADMIN_SERVER_GROUP]);
    expect(defaults.admin.extra_tools).toEqual([]);
    expect(defaults.roles).toEqual([createChannelAdminRolePreset()]);
    expect(validateAcl(defaults)).toEqual([]);

    const toml = serializeAclToml(defaults);
    const parsed = parseAclToml(toml);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.warnings).toEqual([]);
      expect(parsed.value).toEqual(defaults);
      expect(validateAcl(parsed.value)).toEqual([]);
    }
  });

  test('empty-roles ACL serializes cleanly without [[roles]] and roundtrips', () => {
    const minimalAcl: AclConfig = {
      default: { deny_tools: [], extra_tools: [] },
      admin: {
        server_groups: ['Server Admin'],
        channel_groups: [],
        uids: [],
        extra_tools: [],
      },
      roles: [],
    };

    const toml = serializeAclToml(minimalAcl);
    expect(toml.includes('[[roles]]')).toBe(false);
    expect(toml).toContain('[default]');
    expect(toml).toContain('[admin]');
    expect(toml).toContain('server_groups = ["Server Admin"]');

    const parsed = parseAclToml(toml);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.warnings).toEqual([]);
      expect(parsed.value).toEqual(minimalAcl);
      expect(validateAcl(parsed.value)).toEqual([]);
    }
  });

  test('factory helpers produce expected default shapes', () => {
    const tg = createDefaultImConnector('telegram');
    expect(tg.platform).toBe('telegram');
    expect(tg.enabled).toBe(false);
    expect(tg.trusted_role).toBe(DEFAULT_TRUSTED_ROLE);
    expect(tg.api_base_url).toBe('https://api.telegram.org');

    const satori = createDefaultImConnector('satori');
    expect(satori.platform).toBe('satori');
    expect(satori.trusted_role).toBe(DEFAULT_TRUSTED_ROLE);
    expect(satori.endpoint).toBe('http://127.0.0.1:5500/v1');

    const localMcp = createDefaultMcpServer('local');
    expect(localMcp).toEqual({
      kind: 'local',
      name: '',
      description: '',
      command: '',
    });

    const cloudMcp = createDefaultMcpServer('cloud');
    expect(cloudMcp).toEqual({
      kind: 'cloud',
      url: '',
      client_id: '',
      client_secret: '',
    });

    const role = createDefaultAclRole();
    expect(role).toEqual({
      name: '',
      server_groups: [],
      channel_groups: [],
      uids: [],
      allow_tools: [],
      can_target_admins: false,
    });

    const preset = createChannelAdminRolePreset();
    expect(preset).toEqual({
      name: 'channel_admin',
      server_groups: [],
      channel_groups: [DEFAULT_CHANNEL_ADMIN_ALIAS],
      uids: [],
      allow_tools: ['kick_client', 'move_client', 'schedule:tts'],
      can_target_admins: false,
    });
  });

  test('resolvedMcpServerName and collectMcpAclSuggestions work across local & cloud', () => {
    const servers = [
      {
        kind: 'local' as const,
        name: 'filesystem',
        description: 'local fs',
        command: 'npx -y @modelcontextprotocol/server-filesystem /tmp',
      },
      {
        kind: 'local' as const,
        name: 'bad name',
        description: '',
        command: 'npx server',
      },
      {
        kind: 'cloud' as const,
        url: 'https://mcp.example.com/mcp',
        client_id: '',
        client_secret: '',
      },
      {
        kind: 'cloud' as const,
        url: 'https://mcp.example.com/other',
        client_id: '',
        client_secret: '',
      },
      {
        kind: 'cloud' as const,
        url: '',
        client_id: '',
        client_secret: '',
      },
    ];

    expect(resolvedMcpServerName(servers[0])).toBe('filesystem');
    expect(resolvedMcpServerName(servers[1])).toBeNull();
    expect(resolvedMcpServerName(servers[2])).toBe('mcp_example_com');
    expect(resolvedMcpServerName(servers[4])).toBeNull();

    expect(collectMcpAclSuggestions(servers)).toEqual([
      'mcp:filesystem:*',
      'mcp:mcp_example_com:*',
    ]);
  });
});

describe('deriveCloudMcpName & normalizeMcpHttpUrl (Rust parity)', () => {
  test('pure-TS SHA-256 matches known test vectors', () => {
    expect(sha256Hex('')).toBe(
      'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
    );
    expect(sha256Hex('abc')).toBe(
      'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
    );
    expect(
      sha256Hex('abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq'),
    ).toBe('248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1');
    expect(
      sha256Hex('very-long-subdomain-alpha.mcp.enterprise.example.com'),
    ).toBe('1cc0b470c9c890e02765c17b0aca983c9ac055df7c23b611e7f7790c98f54990');
  });

  test('deriveCloudMcpName matches Rust outputs including >32-char SHA-256 truncation', () => {
    const cases: Array<[string, string]> = [
      ['https://mcp.example.com/mcp', 'mcp_example_com'],
      ['https://mcp.example.com./mcp', 'mcp_example_com'],
      ['mcp.example.com/v1', 'mcp_example_com'],
      ['https://MCP.Example.COM/mcp', 'mcp_example_com'],
      ['http://127.0.0.1:8080/mcp', '127_0_0_1'],
      ['http://localhost:3000/mcp', 'localhost'],
      ['http://[::1]:8080/mcp', 'ip6_1'],
      ['http://[fd00::1]:8080/mcp', 'fd00_1'],
      [
        'https://very-long-subdomain-alpha.mcp.enterprise.example.com',
        'very-long-subdomain-alp_1cc0b470',
      ],
      [
        'https://very-long-subdomain-alpha.mcp.enterprise.other.com',
        'very-long-subdomain-alp_ac48c2c5',
      ],
    ];

    for (const [rawUrl, expected] of cases) {
      const derived = deriveCloudMcpName(rawUrl);
      expect(derived).toBe(expected);
      expect(derived!.length <= 32).toBe(true);
    }
  });

  test('normalizeMcpHttpUrl accepts valid bare/explicit URLs and rejects unsafe URLs', () => {
    expect(normalizeMcpHttpUrl('mcp.example.com')?.href).toBe(
      'https://mcp.example.com/',
    );
    expect(normalizeMcpHttpUrl('mcp.example.com/v1/mcp')?.href).toBe(
      'https://mcp.example.com/v1/mcp',
    );
    expect(
      normalizeMcpHttpUrl('mcp.example.com/mcp?next=https://other')?.href,
    ).toBe('https://mcp.example.com/mcp?next=https://other');
    expect(normalizeMcpHttpUrl('mcp.example.com:8443/mcp')?.href).toBe(
      'https://mcp.example.com:8443/mcp',
    );
    expect(normalizeMcpHttpUrl('[::1]:8080/mcp')?.href).toBe(
      'https://[::1]:8080/mcp',
    );

    for (const allowed of [
      'https://mcp.example.com/mcp',
      'https://8.8.8.8/mcp',
      'https://[2606:4700:4700::1111]/mcp',
      'http://localhost:8080/mcp',
      'http://127.0.0.1:8080/mcp',
      'http://10.0.0.5:3000/mcp',
      'http://172.16.0.5:3000/mcp',
      'http://192.168.1.5:3000/mcp',
      'http://[::1]:8080/mcp',
      'http://[fd00::1]:8080/mcp',
      'http://[::ffff:127.0.0.1]:8080/mcp',
      'http://[::ffff:10.0.0.5]:8080/mcp',
    ]) {
      expect(normalizeMcpHttpUrl(allowed)).not.toBeNull();
    }

    for (const rejected of [
      '',
      '   ',
      '//mcp.example.com/mcp',
      '/mcp',
      'javascript:',
      'javascript:/alert(1)',
      'javascript:alert(1)',
      'file:/etc/passwd',
      'data:',
      'data:text/plain,hello',
      'http:/example.com',
      'https:/example.com',
      'http:80/mcp',
      'tel:12345',
      'mailto:user@example.com',
      'about:blank',
      'urn:isbn:1234',
      'blob:https://example.com/1',
      'mcp.example.com:/mcp',
      'mcp.example.com:abc/mcp',
      '[::1]:/mcp',
      'ftp://mcp.example.com/mcp',
      'ws://mcp.example.com/mcp',
      'https://user:pass@mcp.example.com/mcp',
      'https://user@mcp.example.com/mcp',
      'https://:@mcp.example.com/mcp',
      'http://0.0.0.0:8080/mcp',
      'http://[::]:8080/mcp',
      'http://169.254.169.254/latest/meta-data',
      'http://[fe80::1]/mcp',
      'http://224.0.0.1/mcp',
      'http://255.255.255.255/mcp',
      'http://[ff02::1]/mcp',
      'http://[::ffff:169.254.169.254]/mcp',
      'http://[::ffff:0.0.0.0]/mcp',
      'http://100.64.0.1/mcp',
      'http://169.254.43518/mcp',
      'http://0/mcp',
    ]) {
      expect(normalizeMcpHttpUrl(rejected)).toBeNull();
    }
  });
});

describe('actual examples/config/settings.toml and acl.toml', () => {
  test('parses raw examples/config/settings.toml with zero errors and roundtrips cleanly', () => {
    const raw = readFileSync(EXAMPLE_SETTINGS_PATH, 'utf8');
    const parsed = parseSettingsToml(raw);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;

    expect(parsed.warnings).toEqual([]);
    expect(validateSettings(parsed.value)).toEqual([]);

    expect(parsed.value.bot.nickname).toBe('TSClaw');
    expect(parsed.value.bot.default_reply_mode).toBe('channel');
    expect(parsed.value.llm.model).toBe('gpt-4o');
    expect(parsed.value.llm.max_context_turns).toBe(3);
    expect(parsed.value.web_search.provider).toBe('exa');
    expect(parsed.value.headless.server_port).toBe(9987);
    expect(parsed.value.headless.tts.provider).toBe('mimo');
    expect(parsed.value.voice_replay.direct_commands).toEqual([
      '!replay',
      '!回放',
    ]);
    expect(parsed.value.music_backend).toEqual({
      enabled: true,
      backend: 'ts3audiobot',
      base_url: '',
      musicbot_name: 'TS3AudioBot',
    });
    expect(parsed.value.im_connectors).toHaveLength(2);
    expect(parsed.value.im_connectors[0].id).toBe('tg-main');
    expect(parsed.value.im_connectors[0].platform).toBe('telegram');
    expect(parsed.value.im_connectors[0].trusted_role).toBe('admin');
    expect(parsed.value.im_connectors[1].id).toBe('satori-qq');
    expect(parsed.value.im_connectors[1].platform).toBe('satori');
    expect(parsed.value.im_connectors[1].trusted_role).toBe('admin');
    expect(parsed.value.mcp_servers).toEqual([]);
    expect(parsed.value.memory).toEqual({ enabled: false });
    expect(parsed.value.schedule).toEqual({ enabled: false });
    expect(parsed.value.logging).toEqual({
      file_level: 'debug',
      max_log_days: 7,
    });

    const serialized = serializeSettingsToml(parsed.value);
    const reparsed = parseSettingsToml(serialized);
    expect(reparsed.ok).toBe(true);
    if (reparsed.ok) {
      expect(reparsed.warnings).toEqual([]);
      expect(reparsed.value).toEqual(parsed.value);
    }
  });

  test('parses examples/config/settings.toml with [[mcp_servers]] uncommented and roundtrips', () => {
    const raw = readFileSync(EXAMPLE_SETTINGS_PATH, 'utf8');
    const uncommented = uncommentExampleMcp(raw);
    const parsed = parseSettingsToml(uncommented);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;

    expect(parsed.warnings).toEqual([]);
    expect(validateSettings(parsed.value)).toEqual([]);
    expect(parsed.value.music_backend.base_url).toBe('http://127.0.0.1:8009');
    expect(parsed.value.mcp_servers).toEqual([
      {
        kind: 'local',
        name: 'filesystem',
        description: '读取指定目录下的本地文件',
        command: 'npx -y @modelcontextprotocol/server-filesystem /tmp',
      },
      {
        kind: 'cloud',
        url: 'https://mcp.example.com/mcp',
        client_id: '',
        client_secret: '',
      },
    ]);
    expect(collectMcpAclSuggestions(parsed.value.mcp_servers)).toEqual([
      'mcp:filesystem:*',
      'mcp:mcp_example_com:*',
    ]);

    const serialized = serializeSettingsToml(parsed.value);
    const reparsed = parseSettingsToml(serialized);
    expect(reparsed.ok).toBe(true);
    if (reparsed.ok) {
      expect(reparsed.warnings).toEqual([]);
      expect(reparsed.value).toEqual(parsed.value);
    }
  });

  test('parses actual examples/config/acl.toml with zero errors, cross-validates, and roundtrips cleanly', () => {
    const rawAcl = readFileSync(EXAMPLE_ACL_PATH, 'utf8');
    const parsedAcl = parseAclToml(rawAcl);
    expect(parsedAcl.ok).toBe(true);
    if (!parsedAcl.ok) return;

    expect(parsedAcl.warnings).toEqual([]);
    expect(validateAcl(parsedAcl.value)).toEqual([]);
    expect(parsedAcl.value.admin.server_groups).toContain('Server Admin');
    expect(parsedAcl.value.admin.extra_tools).toEqual([]);

    const rawSettings = readFileSync(EXAMPLE_SETTINGS_PATH, 'utf8');
    const parsedSettings = parseSettingsToml(rawSettings);
    expect(parsedSettings.ok).toBe(true);
    if (parsedSettings.ok) {
      expect(validateSettings(parsedSettings.value, parsedAcl.value)).toEqual(
        [],
      );
    }

    const serialized = serializeAclToml(parsedAcl.value);
    const reparsed = parseAclToml(serialized);
    expect(reparsed.ok).toBe(true);
    if (reparsed.ok) {
      expect(reparsed.warnings).toEqual([]);
      expect(reparsed.value).toEqual(parsedAcl.value);
    }
  });
});

describe('tomlCodec serialization rules and parser edge cases', () => {
  test('emits strictly 3 keys for local MCP and strictly 3 keys for cloud MCP', () => {
    const config = createDefaultSettings();
    config.mcp_servers = [
      {
        kind: 'local',
        name: 'filesystem',
        description: 'Local files',
        command:
          'API_KEY="a b" npx -y @modelcontextprotocol/server-filesystem /tmp',
      },
      {
        kind: 'cloud',
        url: 'https://mcp.example.com/mcp',
        client_id: 'cid-1',
        client_secret: 'csec-1',
      },
    ];

    const toml = serializeSettingsToml(config);
    const mcpBlocks = toml
      .split('\n\n')
      .filter((block) => block.startsWith('[[mcp_servers]]'));
    expect(mcpBlocks).toHaveLength(2);

    const localKeys = mcpBlocks[0]
      .split('\n')
      .slice(1)
      .map((line) => line.split('=')[0].trim());
    expect(localKeys).toEqual(['name', 'description', 'command']);

    const cloudKeys = mcpBlocks[1]
      .split('\n')
      .slice(1)
      .map((line) => line.split('=')[0].trim());
    expect(cloudKeys).toEqual(['url', 'client_id', 'client_secret']);
  });

  test('emits platform-specific IM fields with trusted_role and respects music_backend toggle', () => {
    const config = createDefaultSettings();
    config.music_backend.enabled = false;
    config.memory.enabled = true;
    config.schedule.enabled = true;
    const tg = createDefaultImConnector('telegram');
    tg.trusted_role = 'channel_admin';
    const satori = createDefaultImConnector('satori');
    config.im_connectors = [tg, satori];

    const toml = serializeSettingsToml(config);
    expect(toml.includes('[music_backend]')).toBe(false);
    expect(toml).toContain('[memory]\nenabled = true');
    expect(toml).toContain('[schedule]\nenabled = true');

    const imBlocks = toml
      .split('\n\n')
      .filter((block) => block.startsWith('[[im_connectors]]'));
    expect(imBlocks).toHaveLength(2);

    const tgKeys = imBlocks[0]
      .split('\n')
      .slice(1)
      .map((line) => line.split('=')[0].trim());
    expect(tgKeys).toContain('trusted_role');
    expect(tgKeys).toContain('bot_token');
    expect(tgKeys).toContain('api_base_url');
    expect(tgKeys).not.toContain('acl_groups');
    expect(tgKeys).not.toContain('trusted_acl_groups');
    expect(tgKeys).not.toContain('endpoint');
    expect(tgKeys).not.toContain('token');

    const satKeys = imBlocks[1]
      .split('\n')
      .slice(1)
      .map((line) => line.split('=')[0].trim());
    expect(satKeys).toContain('trusted_role');
    expect(satKeys).toContain('endpoint');
    expect(satKeys).toContain('token');
    expect(satKeys).not.toContain('acl_groups');
    expect(satKeys).not.toContain('trusted_acl_groups');
    expect(satKeys).not.toContain('bot_token');
    expect(satKeys).not.toContain('api_base_url');

    const reparsed = parseSettingsToml(toml);
    expect(reparsed.ok).toBe(true);
    if (reparsed.ok) {
      expect(reparsed.value.music_backend.enabled).toBe(false);
      expect(reparsed.value.memory.enabled).toBe(true);
      expect(reparsed.value.schedule.enabled).toBe(true);
      expect(reparsed.value.im_connectors).toEqual(config.im_connectors);
    }
  });

  test('omits music_backend.base_url for chat backends when empty, keeps for tsbot_backend', () => {
    const chatCfg = createDefaultSettings();
    chatCfg.music_backend = {
      enabled: true,
      backend: 'ts3audiobot',
      base_url: '',
      musicbot_name: 'TS3AudioBot',
    };
    const chatToml = serializeSettingsToml(chatCfg);
    const chatMusicBlock = chatToml
      .split('\n\n')
      .find((b) => b.startsWith('[music_backend]'))!;
    expect(chatMusicBlock.includes('base_url')).toBe(false);

    const httpCfg = createDefaultSettings();
    httpCfg.music_backend = {
      enabled: true,
      backend: 'tsbot_backend',
      base_url: 'http://127.0.0.1:8009',
      musicbot_name: 'TSBot',
    };
    const httpToml = serializeSettingsToml(httpCfg);
    const httpMusicBlock = httpToml
      .split('\n\n')
      .find((b) => b.startsWith('[music_backend]'))!;
    expect(httpMusicBlock.includes('base_url = "http://127.0.0.1:8009"')).toBe(
      true,
    );
  });

  test('roundtrips non-numeric channel names and escaped paths in headless.channel_id', () => {
    const cases = [
      { value: '12', expectedTomlLine: 'channel_id = "12"' },
      { value: '语音大厅', expectedTomlLine: 'channel_id = "语音大厅"' },
      { value: '语音/大厅', expectedTomlLine: 'channel_id = "语音/大厅"' },
      {
        value: 'Voice/Squad\\/1',
        expectedTomlLine: 'channel_id = "Voice/Squad\\\\/1"',
      },
    ];

    for (const { value, expectedTomlLine } of cases) {
      const cfg = createDefaultSettings();
      cfg.headless.channel_id = value;

      expect(validateSettings(cfg)).toEqual([]);

      const toml = serializeSettingsToml(cfg);
      expect(toml).toContain(expectedTomlLine);

      const parsed = parseSettingsToml(toml);
      expect(parsed.ok).toBe(true);
      if (parsed.ok) {
        expect(parsed.warnings).toEqual([]);
        expect(parsed.value.headless.channel_id).toBe(value);
        expect(validateSettings(parsed.value)).toEqual([]);
      }
    }
  });

  test('handles escapes, literal strings, multiline arrays, partial ACL defaults, and mixed group matchers', () => {
    const settingsToml = `
# leading comment
[bot]
nickname = "TS\\tClaw \\"v1\\" \\u4E2D\\u6587 #not-comment"
trigger_prefixes = [
  '!tsclaw', # inline array comment
  "!bot\\\\1",
]
unknown_bot_flag = true

[headless.wakeword]
enabled = false
model = 'wakeword.onnx'
threshold = 0.3
window_secs = 15

[[im_connectors]]
id = "tg-1"
platform = "telegram"
`;
    const parsed = parseSettingsToml(settingsToml);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.bot.nickname).toBe('TS\tClaw "v1" 中文 #not-comment');
      expect(parsed.value.bot.trigger_prefixes).toEqual(['!tsclaw', '!bot\\1']);
      expect(parsed.value.bot.default_reply_mode).toBe('private');
      expect(parsed.value.music_backend.enabled).toBe(false);
      expect(parsed.value.headless.wakeword.window_secs).toBe(15);
      expect(parsed.value.im_connectors[0].trusted_role).toBe('admin');
      expect(parsed.warnings).toContain('Unrecognized key: bot.unknown_bot_flag');
      expect(parsed.warnings).toContain(
        'Unrecognized key: headless.wakeword.threshold',
      );
    }

    // Empty acl.toml yields Rust default (admin = ["Server Admin"], no roles)
    const emptyAcl = parseAclToml('# comments only\n');
    expect(emptyAcl.ok).toBe(true);
    if (emptyAcl.ok) {
      expect(emptyAcl.value).toEqual(createRustDefaultAcl());
      expect(validateAcl(emptyAcl.value)).toEqual([]);
    }

    // [admin] omitting server_groups keeps default ["Server Admin"]; explicit [] clears it
    const implicitAdmin = parseAclToml(`[admin]\nuids = ["abc123="]\n`);
    expect(implicitAdmin.ok).toBe(true);
    if (implicitAdmin.ok) {
      expect(implicitAdmin.value.admin.server_groups).toEqual(['Server Admin']);
      expect(implicitAdmin.value.admin.uids).toEqual(['abc123=']);
    }

    const explicitEmptyAdmin = parseAclToml(
      `[admin]\nserver_groups = []\nuids = ["abc123="]\n`,
    );
    expect(explicitEmptyAdmin.ok).toBe(true);
    if (explicitEmptyAdmin.ok) {
      expect(explicitEmptyAdmin.value.admin.server_groups).toEqual([]);
    }

    // Full new ACL format with mixed string/int matchers, @default_channel_admin, and MCP patterns
    const fullAclToml = `
[default]
deny_tools = ["web_search"]
extra_tools = ["voice_replay"]

[admin]
server_groups = ["Server Admin", 6]
channel_groups = ["@default_channel_admin", 5]
uids = ["uid-admin-1="]
extra_tools = ["mcp:*", "mcp:filesystem:read_file"]

[[roles]]
name = "channel_admin"
channel_groups = ["@default_channel_admin"]
allow_tools = [
  "kick_client",
  "move_client",
  "schedule:tts",
  "mcp:docs:*",
]
can_target_admins = false
`;
    const parsedAcl = parseAclToml(fullAclToml);
    expect(parsedAcl.ok).toBe(true);
    if (parsedAcl.ok) {
      expect(parsedAcl.warnings).toEqual([]);
      expect(validateAcl(parsedAcl.value)).toEqual([]);
      expect(parsedAcl.value.default).toEqual({
        deny_tools: ['web_search'],
        extra_tools: ['voice_replay'],
      });
      expect(parsedAcl.value.admin).toEqual({
        server_groups: ['Server Admin', 6],
        channel_groups: ['@default_channel_admin', 5],
        uids: ['uid-admin-1='],
        extra_tools: ['mcp:*', 'mcp:filesystem:read_file'],
      });
      expect(parsedAcl.value.roles).toEqual([
        {
          name: 'channel_admin',
          server_groups: [],
          channel_groups: ['@default_channel_admin'],
          uids: [],
          allow_tools: [
            'kick_client',
            'move_client',
            'schedule:tts',
            'mcp:docs:*',
          ],
          can_target_admins: false,
        },
      ]);

      const roundtripped = parseAclToml(serializeAclToml(parsedAcl.value));
      expect(roundtripped.ok).toBe(true);
      if (roundtripped.ok) {
        expect(roundtripped.value).toEqual(parsedAcl.value);
      }
    }
  });

  test('rejects legacy IM and ACL keys and unknown ACL fields with clear migration errors', () => {
    const legacyImAclGroups = `
[[im_connectors]]
id = "tg-main"
platform = "telegram"
acl_groups = [8]
`;
    const rIm1 = parseSettingsToml(legacyImAclGroups);
    expect(rIm1.ok).toBe(false);
    if (!rIm1.ok) {
      expect(rIm1.error.line).toBe(5);
      expect(rIm1.error.message).toContain('acl_groups');
      expect(rIm1.error.message).toContain('trusted_role');
    }

    const legacyImTrustedGroups = `
[[im_connectors]]
id = "tg-main"
platform = "telegram"
trusted_acl_groups = [7]
`;
    const rIm2 = parseSettingsToml(legacyImTrustedGroups);
    expect(rIm2.ok).toBe(false);
    if (!rIm2.ok) {
      expect(rIm2.error.line).toBe(5);
      expect(rIm2.error.message).toContain('trusted_acl_groups');
      expect(rIm2.error.message).toContain('trusted_role');
    }

    const legacyRulesAcl = `
[[rules]]
server_group_ids = [6]
allowed_tools = ["*"]
`;
    const rAcl1 = parseAclToml(legacyRulesAcl);
    expect(rAcl1.ok).toBe(false);
    if (!rAcl1.ok) {
      expect(rAcl1.error.line).toBe(2);
      expect(rAcl1.error.message).toContain('rules');
      expect(rAcl1.error.message).toContain('[admin]');
    }

    const legacyAclSection = `
[acl]
protected_group_ids = [6, 7, 8]
`;
    const rAcl2 = parseAclToml(legacyAclSection);
    expect(rAcl2.ok).toBe(false);
    if (!rAcl2.ok) {
      expect(rAcl2.error.line).toBe(2);
      expect(rAcl2.error.message).toContain('acl');
    }

    const legacyTopProtected = `protected_group_ids = [6]\n`;
    const rAcl3 = parseAclToml(legacyTopProtected);
    expect(rAcl3.ok).toBe(false);
    if (!rAcl3.ok) {
      expect(rAcl3.error.line).toBe(1);
      expect(rAcl3.error.message).toContain('protected_group_ids');
    }

    const unknownSectionAcl = `[unknown_section]\nfoo = 1\n`;
    const rAcl4 = parseAclToml(unknownSectionAcl);
    expect(rAcl4.ok).toBe(false);
    if (!rAcl4.ok) {
      expect(rAcl4.error.line).toBe(1);
    }

    const unknownRoleFieldAcl = `[[roles]]\nname = "mod"\nallowed_tools = ["kick_client"]\n`;
    const rAcl5 = parseAclToml(unknownRoleFieldAcl);
    expect(rAcl5.ok).toBe(false);
    if (!rAcl5.ok) {
      expect(rAcl5.error.line).toBe(3);
      expect(rAcl5.error.message).toContain('allowed_tools');
    }

    const missingRoleNameAcl = `[[roles]]\nallow_tools = ["kick_client"]\n`;
    const rAcl6 = parseAclToml(missingRoleNameAcl);
    expect(rAcl6.ok).toBe(false);
    if (!rAcl6.ok) {
      expect(rAcl6.error.line).toBe(1);
      expect(rAcl6.error.message).toContain('roles[0].name');
    }
  });

  test('reports accurate line numbers for syntax errors', () => {
    const badString = `[bot]\nnickname = "unclosed\n`;
    const r1 = parseSettingsToml(badString);
    expect(r1.ok).toBe(false);
    if (!r1.ok) {
      expect(r1.error.line).toBe(2);
    }

    const badMcp = `[[mcp_servers]]\nname = "both"\ncommand = "npx foo"\nurl = "https://mcp.example.com"\n`;
    const r2 = parseSettingsToml(badMcp);
    expect(r2.ok).toBe(false);
    if (!r2.ok) {
      expect(r2.error.line).toBe(1);
    }

    const badGroupType = `[admin]\nserver_groups = [true]\n`;
    const r3 = parseAclToml(badGroupType);
    expect(r3.ok).toBe(false);
    if (!r3.ok) {
      expect(r3.error.line).toBe(2);
    }
  });

  test('rejects cross-kind [[mcp_servers]] fields with hard parse errors matching Rust', () => {
    const localWithClientId = `
[[mcp_servers]]
name = "filesystem"
command = "npx -y server"
client_id = "oauth-id"
`;
    const r1 = parseSettingsToml(localWithClientId);
    expect(r1.ok).toBe(false);
    if (!r1.ok) {
      expect(r1.error.line).toBe(5);
      expect(r1.error.message).toContain('client_id');
    }

    const localWithClientSecret = `
[[mcp_servers]]
name = "filesystem"
command = "npx -y server"
client_secret = "oauth-secret"
`;
    const r2 = parseSettingsToml(localWithClientSecret);
    expect(r2.ok).toBe(false);
    if (!r2.ok) {
      expect(r2.error.line).toBe(5);
      expect(r2.error.message).toContain('client_secret');
    }

    const cloudWithName = `
[[mcp_servers]]
url = "https://mcp.example.com/mcp"
name = "custom"
`;
    const r3 = parseSettingsToml(cloudWithName);
    expect(r3.ok).toBe(false);
    if (!r3.ok) {
      expect(r3.error.line).toBe(4);
      expect(r3.error.message).toContain('"name"');
    }

    const cloudWithDesc = `
[[mcp_servers]]
url = "https://mcp.example.com/mcp"
description = "desc"
`;
    const r4 = parseSettingsToml(cloudWithDesc);
    expect(r4.ok).toBe(false);
    if (!r4.ok) {
      expect(r4.error.line).toBe(4);
      expect(r4.error.message).toContain('"description"');
    }

    const emptyCrossFields = `
[[mcp_servers]]
name = "filesystem"
command = "npx -y server"
client_id = ""
client_secret = ""

[[mcp_servers]]
url = "https://mcp.example.com/mcp"
name = ""
description = ""
`;
    const r5 = parseSettingsToml(emptyCrossFields);
    expect(r5.ok).toBe(true);
    if (r5.ok) {
      expect(r5.warnings).toEqual([]);
      expect(r5.value.mcp_servers).toHaveLength(2);
    }
  });

  test('never emits scientific float syntax for huge integers in formatTomlInt', () => {
    const cfg = createDefaultSettings();
    cfg.llm.max_context_turns = 1e21;
    cfg.logging.max_log_days = 1e21;

    const toml = serializeSettingsToml(cfg);
    expect(toml).toContain('max_context_turns = 1000000000000000000000');
    expect(toml).toContain('max_log_days = 1000000000000000000000');
    expect(toml).not.toContain('1e+21');

    const reparsed = parseSettingsToml(toml);
    expect(reparsed.ok).toBe(false);
    if (!reparsed.ok) {
      expect(reparsed.error.message).toContain('safe integer');
    }
  });
});

describe('configValidation (Rust validation parity)', () => {
  test('reports warning (not error) when llm.omni_model and headless.stt.enabled are both true', () => {
    const cfg = createDefaultSettings();
    cfg.llm.omni_model = true;
    cfg.headless.stt.enabled = true;

    const issues = validateSettings(cfg);
    expect(errorIssues(issues)).toEqual([]);
    expect(issues).toHaveLength(1);
    expect(issues[0].severity).toBe('warning');
    expect(issues[0].id).toBe('headless.voice_input_conflict');
  });

  test('validates llm, bot, headless, wakeword, voice_replay, music_backend, and logging', () => {
    const cfg: SettingsConfig = createDefaultSettings();
    cfg.bot.default_reply_mode =
      'invalid' as SettingsConfig['bot']['default_reply_mode'];
    cfg.llm.model = '   ';
    cfg.llm.base_url = 'ftp://example.com/v1';
    cfg.llm.max_context_turns = -1;
    cfg.headless.server_port = 70000;
    cfg.headless.wakeword.enabled = true;
    cfg.headless.wakeword.model = '';
    cfg.headless.wakeword.window_secs = 301;
    cfg.voice_replay.window_secs = 0;
    cfg.music_backend = {
      enabled: true,
      backend: 'tsbot_backend',
      base_url: '   ',
      musicbot_name: 'TSBot',
    };
    cfg.logging.max_log_days = 0;

    const ids = validateSettings(cfg).map((i) => i.id);
    expect(ids).toContain('bot.default_reply_mode.invalid');
    expect(ids).toContain('llm.model.empty');
    expect(ids).toContain('llm.base_url.invalid');
    expect(ids).toContain('llm.max_context_turns.invalid');
    expect(ids).toContain('headless.server_port.range');
    expect(ids).toContain('headless.wakeword.window_secs.range');
    expect(ids).toContain('headless.wakeword.model.empty');
    expect(ids).toContain('headless.wakeword.requires_voice_input');
    expect(ids).toContain('voice_replay.window_secs.range');
    expect(ids).toContain('music_backend.base_url.required');
    expect(ids).toContain('logging.max_log_days.invalid');
  });

  test('rejects out-of-range u32 and unsafe integers for max_log_days and max_context_turns', () => {
    const u32Overflow = createDefaultSettings();
    u32Overflow.logging.max_log_days = 5_000_000_000;
    expect(validateSettings(u32Overflow).map((i) => i.id)).toContain(
      'logging.max_log_days.invalid',
    );

    const sciNotation = createDefaultSettings();
    sciNotation.logging.max_log_days = 1e21;
    sciNotation.llm.max_context_turns = 1e21;
    const sciIds = validateSettings(sciNotation).map((i) => i.id);
    expect(sciIds).toContain('logging.max_log_days.invalid');
    expect(sciIds).toContain('llm.max_context_turns.invalid');

    const maxValid = createDefaultSettings();
    maxValid.logging.max_log_days = 0xffffffff;
    maxValid.llm.max_context_turns = Number.MAX_SAFE_INTEGER;
    expect(validateSettings(maxValid)).toEqual([]);
  });

  test('validates im_connectors rules including trusted_role cross-check with acl.toml', () => {
    const tg = createDefaultImConnector('telegram');
    tg.id = 'tg:bad';
    tg.enabled = true;
    tg.writable = true;
    tg.allowed_chats = [];
    tg.allowed_users = [' padded '];
    tg.trusted_role = '';
    tg.bot_token = '';
    tg.api_base_url = 'https://user:pass@api.telegram.org?foo=1';

    const dup1 = createDefaultImConnector('satori');
    dup1.id = 'sat-1';
    dup1.enabled = true;
    dup1.trusted_role = 'default';
    dup1.endpoint = 'ws://127.0.0.1:5500/v1';
    dup1.token = '';

    const dup2 = createDefaultImConnector('satori');
    dup2.id = 'sat-1';
    dup2.trusted_role = 'missing_role';
    dup2.trigger_prefixes = [''];

    const okCustom = createDefaultImConnector('telegram');
    okCustom.id = 'tg-role-ok';
    okCustom.trusted_role = 'channel_admin';

    const cfg = createDefaultSettings();
    cfg.im_connectors = [tg, dup1, dup2, okCustom];

    const acl = createDefaultAcl();
    const ids = validateSettings(cfg, acl).map((i) => i.id);
    expect(ids).toContain('im_connectors.0.id.format');
    expect(ids).toContain('im_connectors.0.allowed_users.blank_or_padded');
    expect(ids).toContain('im_connectors.0.trusted_role.empty');
    expect(ids).toContain('im_connectors.0.allowed_chats.required_for_writable');
    expect(ids).toContain('im_connectors.0.api_base_url.invalid');
    expect(ids).toContain('im_connectors.0.bot_token.required');
    expect(ids).toContain('im_connectors.1.trusted_role.reserved_default');
    expect(ids).toContain('im_connectors.1.endpoint.invalid');
    expect(ids).toContain('im_connectors.1.token.required');
    expect(ids).toContain('im_connectors.2.id.duplicate');
    expect(ids).toContain('im_connectors.2.trigger_prefixes.blank_or_padded');
    expect(ids).toContain('im_connectors.2.trusted_role.unknown');
    expect(ids).not.toContain('im_connectors.3.trusted_role.unknown');
  });

  test('parses POSIX stdio commands and rejects invalid syntax', () => {
    const ok = parseStdioCommand(
      'API_KEY="my \\"secret\\" \\$1 \\\\x" SINGLE=\'a b\' ESC=a\\ b npx -y "@scope/pkg" --flag=1 FOO=after',
    );
    expect(ok.ok).toBe(true);
    if (ok.ok) {
      expect(ok.value.program).toBe('npx');
      expect(ok.value.env).toEqual({
        API_KEY: 'my "secret" $1 \\x',
        SINGLE: 'a b',
        ESC: 'a b',
      });
      expect(ok.value.args).toEqual([
        '-y',
        '@scope/pkg',
        '--flag=1',
        'FOO=after',
      ]);
    }

    const quotedProg = parseStdioCommand('"KEY=val" cmd NEXT=1');
    expect(quotedProg.ok).toBe(true);
    if (quotedProg.ok) {
      expect(quotedProg.value.env).toEqual({});
      expect(quotedProg.value.program).toBe('KEY=val');
      expect(quotedProg.value.args).toEqual(['cmd', 'NEXT=1']);
    }

    for (const bad of [
      '',
      '   ',
      'FOO=bar',
      'FOO=1 "" arg',
      "cmd 'unclosed",
      'cmd "unclosed',
      'cmd trailing\\',
      'A=b\0c cmd',
    ]) {
      expect(parseStdioCommand(bad).ok).toBe(false);
    }
  });

  test('validates mcp_servers (local, cloud, OAuth pairing, and global name uniqueness)', () => {
    const cfg = createDefaultSettings();
    cfg.mcp_servers = [
      {
        kind: 'local',
        name: 'mcp_example_com',
        description: 'ok local',
        command: 'npx -y server',
      },
      {
        kind: 'cloud',
        url: 'https://mcp.example.com/mcp',
        client_id: 'only-id',
        client_secret: '',
      },
      {
        kind: 'local',
        name: 'bad.name',
        description: '',
        command: 'FOO=bar',
      },
      {
        kind: 'cloud',
        url: 'http://169.254.169.254/latest/meta-data',
        client_id: '',
        client_secret: '',
      },
    ];

    const ids = validateSettings(cfg).map((i) => i.id);
    expect(ids).toContain('mcp_servers.1.url.duplicate_name');
    expect(ids).toContain('mcp_servers.1.oauth.unpaired');
    expect(ids).toContain('mcp_servers.2.name.invalid');
    expect(ids).toContain('mcp_servers.2.command.missing_executable');
    expect(ids).toContain('mcp_servers.3.url.blocked_ip');
  });

  test('validates MCP patterns, tool names, group matchers, aliases, UIDs, and role names in acl.toml', () => {
    expect(isValidMcpAclPattern('mcp:*')).toBe(true);
    expect(isValidMcpAclPattern('mcp:docs:*')).toBe(true);
    expect(isValidMcpAclPattern('mcp:docs:ns:read')).toBe(true);
    for (const bad of [
      '*',
      'mcp_tools',
      'mcp:',
      'mcp:docs',
      'mcp:docs:',
      'mcp::*',
      'mcp:*:*',
      'mcp:bad name:tool',
      'mcp:docs.v1:tool',
      'mcp:docs: read',
      `mcp:${'a'.repeat(33)}:*`,
    ]) {
      expect(isValidMcpAclPattern(bad)).toBe(false);
    }

    const badAcl: AclConfig = {
      default: {
        deny_tools: ['', 'unknown_tool_typo'],
        extra_tools: ['*', 'mcp_tools', 'mcp:docs:'],
      },
      admin: {
        server_groups: [0, -1, 1.5, '0', '@default_channel_admin', ' padded '],
        channel_groups: ['@unknown_alias', '@default_channel_admin', 5],
        uids: ['  '],
        extra_tools: ['*', 'mcp:*', 'kick_typo'],
      },
      roles: [
        {
          name: 'Admin',
          server_groups: ['@foo'],
          channel_groups: ['4294967296'],
          uids: [''],
          allow_tools: ['mcp_tools', 'mcp:docs:*', 'memory:bind'],
          can_target_admins: false,
        },
        {
          name: 'DEFAULT',
          server_groups: [],
          channel_groups: [],
          uids: [],
          allow_tools: [],
          can_target_admins: false,
        },
        {
          name: 'bad role!',
          server_groups: [],
          channel_groups: [],
          uids: [],
          allow_tools: [],
          can_target_admins: false,
        },
        {
          name: 'Mod',
          server_groups: ['6'],
          channel_groups: [],
          uids: [],
          allow_tools: ['kick_client'],
          can_target_admins: false,
        },
        {
          name: 'mod',
          server_groups: [],
          channel_groups: [],
          uids: [],
          allow_tools: [],
          can_target_admins: false,
        },
        {
          name: '',
          server_groups: [],
          channel_groups: [],
          uids: [],
          allow_tools: [],
          can_target_admins: false,
        },
      ],
    };

    const issues = validateAcl(badAcl);
    const ids = issues.map((i) => i.id);

    // All invalid entries must be flagged as severity: 'error'
    for (const issue of issues) {
      expect(issue.severity).toBe('error');
    }

    expect(ids).toContain('acl.default.deny_tools.0.empty');
    expect(ids).toContain('acl.default.deny_tools.1.unknown_tool');
    expect(ids).toContain('acl.default.extra_tools.0.bare_wildcard');
    expect(ids).toContain('acl.default.extra_tools.1.bare_mcp_tools');
    expect(ids).toContain('acl.default.extra_tools.2.invalid_mcp_pattern');

    expect(ids).toContain('acl.admin.server_groups.0.non_positive_id');
    expect(ids).toContain('acl.admin.server_groups.1.non_positive_id');
    expect(ids).toContain('acl.admin.server_groups.2.non_positive_id');
    expect(ids).toContain('acl.admin.server_groups.3.non_positive_id');
    expect(ids).toContain('acl.admin.server_groups.4.alias_in_server_groups');
    expect(ids).toContain('acl.admin.server_groups.5.blank_or_padded');
    expect(ids).toContain('acl.admin.channel_groups.0.unknown_alias');
    expect(ids).not.toContain('acl.admin.channel_groups.1.unknown_alias');
    expect(ids).toContain('acl.admin.uids.0.blank_or_padded');
    expect(ids).toContain('acl.admin.extra_tools.0.bare_wildcard');
    expect(ids).not.toContain('acl.admin.extra_tools.1.invalid_mcp_pattern');
    expect(ids).toContain('acl.admin.extra_tools.2.unknown_tool');

    expect(ids).toContain('acl.roles.0.name.reserved');
    expect(ids).toContain('acl.roles.0.server_groups.0.alias_in_server_groups');
    expect(ids).toContain('acl.roles.0.channel_groups.0.non_positive_id');
    expect(ids).toContain('acl.roles.0.uids.0.blank_or_padded');
    expect(ids).toContain('acl.roles.0.allow_tools.0.bare_mcp_tools');
    expect(ids).toContain('acl.roles.1.name.reserved');
    expect(ids).toContain('acl.roles.2.name.format');
    expect(ids).not.toContain('acl.roles.3.server_groups.0.non_positive_id');
    expect(ids).toContain('acl.roles.4.name.duplicate');
    expect(ids).toContain('acl.roles.5.name.empty');
  });
});
