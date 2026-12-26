import { createDefaultImConnector } from '../../../lib/configSchema';
import type { ValidationIssue } from '../../../lib/configValidation';
import {
  nextUniqueConnectorId,
  resolveUiSection,
  sectionSeverityMap,
  tokenizeTomlLine,
} from '../helpers';

interface ExpectMatchers<T> {
  toBe(expected: T): void;
}

declare function describe(name: string, fn: () => void): void;
declare function test(name: string, fn: () => void): void;
declare function expect<T>(actual: T): ExpectMatchers<T>;

function makeIssue(
  partial: Partial<ValidationIssue> &
    Pick<ValidationIssue, 'file' | 'section' | 'field' | 'severity'>,
): ValidationIssue {
  return {
    id: partial.id ?? `${partial.field}.err`,
    file: partial.file,
    section: partial.section,
    field: partial.field,
    severity: partial.severity,
    message: partial.message ?? { zh: 'err', en: 'err' },
  };
}

describe('configurator helpers', () => {
  test('resolveUiSection routes voice subfields to voice and server fields to headless', () => {
    expect(
      resolveUiSection(
        makeIssue({
          file: 'settings',
          section: 'headless',
          field: 'headless.server_port',
          severity: 'error',
        }),
      ),
    ).toBe('headless');

    expect(
      resolveUiSection(
        makeIssue({
          file: 'settings',
          section: 'headless',
          field: 'headless.stt.enabled',
          severity: 'warning',
        }),
      ),
    ).toBe('voice');

    expect(
      resolveUiSection(
        makeIssue({
          file: 'settings',
          section: 'headless',
          field: 'headless.wakeword.window_secs',
          severity: 'error',
        }),
      ),
    ).toBe('voice');

    expect(
      resolveUiSection(
        makeIssue({
          file: 'settings',
          section: 'voice_replay',
          field: 'voice_replay.window_secs',
          severity: 'error',
        }),
      ),
    ).toBe('voice');

    expect(
      resolveUiSection(
        makeIssue({
          file: 'settings',
          section: 'memory',
          field: 'memory.enabled',
          severity: 'error',
        }),
      ),
    ).toBe('memory_schedule');

    expect(
      resolveUiSection(
        makeIssue({
          file: 'acl',
          section: 'default',
          field: 'default.deny_tools[0]',
          severity: 'error',
        }),
      ),
    ).toBe('default');

    expect(
      resolveUiSection(
        makeIssue({
          file: 'acl',
          section: 'admin',
          field: 'admin.server_groups[0]',
          severity: 'error',
        }),
      ),
    ).toBe('admin');

    expect(
      resolveUiSection(
        makeIssue({
          file: 'acl',
          section: 'roles',
          field: 'roles[0].name',
          severity: 'error',
        }),
      ),
    ).toBe('roles');
  });

  test('sectionSeverityMap prioritizes error over warning per UI section', () => {
    const map = sectionSeverityMap([
      makeIssue({
        file: 'settings',
        section: 'headless',
        field: 'headless.stt.enabled',
        severity: 'warning',
      }),
      makeIssue({
        file: 'settings',
        section: 'voice_replay',
        field: 'voice_replay.window_secs',
        severity: 'error',
      }),
    ]);
    expect(map.get('voice')).toBe('error');
  });

  test('nextUniqueConnectorId avoids colliding IDs across additions', () => {
    const first = nextUniqueConnectorId([], 'telegram');
    expect(first).toBe('tg-main');

    const c1 = createDefaultImConnector('telegram');
    c1.id = first;
    const second = nextUniqueConnectorId([c1], 'telegram');
    expect(second).toBe('tg-2');

    const c2 = createDefaultImConnector('telegram');
    c2.id = second;
    expect(nextUniqueConnectorId([c1, c2], 'telegram')).toBe('tg-3');
  });

  test('tokenizeTomlLine preserves exact raw line text without data loss', () => {
    const samples = [
      '[headless.stt]',
      '[[mcp_servers]]',
      '[[roles]]',
      'nickname = "TSClaw"',
      'server_port = 9987',
      'omni_model = false',
      'server_groups = ["Server Admin", 6]',
      'trigger_prefixes = ["!tsclaw", "!bot"]',
      '  "kick_client",',
      '',
    ];
    for (const line of samples) {
      const joined = tokenizeTomlLine(line)
        .map((t) => t.text)
        .join('');
      expect(joined).toBe(line);
    }
    expect(tokenizeTomlLine('[bot]')[0].kind).toBe('header');
    expect(tokenizeTomlLine('[[roles]]')[0].kind).toBe('header');
    expect(tokenizeTomlLine('omni_model = true').some((t) => t.kind === 'boolean')).toBe(true);
  });
});
