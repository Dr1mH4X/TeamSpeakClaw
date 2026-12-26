import React, { useId, useState } from 'react';
import {
  DEFAULT_CHANNEL_ADMIN_ALIAS,
  type GroupMatcher,
} from '../../lib/configSchema';
import type { ValidationIssue } from '../../lib/configValidation';
import styles from '../../pages/config.module.css';
import type { ConfigCopy, Locale } from './i18n';
import {
  AlertCircleIcon,
  AlertTriangleIcon,
  CheckIcon,
  CloseIcon,
  EyeIcon,
  EyeOffIcon,
  HelpCircleIcon,
  PlusIcon,
} from './icons';

interface HelpTipProps {
  label: string;
  text: string;
  copy: ConfigCopy;
}

export function HelpTip({ label, text, copy }: HelpTipProps) {
  const [open, setOpen] = useState(false);
  const tipId = useId();

  return (
    <span
      className={styles.helpWrap}
      onMouseLeave={() => setOpen(false)}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
          setOpen(false);
        }
      }}
    >
      <button
        type="button"
        className={styles.helpBtn}
        aria-label={copy.controls.helpAria(label)}
        aria-describedby={tipId}
        aria-expanded={open}
        onClick={() => setOpen((prev) => !prev)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') {
            setOpen(false);
          }
        }}
      >
        <HelpCircleIcon size={14} />
      </button>
      <span
        id={tipId}
        role="tooltip"
        className={`${styles.helpPopover} ${open ? styles.helpPopoverOpen : ''}`}
      >
        {text}
      </span>
    </span>
  );
}

interface FieldIssueListProps {
  issues?: readonly ValidationIssue[];
  locale: Locale;
}

export function FieldIssueList({ issues, locale }: FieldIssueListProps) {
  if (!issues || issues.length === 0) {
    return null;
  }
  return (
    <>
      {issues.map((issue) => {
        const isError = issue.severity === 'error';
        return (
          <div
            key={issue.id}
            role={isError ? 'alert' : 'status'}
            className={`${styles.fieldIssue} ${
              isError ? styles.fieldIssueError : styles.fieldIssueWarn
            }`}
          >
            <span className={styles.fieldIssueIcon}>
              {isError ? (
                <AlertCircleIcon size={13} />
              ) : (
                <AlertTriangleIcon size={13} />
              )}
            </span>
            <span>{issue.message[locale]}</span>
          </div>
        );
      })}
    </>
  );
}

interface FieldProps {
  id: string;
  fieldKey: string;
  label: string;
  tip?: string;
  issues?: readonly ValidationIssue[];
  locale: Locale;
  copy: ConfigCopy;
  spanFull?: boolean;
  children: React.ReactNode;
}

export function Field({
  id,
  fieldKey,
  label,
  tip,
  issues,
  locale,
  copy,
  spanFull,
  children,
}: FieldProps) {
  return (
    <div
      className={`${styles.field} ${spanFull ? styles.fieldSpanFull : ''}`}
      data-field={fieldKey}
    >
      <div className={styles.fieldLabelRow}>
        <label htmlFor={id} className={styles.fieldLabel}>
          {label}
        </label>
        {tip ? <HelpTip label={label} text={tip} copy={copy} /> : null}
      </div>
      {children}
      <FieldIssueList issues={issues} locale={locale} />
    </div>
  );
}

interface ToggleFieldProps {
  id: string;
  fieldKey: string;
  label: string;
  tip?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  issues?: readonly ValidationIssue[];
  locale: Locale;
  copy: ConfigCopy;
  spanFull?: boolean;
}

