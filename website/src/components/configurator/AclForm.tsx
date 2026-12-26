import React, { useState } from 'react';
import {
  type AclConfig,
  type AclRoleConfig,
  type BuiltinToolName,
  DEFAULT_REGULAR_TOOLS,
  DEFAULT_RESTRICTED_TOOLS,
  createChannelAdminRolePreset,
  createDefaultAclRole,
} from '../../lib/configSchema';
import type { ValidationIssue } from '../../lib/configValidation';
import styles from '../../pages/config.module.css';
import {
  Field,
  GroupMatcherListInput,
  StringListInput,
  ToggleField,
} from './FieldControls';
import type { ConfigCopy, Locale } from './i18n';
import {
  CheckIcon,
  ChevronDownIcon,
  ChevronUpIcon,
  CloseIcon,
  PlusIcon,
  TrashIcon,
} from './icons';

interface AclFormProps {
  config: AclConfig;
  onChange: (next: AclConfig) => void;
  mcpSuggestions: readonly string[];
  issues: readonly ValidationIssue[];
  issuesByField: Map<string, ValidationIssue[]>;
  locale: Locale;
  copy: ConfigCopy;
}

const REGULAR_TOOL_SET: ReadonlySet<string> = new Set(DEFAULT_REGULAR_TOOLS);
const RESTRICTED_TOOL_SET: ReadonlySet<string> = new Set(
  DEFAULT_RESTRICTED_TOOLS,
);

function toggleItem(items: readonly string[], value: string): string[] {
  return items.includes(value)
    ? items.filter((item) => item !== value)
    : [...items, value];
}

function addUniqueItem(items: readonly string[], value: string): string[] {
  return items.includes(value) ? [...items] : [...items, value];
}

function removeItem(items: readonly string[], value: string): string[] {
  return items.filter((item) => item !== value);
}

function collectFieldIssues(
  issues: readonly ValidationIssue[],
  prefix: string,
): ValidationIssue[] {
  return issues.filter(
    (issue) =>
      issue.file === 'acl' &&
      (issue.field === prefix || issue.field.startsWith(`${prefix}[`)),
  );
}

function summarizeRoleMatchers(role: AclRoleConfig, copy: ConfigCopy): string {
  const parts: string[] = [];
  if (role.server_groups.length > 0) {
    parts.push(copy.acl.roleSummaryServer(role.server_groups));
  }
  if (role.channel_groups.length > 0) {
    parts.push(copy.acl.roleSummaryChannel(role.channel_groups));
  }
  if (role.uids.length > 0) {
    parts.push(copy.acl.roleSummaryUids(role.uids.length));
  }
  if (parts.length === 0) {
    return copy.acl.roleSummaryImOnly;
  }
  return parts.join(' + ');
}

interface CustomToolAdderProps {
  id: string;
  onAdd: (pattern: string) => void;
  copy: ConfigCopy;
}

function CustomToolAdder({ id, onAdd, copy }: CustomToolAdderProps) {
  const [draft, setDraft] = useState('');

  const commit = () => {
    const trimmed = draft.trim();
    if (!trimmed) {
      return;
    }
    onAdd(trimmed);
    setDraft('');
  };

  return (
    <div className={styles.listInputRow}>
      <input
        id={id}
        type="text"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            e.preventDefault();
            commit();
          }
        }}
        placeholder={copy.acl.customToolPlaceholder}
        spellCheck={false}
        className={`${styles.input} ${styles.inputMono}`}
      />
      <button
        type="button"
        className={`${styles.btnSecondary} ${styles.btnSmall}`}
        onClick={commit}
      >
        {copy.controls.addItem}
      </button>
    </div>
  );
}

interface ToolCheckboxGridProps {
  tools: readonly BuiltinToolName[];
  selected: readonly string[];
  onToggle: (tool: string) => void;
  copy: ConfigCopy;
}

