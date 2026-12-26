import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import Layout from '@theme/Layout';
import useDocusaurusContext from '@docusaurus/useDocusaurusContext';
import {
  type AclConfig,
  type SettingsConfig,
  collectMcpAclSuggestions,
  createDefaultAcl,
  createDefaultSettings,
} from '../lib/configSchema';
import {
  type ValidationIssue,
  validateAcl,
  validateSettings,
} from '../lib/configValidation';
import {
  type TomlParseError,
  parseAclToml,
  parseSettingsToml,
  serializeAclToml,
  serializeSettingsToml,
} from '../lib/tomlCodec';
import { AclForm } from '../components/configurator/AclForm';
import { ImportTomlModal } from '../components/configurator/ImportTomlModal';
import { SettingsForm } from '../components/configurator/SettingsForm';
import { TomlPreviewPane } from '../components/configurator/TomlPreviewPane';
import {
  ACL_SECTIONS,
  SETTINGS_SECTIONS,
  indexIssuesByField,
  isAclSectionId,
  isSettingsSectionId,
  resolveUiSection,
  sectionSeverityMap,
} from '../components/configurator/helpers';
import {
  type ConfigFileTab,
  getCopy,
  resolveLocale,
} from '../components/configurator/i18n';
import {
  AlertCircleIcon,
  AlertTriangleIcon,
  CloseIcon,
  DownloadIcon,
  ResetIcon,
  UploadIcon,
} from '../components/configurator/icons';
import styles from './config.module.css';

interface ResetUndoState {
  file: ConfigFileTab;
  previousSettings?: SettingsConfig;
  previousAcl?: AclConfig;
}

function triggerFileDownload(filename: string, content: string): void {
  if (typeof window === 'undefined' || typeof document === 'undefined') {
    return;
  }
  const blob = new Blob([content], { type: 'application/toml;charset=utf-8' });
  const url = window.URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  window.URL.revokeObjectURL(url);
}

function escapeAttributeValue(val: string): string {
  return val.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
}

function focusFieldElement(fieldPath: string): void {
  if (typeof document === 'undefined' || typeof window === 'undefined') {
    return;
  }
  const candidates = [fieldPath];
  const withoutTrailingIdx = fieldPath.replace(/\[\d+\]$/, '');
  if (withoutTrailingIdx !== fieldPath) {
    candidates.push(withoutTrailingIdx);
  }

  let target: HTMLElement | null = null;
  for (const candidate of candidates) {
    target = document.querySelector<HTMLElement>(
      `[data-field="${escapeAttributeValue(candidate)}"]`,
    );
    if (target) {
      break;
    }
  }
  if (!target) {
    return;
  }

  const prefersReduced =
    window.matchMedia &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  target.scrollIntoView({
    behavior: prefersReduced ? 'auto' : 'smooth',
    block: 'center',
  });

  target.classList.remove(styles.fieldHighlighted);
  void target.offsetWidth;
  target.classList.add(styles.fieldHighlighted);

  const focusable = target.querySelector<HTMLElement>(
    'input:not([type="hidden"]), select, textarea, button',
  );
  if (focusable) {
    focusable.focus({ preventScroll: true });
  }
}