export function ToggleField({
  id,
  fieldKey,
  label,
  tip,
  checked,
  onChange,
  issues,
  locale,
  copy,
  spanFull,
}: ToggleFieldProps) {
  return (
    <div
      className={`${styles.toggleField} ${spanFull ? styles.fieldSpanFull : ''}`}
      data-field={fieldKey}
    >
      <div className={styles.toggleRow}>
        <label htmlFor={id} className={styles.switchLabel}>
          <input
            id={id}
            type="checkbox"
            className={styles.switchInput}
            checked={checked}
            onChange={(e) => onChange(e.target.checked)}
          />
          <span className={styles.switchTrack} aria-hidden="true">
            <span className={styles.switchThumb} />
          </span>
          <span>{label}</span>
        </label>
        {tip ? <HelpTip label={label} text={tip} copy={copy} /> : null}
      </div>
      <FieldIssueList issues={issues} locale={locale} />
    </div>
  );
}

interface PasswordInputProps {
  id: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  hasError?: boolean;
  hasWarn?: boolean;
  copy: ConfigCopy;
}

export function PasswordInput({
  id,
  value,
  onChange,
  placeholder,
  hasError,
  hasWarn,
  copy,
}: PasswordInputProps) {
  const [visible, setVisible] = useState(false);

  return (
    <div className={styles.passwordWrap}>
      <input
        id={id}
        type={visible ? 'text' : 'password'}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholder}
        autoComplete="off"
        spellCheck={false}
        className={`${styles.input} ${styles.inputMono} ${
          hasError ? styles.inputError : hasWarn ? styles.inputWarn : ''
        }`}
      />
      <button
        type="button"
        className={styles.passwordToggle}
        aria-label={visible ? copy.controls.hideSecret : copy.controls.showSecret}
        onClick={() => setVisible((prev) => !prev)}
      >
        {visible ? <EyeOffIcon size={15} /> : <EyeIcon size={15} />}
      </button>
    </div>
  );
}

interface StringListInputProps {
  id: string;
  values: readonly string[];
  onChange: (values: string[]) => void;
  placeholder?: string;
  hasError?: boolean;
  copy: ConfigCopy;
}

export function StringListInput({
  id,
  values,
  onChange,
  placeholder,
  hasError,
  copy,
}: StringListInputProps) {
  const [draft, setDraft] = useState('');

  const addDraft = () => {
    const trimmed = draft.trim();
    if (!trimmed) {
      return;
    }
    if (!values.includes(trimmed)) {
      onChange([...values, trimmed]);
    }
    setDraft('');
  };

  const removeAt = (idx: number) => {
    onChange(values.filter((_, i) => i !== idx));
  };

  return (
    <div className={styles.listInputWrap}>
      <div className={styles.listInputRow}>
        <input
          id={id}
          type="text"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              addDraft();
            }
          }}
          placeholder={placeholder}
          spellCheck={false}
          className={`${styles.input} ${styles.inputMono} ${
            hasError ? styles.inputError : ''
          }`}
        />
        <button
          type="button"
          className={`${styles.btnSecondary} ${styles.btnSmall}`}
          onClick={addDraft}
        >
          {copy.controls.addItem}
        </button>
      </div>
      {values.length > 0 ? (
        <div className={styles.chipList}>
          {values.map((item, idx) => (
            <span key={`${item}-${idx}`} className={styles.chip}>
              <span>{item}</span>
              <button
                type="button"
                className={styles.chipRemove}
                aria-label={copy.controls.removeItemAria(item)}
                onClick={() => removeAt(idx)}
              >
                <CloseIcon size={12} />
              </button>
            </span>
          ))}
        </div>
      ) : null}
    </div>
  );
}

interface GroupMatcherListInputProps {
  id: string;
  values: readonly GroupMatcher[];
  onChange: (values: GroupMatcher[]) => void;
  placeholder?: string;
  allowDefaultChannelAdmin?: boolean;
  hasError?: boolean;
  copy: ConfigCopy;
}