function ToolCheckboxGrid({
  tools,
  selected,
  onToggle,
  copy,
}: ToolCheckboxGridProps) {
  return (
    <div className={styles.toolGrid}>
      {tools.map((toolName) => {
        const checked = selected.includes(toolName);
        return (
          <label
            key={toolName}
            className={`${styles.toolCheckbox} ${
              checked ? styles.toolCheckboxChecked : ''
            }`}
          >
            <input
              type="checkbox"
              checked={checked}
              onChange={() => onToggle(toolName)}
            />
            <span className={styles.toolCheckboxText}>
              <span className={styles.toolCodeName}>{toolName}</span>
              <span className={styles.toolDesc}>
                {copy.acl.builtinTools[toolName]}
              </span>
            </span>
          </label>
        );
      })}
    </div>
  );
}

interface McpQuickPillsProps {
  selected: readonly string[];
  mcpSuggestions: readonly string[];
  onToggle: (pattern: string) => void;
  copy: ConfigCopy;
}

function McpQuickPills({
  selected,
  mcpSuggestions,
  onToggle,
  copy,
}: McpQuickPillsProps) {
  const patterns = ['mcp:*', ...mcpSuggestions];
  return (
    <div className={styles.mcpPillsBlock}>
      <span className={styles.mcpPillsLabel}>
        {copy.acl.mcpSuggestionsLabel}
      </span>
      <div className={styles.mcpPillRow}>
        {patterns.map((pattern) => {
          const active = selected.includes(pattern);
          return (
            <button
              key={pattern}
              type="button"
              aria-pressed={active}
              className={`${styles.mcpPill} ${
                active ? styles.mcpPillActive : ''
              }`}
              onClick={() => onToggle(pattern)}
            >
              {active ? <CheckIcon size={13} /> : <PlusIcon size={13} />}
              <span>{pattern}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

interface ExtraChipListProps {
  items: readonly string[];
  onRemove: (value: string) => void;
  copy: ConfigCopy;
}

function ExtraChipList({ items, onRemove, copy }: ExtraChipListProps) {
  if (items.length === 0) {
    return null;
  }
  return (
    <div className={styles.chipList}>
      {items.map((tool, idx) => (
        <span key={`${tool}-${idx}`} className={styles.chip}>
          <span>{tool}</span>
          <button
            type="button"
            className={styles.chipRemove}
            aria-label={copy.controls.removeItemAria(tool)}
            onClick={() => onRemove(tool)}
          >
            <CloseIcon size={12} />
          </button>
        </span>
      ))}
    </div>
  );
}

export function AclForm({
  config,
  onChange,
  mcpSuggestions,
  issues,
  issuesByField,
  locale,
  copy,
}: AclFormProps) {
  const mcpPillSet = new Set(['mcp:*', ...mcpSuggestions]);

  const hasChannelAdminPreset = config.roles.some(
    (role) => role.name.toLowerCase() === 'channel_admin',
  );

  const updateDefault = (patch: Partial<AclConfig['default']>) => {
    onChange({
      ...config,
      default: { ...config.default, ...patch },
    });
  };

  const updateAdmin = (patch: Partial<AclConfig['admin']>) => {
    onChange({
      ...config,
      admin: { ...config.admin, ...patch },
    });
  };

  const addRole = () => {
    onChange({
      ...config,
      roles: [...config.roles, createDefaultAclRole()],
    });
  };

  const addChannelAdminPreset = () => {
    onChange({
      ...config,
      roles: [...config.roles, createChannelAdminRolePreset()],
    });
  };

  const updateRole = (idx: number, nextRole: AclRoleConfig) => {
    onChange({
      ...config,
      roles: config.roles.map((r, i) => (i === idx ? nextRole : r)),
    });
  };

  const removeRole = (idx: number) => {
    onChange({
      ...config,
      roles: config.roles.filter((_, i) => i !== idx),
    });
  };

  const moveRole = (idx: number, delta: -1 | 1) => {
    const target = idx + delta;
    if (target < 0 || target >= config.roles.length) {
      return;
    }
    const next = [...config.roles];
    const [moved] = next.splice(idx, 1);
    next.splice(target, 0, moved);
    onChange({ ...config, roles: next });
  };

  const denyIssues = collectFieldIssues(issues, 'default.deny_tools');
  const defaultExtraIssues = collectFieldIssues(issues, 'default.extra_tools');
  const adminServerIssues = collectFieldIssues(issues, 'admin.server_groups');
  const adminChannelIssues = collectFieldIssues(issues, 'admin.channel_groups');
  const adminUidIssues = collectFieldIssues(issues, 'admin.uids');
  const adminExtraIssues = collectFieldIssues(issues, 'admin.extra_tools');

  const unexpectedDenyItems = config.default.deny_tools.filter(
    (t) => !REGULAR_TOOL_SET.has(t),
  );
  const customDefaultExtraItems = config.default.extra_tools.filter(
    (t) => !RESTRICTED_TOOL_SET.has(t) && !mcpPillSet.has(t),
  );
  const customAdminExtraItems = config.admin.extra_tools.filter(
    (t) => !mcpPillSet.has(t),
  );

  return (
    <div className={styles.formPane}>
      {/* 1. [default] */}
      <section id="section-default" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.acl.defaultHeading}</h2>
        </div>
        <p className={styles.sectionNote}>{copy.acl.defaultNote}</p>

        <div className={styles.fieldGrid}>
          <Field
            id="acl-default-deny"
            fieldKey="default.deny_tools"
            label={copy.acl.denyTools}
            tip={copy.acl.denyToolsTip}
            issues={denyIssues}
            locale={locale}
            copy={copy}
            spanFull
          >
            <div className={styles.fieldStack}>
              <ToolCheckboxGrid
                tools={DEFAULT_REGULAR_TOOLS}
                selected={config.default.deny_tools}
                onToggle={(tool) =>
                  updateDefault({
                    deny_tools: toggleItem(config.default.deny_tools, tool),
                  })
                }
                copy={copy}
              />
              <ExtraChipList
                items={unexpectedDenyItems}
                onRemove={(tool) =>
                  updateDefault({
                    deny_tools: removeItem(config.default.deny_tools, tool),
                  })
                }
                copy={copy}
              />
            </div>
          </Field>

          <Field
            id="acl-default-extra"
            fieldKey="default.extra_tools"
            label={copy.acl.defaultExtraTools}
            tip={copy.acl.defaultExtraToolsTip}
            issues={defaultExtraIssues}
            locale={locale}
            copy={copy}
            spanFull
          >
            <div className={styles.fieldStack}>
              <ToolCheckboxGrid
                tools={DEFAULT_RESTRICTED_TOOLS}
                selected={config.default.extra_tools}
                onToggle={(tool) =>
                  updateDefault({
                    extra_tools: toggleItem(config.default.extra_tools, tool),
                  })
                }
                copy={copy}
              />
              <McpQuickPills
                selected={config.default.extra_tools}
                mcpSuggestions={mcpSuggestions}
                onToggle={(pattern) =>
                  updateDefault({
                    extra_tools: toggleItem(
                      config.default.extra_tools,
                      pattern,
                    ),
                  })
                }
                copy={copy}
              />
              <div className={styles.listInputWrap}>
                <CustomToolAdder
                  id="acl-default-extra"
                  onAdd={(pattern) =>
                    updateDefault({
                      extra_tools: addUniqueItem(
                        config.default.extra_tools,
                        pattern,
                      ),
                    })
                  }
                  copy={copy}
                />
                <ExtraChipList
                  items={customDefaultExtraItems}
                  onRemove={(tool) =>
                    updateDefault({
                      extra_tools: removeItem(config.default.extra_tools, tool),
                    })
                  }
                  copy={copy}
                />
              </div>
            </div>
          </Field>
        </div>
      </section>

      {/* 2. [admin] */}
      <section id="section-admin" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.acl.adminHeading}</h2>
        </div>
        <p className={styles.sectionNote}>{copy.acl.adminNote}</p>

        <div className={styles.fieldGrid}>
          <Field
            id="acl-admin-server-groups"
            fieldKey="admin.server_groups"
            label={copy.acl.serverGroups}
            tip={copy.acl.serverGroupsTip}
            issues={adminServerIssues}
            locale={locale}
            copy={copy}
          >
            <GroupMatcherListInput
              id="acl-admin-server-groups"
              values={config.admin.server_groups}
              onChange={(values) => updateAdmin({ server_groups: values })}
              placeholder={copy.acl.serverGroupsPlaceholder}
              hasError={adminServerIssues.length > 0}
              copy={copy}
            />
          </Field>

          <Field
            id="acl-admin-channel-groups"
            fieldKey="admin.channel_groups"
            label={copy.acl.channelGroups}
            tip={copy.acl.channelGroupsTip}
            issues={adminChannelIssues}
            locale={locale}
            copy={copy}
          >
            <GroupMatcherListInput
              id="acl-admin-channel-groups"
              values={config.admin.channel_groups}
              onChange={(values) => updateAdmin({ channel_groups: values })}
              placeholder={copy.acl.channelGroupsPlaceholder}
              allowDefaultChannelAdmin
              hasError={adminChannelIssues.length > 0}
              copy={copy}
            />
          </Field>

          <Field
            id="acl-admin-uids"
            fieldKey="admin.uids"
            label={copy.acl.uids}
            tip={copy.acl.uidsTip}
            issues={adminUidIssues}
            locale={locale}
            copy={copy}
            spanFull
          >
            <StringListInput
              id="acl-admin-uids"
              values={config.admin.uids}
              onChange={(values) => updateAdmin({ uids: values })}
              placeholder={copy.acl.uidsPlaceholder}
              hasError={adminUidIssues.length > 0}
              copy={copy}
            />
          </Field>

          <Field
            id="acl-admin-extra"
            fieldKey="admin.extra_tools"
            label={copy.acl.adminExtraTools}
            tip={copy.acl.adminExtraToolsTip}
            issues={adminExtraIssues}
            locale={locale}
            copy={copy}
            spanFull
          >
            <div className={styles.fieldStack}>
              <McpQuickPills
                selected={config.admin.extra_tools}
                mcpSuggestions={mcpSuggestions}
                onToggle={(pattern) =>
                  updateAdmin({
                    extra_tools: toggleItem(config.admin.extra_tools, pattern),
                  })
                }
                copy={copy}
              />
              <div className={styles.listInputWrap}>
                <CustomToolAdder
                  id="acl-admin-extra"
                  onAdd={(pattern) =>
                    updateAdmin({
                      extra_tools: addUniqueItem(
                        config.admin.extra_tools,
                        pattern,
                      ),
                    })
                  }
                  copy={copy}
                />
                <ExtraChipList
                  items={customAdminExtraItems}
                  onRemove={(tool) =>
                    updateAdmin({
                      extra_tools: removeItem(config.admin.extra_tools, tool),
                    })
                  }
                  copy={copy}
                />
              </div>
            </div>
          </Field>
        </div>
      </section>

      {/* 3. [[roles]] */}
      <section id="section-roles" className={styles.section} data-field="roles">
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.acl.rolesHeading}</h2>
          <div className={styles.sectionActions}>
            {!hasChannelAdminPreset ? (
              <button
                type="button"
                className={`${styles.btnSecondary} ${styles.btnSmall}`}
                onClick={addChannelAdminPreset}
              >
                <PlusIcon size={14} />
                <span>{copy.acl.addChannelAdminPreset}</span>
              </button>
            ) : null}
            <button
              type="button"
              className={`${styles.btnSecondary} ${styles.btnSmall}`}
              onClick={addRole}
            >
              <PlusIcon size={14} />
              <span>{copy.acl.addRole}</span>
            </button>
          </div>
        </div>
        <p className={styles.sectionNote}>{copy.acl.rolesNote}</p>

        {config.roles.length === 0 ? (
          <p className={styles.emptyState}>{copy.acl.emptyRolesText}</p>
        ) : (
          <div className={styles.itemList}>
            {config.roles.map((role, idx) => {
              const prefix = `roles[${idx}]`;
              const nameIssues = issuesByField.get(`${prefix}.name`);
              const serverIssues = collectFieldIssues(
                issues,
                `${prefix}.server_groups`,
              );
              const channelIssues = collectFieldIssues(
                issues,
                `${prefix}.channel_groups`,
              );
              const uidIssues = collectFieldIssues(issues, `${prefix}.uids`);
              const toolIssues = collectFieldIssues(
                issues,
                `${prefix}.allow_tools`,
              );
              const customRoleTools = role.allow_tools.filter(
                (t) =>
                  !RESTRICTED_TOOL_SET.has(t) &&
                  !REGULAR_TOOL_SET.has(t) &&
                  !mcpPillSet.has(t),
              );

              return (
                <div key={idx} className={styles.listItem}>
                  <div className={styles.listItemHeader}>
                    <div className={styles.listItemMeta}>
                      <span className={styles.itemSummaryTitle}>
                        {role.name.trim() || copy.acl.untitledRole(idx)}
                      </span>
                      <span className={styles.itemMonoMeta}>
                        {summarizeRoleMatchers(role, copy)}
                      </span>
                    </div>
                    <div className={styles.listItemControls}>
                      <button
                        type="button"
                        className={styles.iconBtn}
                        aria-label={copy.controls.moveUp}
                        disabled={idx === 0}
                        onClick={() => moveRole(idx, -1)}
                      >
                        <ChevronUpIcon size={15} />
                      </button>
                      <button
                        type="button"
                        className={styles.iconBtn}
                        aria-label={copy.controls.moveDown}
                        disabled={idx === config.roles.length - 1}
                        onClick={() => moveRole(idx, 1)}
                      >
                        <ChevronDownIcon size={15} />
                      </button>
                      <button
                        type="button"
                        className={`${styles.iconBtn} ${styles.iconBtnDanger}`}
                        aria-label={copy.controls.deleteItem}
                        onClick={() => removeRole(idx)}
                      >
                        <TrashIcon size={15} />
                      </button>
                    </div>
                  </div>

                  <div className={styles.fieldGrid}>
                    <Field
                      id={`role-${idx}-name`}
                      fieldKey={`${prefix}.name`}
                      label={copy.acl.roleName}
                      tip={copy.acl.roleNameTip}
                      issues={nameIssues}
                      locale={locale}
                      copy={copy}
                    >
                      <input
                        id={`role-${idx}-name`}
                        type="text"
                        value={role.name}
                        onChange={(e) =>
                          updateRole(idx, { ...role, name: e.target.value })
                        }
                        placeholder={copy.acl.roleNamePlaceholder}
                        spellCheck={false}
                        className={`${styles.input} ${styles.inputMono} ${
                          nameIssues && nameIssues.length > 0
                            ? styles.inputError
                            : ''
                        }`}
                      />
                    </Field>

                    <ToggleField
                      id={`role-${idx}-target-admins`}
                      fieldKey={`${prefix}.can_target_admins`}
                      label={copy.acl.canTargetAdmins}
                      tip={copy.acl.canTargetAdminsTip}
                      checked={role.can_target_admins}
                      onChange={(checked) =>
                        updateRole(idx, { ...role, can_target_admins: checked })
                      }
                      issues={issuesByField.get(`${prefix}.can_target_admins`)}
                      locale={locale}
                      copy={copy}
                    />

                    <Field
                      id={`role-${idx}-server-groups`}
                      fieldKey={`${prefix}.server_groups`}
                      label={copy.acl.serverGroups}
                      tip={copy.acl.serverGroupsTip}
                      issues={serverIssues}
                      locale={locale}
                      copy={copy}
                    >
                      <GroupMatcherListInput
                        id={`role-${idx}-server-groups`}
                        values={role.server_groups}
                        onChange={(values) =>
                          updateRole(idx, { ...role, server_groups: values })
                        }
                        placeholder={copy.acl.serverGroupsPlaceholder}
                        hasError={serverIssues.length > 0}
                        copy={copy}
                      />
                    </Field>

                    <Field
                      id={`role-${idx}-channel-groups`}
                      fieldKey={`${prefix}.channel_groups`}
                      label={copy.acl.channelGroups}
                      tip={copy.acl.channelGroupsTip}
                      issues={channelIssues}
                      locale={locale}
                      copy={copy}
                    >
                      <GroupMatcherListInput
                        id={`role-${idx}-channel-groups`}
                        values={role.channel_groups}
                        onChange={(values) =>
                          updateRole(idx, { ...role, channel_groups: values })
                        }
                        placeholder={copy.acl.channelGroupsPlaceholder}
                        allowDefaultChannelAdmin
                        hasError={channelIssues.length > 0}
                        copy={copy}
                      />
                    </Field>

                    <Field
                      id={`role-${idx}-uids`}
                      fieldKey={`${prefix}.uids`}
                      label={copy.acl.uids}
                      tip={copy.acl.uidsTip}
                      issues={uidIssues}
                      locale={locale}
                      copy={copy}
                      spanFull
                    >
                      <StringListInput
                        id={`role-${idx}-uids`}
                        values={role.uids}
                        onChange={(values) =>
                          updateRole(idx, { ...role, uids: values })
                        }
                        placeholder={copy.acl.uidsPlaceholder}
                        hasError={uidIssues.length > 0}
                        copy={copy}
                      />
                    </Field>

                    <Field
                      id={`role-${idx}-custom-tool`}
                      fieldKey={`${prefix}.allow_tools`}
                      label={copy.acl.allowTools}
                      tip={copy.acl.allowToolsTip}
                      issues={toolIssues}
                      locale={locale}
                      copy={copy}
                      spanFull
                    >
                      <div className={styles.fieldStack}>
                        <div className={styles.toolGroupBlock}>
                          <span className={styles.toolGroupLabel}>
                            {copy.acl.restrictedGroupLabel}
                          </span>
                          <ToolCheckboxGrid
                            tools={DEFAULT_RESTRICTED_TOOLS}
                            selected={role.allow_tools}
                            onToggle={(tool) =>
                              updateRole(idx, {
                                ...role,
                                allow_tools: toggleItem(role.allow_tools, tool),
                              })
                            }
                            copy={copy}
                          />
                        </div>

                        <div className={styles.toolGroupBlock}>
                          <span className={styles.toolGroupLabel}>
                            {copy.acl.regularGroupLabel}
                          </span>
                          <ToolCheckboxGrid
                            tools={DEFAULT_REGULAR_TOOLS}
                            selected={role.allow_tools}
                            onToggle={(tool) =>
                              updateRole(idx, {
                                ...role,
                                allow_tools: toggleItem(role.allow_tools, tool),
                              })
                            }
                            copy={copy}
                          />
                        </div>

                        <McpQuickPills
                          selected={role.allow_tools}
                          mcpSuggestions={mcpSuggestions}
                          onToggle={(pattern) =>
                            updateRole(idx, {
                              ...role,
                              allow_tools: toggleItem(
                                role.allow_tools,
                                pattern,
                              ),
                            })
                          }
                          copy={copy}
                        />

                        <div className={styles.listInputWrap}>
                          <CustomToolAdder
                            id={`role-${idx}-custom-tool`}
                            onAdd={(pattern) =>
                              updateRole(idx, {
                                ...role,
                                allow_tools: addUniqueItem(
                                  role.allow_tools,
                                  pattern,
                                ),
                              })
                            }
                            copy={copy}
                          />
                          <ExtraChipList
                            items={customRoleTools}
                            onRemove={(tool) =>
                              updateRole(idx, {
                                ...role,
                                allow_tools: removeItem(role.allow_tools, tool),
                              })
                            }
                            copy={copy}
                          />
                        </div>
                      </div>
                    </Field>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </section>
    </div>
  );
}
