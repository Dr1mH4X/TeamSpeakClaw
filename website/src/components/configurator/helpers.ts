import type { ImConnectorConfig, ImPlatform } from '../../lib/configSchema';
import type { ValidationIssue, ValidationSeverity } from '../../lib/configValidation';
import type { AclSectionId, SettingsSectionId } from './i18n';

export const SETTINGS_SECTIONS: readonly SettingsSectionId[] = [
  'bot',
  'llm',
  'headless',
  'voice',
  'web_search',
  'music_backend',
  'im_connectors',
  'mcp_servers',
  'memory_schedule',
  'logging',
];

export const ACL_SECTIONS: readonly AclSectionId[] = [
  'default',
  'admin',
  'roles',
];

export function isSettingsSectionId(value: string): value is SettingsSectionId {
  return (SETTINGS_SECTIONS as readonly string[]).includes(value);
}

export function isAclSectionId(value: string): value is AclSectionId {
  return (ACL_SECTIONS as readonly string[]).includes(value);
}

/**
 * Maps a ValidationIssue from configValidation.ts to the UI section anchor ID.
 */
export function resolveUiSection(issue: ValidationIssue): string {
  if (issue.file === 'acl') {
    if (
      issue.section === 'default' ||
      issue.section === 'admin' ||
      issue.section === 'roles'
    ) {
      return issue.section;
    }
    return 'default';
  }
  if (
    issue.field.startsWith('headless.stt.') ||
    issue.field.startsWith('headless.wakeword.') ||
    issue.field.startsWith('headless.tts.') ||
    issue.field.startsWith('voice_replay.')
  ) {
    return 'voice';
  }
  if (issue.field.startsWith('headless.')) {
    return 'headless';
  }
  if (
    issue.field.startsWith('memory.') ||
    issue.field.startsWith('schedule.')
  ) {
    return 'memory_schedule';
  }
  return issue.section;
}

export function sectionSeverityMap(
  issues: readonly ValidationIssue[],
): Map<string, ValidationSeverity> {
  const map = new Map<string, ValidationSeverity>();
  for (const issue of issues) {
    const sec = resolveUiSection(issue);
    const current = map.get(sec);
    if (issue.severity === 'error' || !current) {
      map.set(sec, issue.severity);
    }
  }
  return map;
}

export function indexIssuesByField(
  issues: readonly ValidationIssue[],
): Map<string, ValidationIssue[]> {
  const map = new Map<string, ValidationIssue[]>();
  for (const issue of issues) {
    const list = map.get(issue.field);
    if (list) {
      list.push(issue);
    } else {
      map.set(issue.field, [issue]);
    }
  }
  return map;
}

export function hasIssueWithPrefix(
  issues: readonly ValidationIssue[],
  prefix: string,
): boolean {
  return issues.some(
    (issue) => issue.field === prefix || issue.field.startsWith(`${prefix}.`) || issue.field.startsWith(`${prefix}[`),
  );
}

export function nextUniqueConnectorId(
  connectors: readonly ImConnectorConfig[],
  platform: ImPlatform,
): string {
  const existing = new Set(connectors.map((c) => c.id));
  const preferred = platform === 'telegram' ? 'tg-main' : 'satori-qq';
  if (!existing.has(preferred)) {
    return preferred;
  }
  const stem = platform === 'telegram' ? 'tg' : 'satori';
  let idx = 2;
  while (existing.has(`${stem}-${idx}`)) {
    idx += 1;
  }
  return `${stem}-${idx}`;
}

export type TomlTokenKind =
  | 'header'
  | 'key'
  | 'string'
  | 'number'
  | 'boolean'
  | 'punct'
  | 'comment'
  | 'plain';

export interface TomlToken {
  kind: TomlTokenKind;
  text: string;
}

function tokenizeTomlValue(valuePart: string): TomlToken[] {
  const tokens: TomlToken[] = [];
  let i = 0;
  while (i < valuePart.length) {
    const ch = valuePart[i];
    if (ch === ' ' || ch === '\t') {
      let end = i + 1;
      while (end < valuePart.length && (valuePart[end] === ' ' || valuePart[end] === '\t')) {
        end += 1;
      }
      tokens.push({ kind: 'plain', text: valuePart.slice(i, end) });
      i = end;
    } else if (ch === '"') {
      let end = i + 1;
      while (end < valuePart.length) {
        if (valuePart[end] === '\\' && end + 1 < valuePart.length) {
          end += 2;
        } else if (valuePart[end] === '"') {
          end += 1;
          break;
        } else {
          end += 1;
        }
      }
      tokens.push({ kind: 'string', text: valuePart.slice(i, end) });
      i = end;
    } else if (ch === '[' || ch === ']' || ch === ',') {
      tokens.push({ kind: 'punct', text: ch });
      i += 1;
    } else {
      let end = i + 1;
      while (
        end < valuePart.length &&
        !/[\s,\[\]"]/.test(valuePart[end])
      ) {
        end += 1;
      }
      const word = valuePart.slice(i, end);
      if (word === 'true' || word === 'false') {
        tokens.push({ kind: 'boolean', text: word });
      } else if (/^-?\d+$/.test(word)) {
        tokens.push({ kind: 'number', text: word });
      } else {
        tokens.push({ kind: 'plain', text: word });
      }
      i = end;
    }
  }
  return tokens;
}

export function tokenizeTomlLine(line: string): TomlToken[] {
  const trimmed = line.trim();
  if (trimmed.length === 0) {
    return [{ kind: 'plain', text: line }];
  }
  if (trimmed.startsWith('#')) {
    return [{ kind: 'comment', text: line }];
  }
  if (trimmed.startsWith('[')) {
    if (
      (trimmed.startsWith('[[') && trimmed.endsWith(']]')) ||
      (trimmed.startsWith('[') && trimmed.endsWith(']') && !trimmed.includes('"') && !trimmed.includes(','))
    ) {
      return [{ kind: 'header', text: line }];
    }
  }
  const eqIdx = line.indexOf('=');
  if (eqIdx > 0 && /^[A-Za-z0-9_.\-\s]+$/.test(line.slice(0, eqIdx))) {
    const keyPart = line.slice(0, eqIdx);
    const valPart = line.slice(eqIdx + 1);
    return [
      { kind: 'key', text: keyPart },
      { kind: 'punct', text: '=' },
      ...tokenizeTomlValue(valPart),
    ];
  }
  return tokenizeTomlValue(line);
}