export function GroupMatcherListInput({
  id,
  values,
  onChange,
  placeholder,
  allowDefaultChannelAdmin = false,
  hasError,
  copy,
}: GroupMatcherListInputProps) {
  const [draft, setDraft] = useState('');
  const [localError, setLocalError] = useState<string | null>(null);

  const hasEntry = (candidate: GroupMatcher): boolean =>
    values.some((v) => String(v) === String(candidate));

  const addDraft = () => {
    const trimmed = draft.trim();
    if (!trimmed) {
      return;
    }

    if (/^[+-]?\d+$/.test(trimmed)) {
      const num = Number(trimmed);
      if (!Number.isSafeInteger(num) || num <= 0 || num > 0xffffffff) {
        setLocalError(copy.controls.invalidPositiveInteger);
        return;
      }
      if (!hasEntry(num)) {
        onChange([...values, num]);
      }
      setDraft('');
      setLocalError(null);
      return;
    }

    if (trimmed.startsWith('@')) {
      if (!allowDefaultChannelAdmin) {
        setLocalError(copy.controls.aliasNotAllowedInServerGroups);
        return;
      }
      if (trimmed !== DEFAULT_CHANNEL_ADMIN_ALIAS) {
        setLocalError(copy.controls.invalidChannelAlias);
        return;
      }
    }

    if (!hasEntry(trimmed)) {
      onChange([...values, trimmed]);
    }
    setDraft('');
    setLocalError(null);
  };

  const toggleChannelAdminAlias = () => {
    const exists = values.includes(DEFAULT_CHANNEL_ADMIN_ALIAS);
    onChange(
      exists
        ? values.filter((v) => v !== DEFAULT_CHANNEL_ADMIN_ALIAS)
        : [...values, DEFAULT_CHANNEL_ADMIN_ALIAS],
    );
  };

  const removeAt = (idx: number) => {
    onChange(values.filter((_, i) => i !== idx));
  };

  const aliasActive =
    allowDefaultChannelAdmin && values.includes(DEFAULT_CHANNEL_ADMIN_ALIAS);

  return (
    <div className={styles.listInputWrap}>
      <div className={styles.listInputRow}>
        <input
          id={id}
          type="text"
          value={draft}
          onChange={(e) => {
            setDraft(e.target.value);
            if (localError) {
              setLocalError(null);
            }
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              addDraft();
            }
          }}
          placeholder={placeholder}
          spellCheck={false}
          className={`${styles.input} ${styles.inputMono} ${
            hasError || localError ? styles.inputError : ''
          }`}
        />
        <button
          type="button"
          className={`${styles.btnSecondary} ${styles.btnSmall}`}
          onClick={addDraft}
        >
          {copy.controls.addItem}
        </button>
      </div>
      {allowDefaultChannelAdmin ? (
        <div className={styles.mcpPillRow}>
          <button
            type="button"
            aria-pressed={aliasActive}
            className={`${styles.mcpPill} ${
              aliasActive ? styles.mcpPillActive : ''
            }`}
            onClick={toggleChannelAdminAlias}
          >
            {aliasActive ? <CheckIcon size={13} /> : <PlusIcon size={13} />}
            <span>{DEFAULT_CHANNEL_ADMIN_ALIAS}</span>
          </button>
        </div>
      ) : null}
      {localError ? (
        <div
          role="alert"
          className={`${styles.fieldIssue} ${styles.fieldIssueError}`}
        >
          <span className={styles.fieldIssueIcon}>
            <AlertCircleIcon size={13} />
          </span>
          <span>{localError}</span>
        </div>
      ) : null}
      {values.length > 0 ? (
        <div className={styles.chipList}>
          {values.map((item, idx) => (
            <span key={`${typeof item}-${item}-${idx}`} className={styles.chip}>
              <span>{String(item)}</span>
              <button
                type="button"
                className={styles.chipRemove}
                aria-label={copy.controls.removeItemAria(String(item))}
                onClick={() => removeAt(idx)}
              >
                <CloseIcon size={12} />
              </button>
            </span>
          ))}
        </div>
      ) : null}
    </div>
  );
}