export default function ConfigPage(): React.JSX.Element {
  const { i18n } = useDocusaurusContext();
  const locale = resolveLocale(i18n.currentLocale);
  const copy = useMemo(() => getCopy(locale), [locale]);

  const [activeFile, setActiveFile] = useState<ConfigFileTab>('settings');
  const [activeSection, setActiveSection] = useState<string>('bot');
  const [settings, setSettings] = useState<SettingsConfig>(() =>
    createDefaultSettings(),
  );
  const [acl, setAcl] = useState<AclConfig>(() => createDefaultAcl());
  const [importOpen, setImportOpen] = useState(false);
  const [importWarnings, setImportWarnings] = useState<string[]>([]);
  const [resetUndo, setResetUndo] = useState<ResetUndoState | null>(null);
  const [hydrated, setHydrated] = useState(false);

  const suppressSpyUntilRef = useRef(0);

  // SSR-safe URL query param hydration on mount
  useEffect(() => {
    if (typeof window === 'undefined') {
      return;
    }
    const params = new URLSearchParams(window.location.search);
    const rawFile = params.get('file');
    const rawSection = params.get('section');

    const nextFile: ConfigFileTab = rawFile === 'acl' ? 'acl' : 'settings';
    let nextSection = nextFile === 'acl' ? 'default' : 'bot';
    if (rawSection) {
      if (nextFile === 'settings' && isSettingsSectionId(rawSection)) {
        nextSection = rawSection;
      } else if (nextFile === 'acl' && isAclSectionId(rawSection)) {
        nextSection = rawSection;
      }
    }

    setActiveFile(nextFile);
    setActiveSection(nextSection);
    setHydrated(true);

    if (rawSection && nextSection === rawSection) {
      suppressSpyUntilRef.current = Date.now() + 600;
      requestAnimationFrame(() => {
        const el = document.getElementById(`section-${nextSection}`);
        el?.scrollIntoView({ behavior: 'auto', block: 'start' });
      });
    }
  }, []);

  // Sync activeFile & activeSection back to URL query string via replaceState
  useEffect(() => {
    if (!hydrated || typeof window === 'undefined') {
      return;
    }
    const url = new URL(window.location.href);
    const currentFile = url.searchParams.get('file');
    const currentSection = url.searchParams.get('section');
    if (currentFile === activeFile && currentSection === activeSection) {
      return;
    }
    url.searchParams.set('file', activeFile);
    url.searchParams.set('section', activeSection);
    window.history.replaceState(
      null,
      '',
      `${url.pathname}${url.search}${url.hash}`,
    );
  }, [hydrated, activeFile, activeSection]);

  // Lightweight section scroll spy (client-only)
  useEffect(() => {
    if (
      typeof window === 'undefined' ||
      typeof IntersectionObserver === 'undefined'
    ) {
      return;
    }
    const ids = activeFile === 'settings' ? SETTINGS_SECTIONS : ACL_SECTIONS;
    const elements = ids
      .map((id) => document.getElementById(`section-${id}`))
      .filter((el): el is HTMLElement => el !== null);
    if (elements.length === 0) {
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        if (Date.now() < suppressSpyUntilRef.current) {
          return;
        }
        const visible = entries
          .filter((entry) => entry.isIntersecting)
          .sort(
            (a, b) => a.boundingClientRect.top - b.boundingClientRect.top,
          );
        if (visible.length > 0) {
          const sectionId = visible[0].target.id.replace(/^section-/, '');
          setActiveSection(sectionId);
        }
      },
      {
        rootMargin: '-120px 0px -65% 0px',
        threshold: 0,
      },
    );

    for (const el of elements) {
      observer.observe(el);
    }
    return () => observer.disconnect();
  }, [activeFile]);

  const settingsIssues = useMemo(
    () => validateSettings(settings, acl),
    [settings, acl],
  );
  const aclIssues = useMemo(() => validateAcl(acl), [acl]);
  const activeIssues = activeFile === 'settings' ? settingsIssues : aclIssues;

  const activeIssuesByField = useMemo(
    () => indexIssuesByField(activeIssues),
    [activeIssues],
  );
  const activeSectionSeverities = useMemo(
    () => sectionSeverityMap(activeIssues),
    [activeIssues],
  );

  const settingsTabSeverity = useMemo(() => {
    if (settingsIssues.some((i) => i.severity === 'error')) {
      return 'error';
    }
    if (settingsIssues.length > 0) {
      return 'warning';
    }
    return null;
  }, [settingsIssues]);

  const aclTabSeverity = useMemo(() => {
    if (aclIssues.some((i) => i.severity === 'error')) {
      return 'error';
    }
    if (aclIssues.length > 0) {
      return 'warning';
    }
    return null;
  }, [aclIssues]);

  const errorCount = useMemo(
    () => activeIssues.filter((i) => i.severity === 'error').length,
    [activeIssues],
  );
  const warningCount = activeIssues.length - errorCount;

  const activeToml = useMemo(
    () =>
      activeFile === 'settings'
        ? serializeSettingsToml(settings)
        : serializeAclToml(acl),
    [activeFile, settings, acl],
  );

  const mcpSuggestions = useMemo(
    () => collectMcpAclSuggestions(settings.mcp_servers),
    [settings.mcp_servers],
  );

  const aclRoleNames = useMemo(
    () =>
      Array.from(
        new Set(
          acl.roles
            .map((role) => role.name.trim())
            .filter(
              (name) =>
                name.length > 0 &&
                name.toLowerCase() !== 'admin' &&
                name.toLowerCase() !== 'default',
            ),
        ),
      ),
    [acl.roles],
  );

  const switchFile = useCallback((nextFile: ConfigFileTab) => {
    setActiveFile(nextFile);
    setActiveSection(nextFile === 'settings' ? 'bot' : 'default');
    setImportWarnings([]);
    suppressSpyUntilRef.current = Date.now() + 400;
    if (typeof window !== 'undefined') {
      window.scrollTo({ top: 0, behavior: 'auto' });
    }
  }, []);

  const handleSelectSection = useCallback((sectionId: string) => {
    setActiveSection(sectionId);
    suppressSpyUntilRef.current = Date.now() + 600;
    if (typeof document !== 'undefined' && typeof window !== 'undefined') {
      const el = document.getElementById(`section-${sectionId}`);
      if (el) {
        const prefersReduced =
          window.matchMedia &&
          window.matchMedia('(prefers-reduced-motion: reduce)').matches;
        el.scrollIntoView({
          behavior: prefersReduced ? 'auto' : 'smooth',
          block: 'start',
        });
      }
    }
  }, []);

  const handleJumpToIssue = useCallback(
    (issue: ValidationIssue) => {
      const targetSection = resolveUiSection(issue);
      const needsFileSwitch = issue.file !== activeFile;
      suppressSpyUntilRef.current = Date.now() + 700;
      if (needsFileSwitch) {
        setActiveFile(issue.file);
      }
      setActiveSection(targetSection);

      if (typeof window !== 'undefined') {
        requestAnimationFrame(() => {
          if (needsFileSwitch) {
            requestAnimationFrame(() => focusFieldElement(issue.field));
          } else {
            focusFieldElement(issue.field);
          }
        });
      }
    },
    [activeFile],
  );

  const handleImportSubmit = useCallback(
    (source: string): TomlParseError | null => {
      if (activeFile === 'settings') {
        const result = parseSettingsToml(source);
        if (!result.ok) {
          return result.error;
        }
        setSettings(result.value);
        setImportWarnings(result.warnings);
        setResetUndo(null);
        return null;
      }
      const result = parseAclToml(source);
      if (!result.ok) {
        return result.error;
      }
      setAcl(result.value);
      setImportWarnings(result.warnings);
      setResetUndo(null);
      return null;
    },
    [activeFile],
  );

  const handleReset = useCallback(() => {
    setImportWarnings([]);
    if (activeFile === 'settings') {
      setResetUndo({ file: 'settings', previousSettings: settings });
      setSettings(createDefaultSettings());
    } else {
      setResetUndo({ file: 'acl', previousAcl: acl });
      setAcl(createDefaultAcl());
    }
  }, [activeFile, settings, acl]);

  const handleUndoReset = useCallback(() => {
    if (!resetUndo) {
      return;
    }
    if (resetUndo.file === 'settings' && resetUndo.previousSettings) {
      setSettings(resetUndo.previousSettings);
      setActiveFile('settings');
    } else if (resetUndo.file === 'acl' && resetUndo.previousAcl) {
      setAcl(resetUndo.previousAcl);
      setActiveFile('acl');
    }
    setResetUndo(null);
  }, [resetUndo]);

  const activeFilename =
    activeFile === 'settings' ? 'settings.toml' : 'acl.toml';
  const activeTargetPath = `config/${activeFilename}`;

  const issuePillLabel = useMemo(() => {
    const parts: string[] = [];
    if (errorCount > 0) {
      parts.push(copy.toolbar.errorsCount(errorCount));
    }
    if (warningCount > 0) {
      parts.push(copy.toolbar.warningsCount(warningCount));
    }
    return parts.join(', ');
  }, [errorCount, warningCount, copy.toolbar]);

  const navItems =
    activeFile === 'settings'
      ? SETTINGS_SECTIONS.map((id) => ({
          id,
          label: copy.nav.settings[id],
        }))
      : ACL_SECTIONS.map((id) => ({
          id,
          label: copy.nav.acl[id],
        }));

  return (
    <Layout title={copy.pageTitle} description={copy.pageDescription}>
      <div className={styles.workbench}>
        {/* Sticky Workbench Toolbar */}
        <div className={styles.toolbar}>
          <div className={styles.toolbarInner}>
            <div
              role="tablist"
              aria-label={copy.toolbar.fileSwitcherAria}
              className={styles.fileTabs}
            >
              <button
                type="button"
                role="tab"
                aria-selected={activeFile === 'settings'}
                className={`${styles.fileTab} ${
                  activeFile === 'settings' ? styles.fileTabActive : ''
                }`}
                onClick={() => switchFile('settings')}
              >
                <span>settings.toml</span>
                {settingsTabSeverity ? (
                  <span
                    className={`${styles.tabDot} ${
                      settingsTabSeverity === 'error'
                        ? styles.tabDotError
                        : styles.tabDotWarn
                    }`}
                    aria-hidden="true"
                  />
                ) : null}
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeFile === 'acl'}
                className={`${styles.fileTab} ${
                  activeFile === 'acl' ? styles.fileTabActive : ''
                }`}
                onClick={() => switchFile('acl')}
              >
                <span>acl.toml</span>
                {aclTabSeverity ? (
                  <span
                    className={`${styles.tabDot} ${
                      aclTabSeverity === 'error'
                        ? styles.tabDotError
                        : styles.tabDotWarn
                    }`}
                    aria-hidden="true"
                  />
                ) : null}
              </button>
            </div>

            <div className={styles.toolbarActions}>
              {activeIssues.length > 0 ? (
                <button
                  type="button"
                  aria-label={copy.toolbar.issuesJumpAria}
                  className={`${styles.btnIssue} ${
                    errorCount > 0 ? styles.btnIssueError : ''
                  }`}
                  onClick={() => handleJumpToIssue(activeIssues[0])}
                >
                  {errorCount > 0 ? (
                    <AlertCircleIcon size={15} />
                  ) : (
                    <AlertTriangleIcon size={15} />
                  )}
                  <span>{issuePillLabel}</span>
                </button>
              ) : null}

              <button
                type="button"
                className={styles.btnSecondary}
                onClick={() => setImportOpen(true)}
              >
                <UploadIcon size={15} />
                <span>{copy.toolbar.importBtn}</span>
              </button>

              <button
                type="button"
                className={styles.btnGhost}
                onClick={handleReset}
              >
                <ResetIcon size={15} />
                <span>{copy.toolbar.resetBtn}</span>
              </button>

              <button
                type="button"
                className={styles.btnPrimary}
                onClick={() => triggerFileDownload(activeFilename, activeToml)}
              >
                <DownloadIcon size={15} />
                <span>
                  {activeFile === 'settings'
                    ? copy.toolbar.downloadSettings
                    : copy.toolbar.downloadAcl}
                </span>
              </button>
            </div>
          </div>
        </div>

        {/* Inline Reset Undo Banner */}
        {resetUndo ? (
          <div className={styles.noticeStrip} role="status">
            <div className={styles.noticeInner}>
              <span className={styles.noticeTitle}>
                {copy.toolbar.resetNotice(
                  resetUndo.file === 'settings' ? 'settings.toml' : 'acl.toml',
                )}
              </span>
              <div className={styles.noticeActions}>
                <button
                  type="button"
                  className={`${styles.btnSecondary} ${styles.btnSmall}`}
                  onClick={handleUndoReset}
                >
                  {copy.toolbar.undoBtn}
                </button>
                <button
                  type="button"
                  className={styles.iconBtn}
                  aria-label={copy.toolbar.dismissBtn}
                  onClick={() => setResetUndo(null)}
                >
                  <CloseIcon size={14} />
                </button>
              </div>
            </div>
          </div>
        ) : null}

        {/* Inline Import Warnings Banner */}
        {importWarnings.length > 0 ? (
          <div
            className={`${styles.noticeStrip} ${styles.noticeStripWarn}`}
            role="status"
          >
            <div className={styles.noticeInner}>
              <div className={styles.noticeBody}>
                <span className={styles.noticeTitle}>
                  <AlertTriangleIcon size={15} />
                  <span>
                    {copy.toolbar.importWarningsTitle(importWarnings.length)}
                  </span>
                </span>
                <ul className={styles.noticeWarnList}>
                  {importWarnings.map((warn, idx) => (
                    <li key={idx}>{warn}</li>
                  ))}
                </ul>
              </div>
              <button
                type="button"
                className={styles.iconBtn}
                aria-label={copy.toolbar.dismissBtn}
                onClick={() => setImportWarnings([])}
              >
                <CloseIcon size={14} />
              </button>
            </div>
          </div>
        ) : null}

        {/* 3-Column Responsive Workbench Grid */}
        <div className={styles.grid}>
          {/* Left Section Nav */}
          <nav
            className={styles.sectionNav}
            aria-label={copy.nav.ariaLabel}
          >
            <ul className={styles.navList}>
              {navItems.map((item) => {
                const sev = activeSectionSeverities.get(item.id);
                const isActive = activeSection === item.id;
                return (
                  <li key={item.id}>
                    <button
                      type="button"
                      aria-current={isActive ? 'location' : undefined}
                      className={`${styles.navBtn} ${
                        isActive ? styles.navBtnActive : ''
                      }`}
                      onClick={() => handleSelectSection(item.id)}
                    >
                      <span>{item.label}</span>
                      {sev ? (
                        <span
                          className={`${styles.tabDot} ${
                            sev === 'error'
                              ? styles.tabDotError
                              : styles.tabDotWarn
                          }`}
                          aria-hidden="true"
                        />
                      ) : null}
                    </button>
                  </li>
                );
              })}
            </ul>
          </nav>

          {/* Center Form Pane */}
          <main>
            {activeFile === 'settings' ? (
              <SettingsForm
                config={settings}
                onChange={(next) => {
                  setSettings(next);
                  if (resetUndo?.file === 'settings') {
                    setResetUndo(null);
                  }
                }}
                aclRoleNames={aclRoleNames}
                issues={settingsIssues}
                issuesByField={activeIssuesByField}
                locale={locale}
                copy={copy}
              />
            ) : (
              <AclForm
                config={acl}
                onChange={(next) => {
                  setAcl(next);
                  if (resetUndo?.file === 'acl') {
                    setResetUndo(null);
                  }
                }}
                mcpSuggestions={mcpSuggestions}
                issues={aclIssues}
                issuesByField={activeIssuesByField}
                locale={locale}
                copy={copy}
              />
            )}
          </main>

          {/* Right Sticky TOML Preview Pane */}
          <TomlPreviewPane
            targetPath={activeTargetPath}
            tomlText={activeToml}
            issues={activeIssues}
            locale={locale}
            copy={copy}
            onJumpToIssue={handleJumpToIssue}
          />
        </div>

        {/* Single-Level Import TOML Dialog */}
        <ImportTomlModal
          open={importOpen}
          filename={activeFilename}
          copy={copy}
          onClose={() => setImportOpen(false)}
          onSubmit={handleImportSubmit}
        />
      </div>
    </Layout>
  );
}
