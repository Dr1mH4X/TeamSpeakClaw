import React, { useEffect, useMemo, useRef, useState } from 'react';
import type { ValidationIssue } from '../../lib/configValidation';
import styles from '../../pages/config.module.css';
import { type TomlTokenKind, tokenizeTomlLine } from './helpers';
import type { ConfigCopy, Locale } from './i18n';
import {
  AlertCircleIcon,
  AlertTriangleIcon,
  CheckIcon,
  CopyIcon,
} from './icons';

interface TomlPreviewPaneProps {
  targetPath: string;
  tomlText: string;
  issues: readonly ValidationIssue[];
  locale: Locale;
  copy: ConfigCopy;
  onJumpToIssue: (issue: ValidationIssue) => void;
}

const TOKEN_CLASS: Record<TomlTokenKind, string | undefined> = {
  header: styles.tokHeader,
  key: styles.tokKey,
  string: styles.tokString,
  number: styles.tokNumber,
  boolean: styles.tokBool,
  punct: styles.tokPunct,
  comment: styles.tokComment,
  plain: undefined,
};

export function TomlPreviewPane({
  targetPath,
  tomlText,
  issues,
  locale,
  copy,
  onJumpToIssue,
}: TomlPreviewPaneProps) {
  const [copyState, setCopyState] = useState<'idle' | 'copied' | 'failed'>('idle');
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) {
        clearTimeout(timerRef.current);
      }
    };
  }, []);

  const handleCopy = async () => {
    try {
      if (typeof navigator !== 'undefined' && navigator.clipboard) {
        await navigator.clipboard.writeText(tomlText);
      } else if (typeof document !== 'undefined') {
        const el = document.createElement('textarea');
        el.value = tomlText;
        el.setAttribute('readonly', '');
        el.style.position = 'fixed';
        el.style.opacity = '0';
        document.body.appendChild(el);
        el.select();
        document.execCommand('copy');
        document.body.removeChild(el);
      }
      setCopyState('copied');
    } catch {
      setCopyState('failed');
    }
    if (timerRef.current !== null) {
      clearTimeout(timerRef.current);
    }
    timerRef.current = setTimeout(() => {
      setCopyState('idle');
    }, 2000);
  };

  const renderedLines = useMemo(() => {
    const lines = tomlText.split('\n');
    return lines.map((line, lineIdx) => {
      const tokens = tokenizeTomlLine(line);
      return (
        <React.Fragment key={lineIdx}>
          {tokens.map((tok, tokIdx) => {
            const cls = TOKEN_CLASS[tok.kind];
            return cls ? (
              <span key={tokIdx} className={cls}>
                {tok.text}
              </span>
            ) : (
              tok.text
            );
          })}
          {lineIdx < lines.length - 1 ? '\n' : ''}
        </React.Fragment>
      );
    });
  }, [tomlText]);

  return (
    <aside className={styles.previewPane} aria-label={targetPath}>
      <div className={styles.previewHeader}>
        <span className={styles.previewPath}>{targetPath}</span>
        <button
          type="button"
          className={`${styles.btnSecondary} ${styles.btnSmall}`}
          onClick={() => {
            void handleCopy();
          }}
        >
          {copyState === 'copied' ? (
            <>
              <CheckIcon size={14} />
              <span>{copy.preview.copiedBtn}</span>
            </>
          ) : (
            <>
              <CopyIcon size={14} />
              <span>
                {copyState === 'failed'
                  ? copy.preview.copyFailed
                  : copy.preview.copyBtn}
              </span>
            </>
          )}
        </button>
      </div>

      <div className={styles.previewCodeScroll}>
        <pre className={styles.tomlPre}>
          <code>{renderedLines}</code>
        </pre>
      </div>

      {issues.length > 0 ? (
        <div className={styles.issuesBox}>
          <div className={styles.issuesBoxHeader}>
            {copy.preview.issuesHeading(issues.length)}
          </div>
          <ul className={styles.issuesList}>
            {issues.map((issue) => {
              const isError = issue.severity === 'error';
              return (
                <li key={issue.id}>
                  <button
                    type="button"
                    className={styles.issueItemBtn}
                    onClick={() => onJumpToIssue(issue)}
                  >
                    <span
                      className={
                        isError ? styles.issueIconError : styles.issueIconWarn
                      }
                    >
                      {isError ? (
                        <AlertCircleIcon size={14} />
                      ) : (
                        <AlertTriangleIcon size={14} />
                      )}
                    </span>
                    <span className={styles.issueTextWrap}>
                      <span className={styles.issueFieldCode}>{issue.field}</span>
                      <span>{issue.message[locale]}</span>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        </div>
      ) : null}
    </aside>
  );
}
