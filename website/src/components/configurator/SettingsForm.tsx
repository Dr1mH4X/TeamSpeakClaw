import React, { useId } from 'react';
import {
  DEFAULT_TRUSTED_ROLE,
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
  createDefaultImConnector,
  createDefaultMcpServer,
  deriveCloudMcpName,
  isValidMcpServerName,
} from '../../lib/configSchema';
import type { ValidationIssue } from '../../lib/configValidation';
import styles from '../../pages/config.module.css';
import {
  Field,
  PasswordInput,
  StringListInput,
  ToggleField,
} from './FieldControls';
import { hasIssueWithPrefix, nextUniqueConnectorId } from './helpers';
import type { ConfigCopy, Locale } from './i18n';
import { PlusIcon, TrashIcon } from './icons';

interface SettingsFormProps {
  config: SettingsConfig;
  onChange: (next: SettingsConfig) => void;
  aclRoleNames: readonly string[];
  issues: readonly ValidationIssue[];
  issuesByField: Map<string, ValidationIssue[]>;
  locale: Locale;
  copy: ConfigCopy;
}

function fieldSeverity(
  issuesByField: Map<string, ValidationIssue[]>,
  fieldKey: string,
): { hasError: boolean; hasWarn: boolean; items: ValidationIssue[] | undefined } {
  const items = issuesByField.get(fieldKey);
  if (!items || items.length === 0) {
    return { hasError: false, hasWarn: false, items: undefined };
  }
  const hasError = items.some((i) => i.severity === 'error');
  const hasWarn = !hasError && items.some((i) => i.severity === 'warning');
  return { hasError, hasWarn, items };
}

function parseIntInput(raw: string): number {
  const trimmed = raw.trim();
  if (!trimmed) {
    return Number.NaN;
  }
  return Number.parseInt(trimmed, 10);
}

export function SettingsForm({
  config,
  onChange,
  aclRoleNames,
  issues,
  issuesByField,
  locale,
  copy,
}: SettingsFormProps) {
  const trustedRoleListId = useId();
  const roleOptions = [
    DEFAULT_TRUSTED_ROLE,
    ...aclRoleNames.filter((name) => name !== DEFAULT_TRUSTED_ROLE),
  ];
  const inputClass = (fieldKey: string, mono = false) => {
    const { hasError, hasWarn } = fieldSeverity(issuesByField, fieldKey);
    return `${styles.input} ${mono ? styles.inputMono : ''} ${
      hasError ? styles.inputError : hasWarn ? styles.inputWarn : ''
    }`;
  };

  const selectClass = (fieldKey: string) => {
    const { hasError, hasWarn } = fieldSeverity(issuesByField, fieldKey);
    return `${styles.select} ${
      hasError ? styles.inputError : hasWarn ? styles.inputWarn : ''
    }`;
  };

  const addImConnector = (platform: ImPlatform) => {
    const base = createDefaultImConnector(platform);
    base.id = nextUniqueConnectorId(config.im_connectors, platform);
    onChange({
      ...config,
      im_connectors: [...config.im_connectors, base],
    });
  };

  const updateImConnector = (idx: number, patch: Partial<ImConnectorConfig>) => {
    onChange({
      ...config,
      im_connectors: config.im_connectors.map((c, i) =>
        i === idx ? { ...c, ...patch } : c,
      ),
    });
  };

  const removeImConnector = (idx: number) => {
    onChange({
      ...config,
      im_connectors: config.im_connectors.filter((_, i) => i !== idx),
    });
  };

  const addMcpServer = (kind: 'local' | 'cloud') => {
    onChange({
      ...config,
      mcp_servers: [...config.mcp_servers, createDefaultMcpServer(kind)],
    });
  };

  const updateMcpServer = (idx: number, nextServer: McpServerConfig) => {
    onChange({
      ...config,
      mcp_servers: config.mcp_servers.map((s, i) => (i === idx ? nextServer : s)),
    });
  };

  const removeMcpServer = (idx: number) => {
    onChange({
      ...config,
      mcp_servers: config.mcp_servers.filter((_, i) => i !== idx),
    });
  };

  const showSttDetails =
    config.headless.stt.enabled ||
    hasIssueWithPrefix(issues, 'headless.stt.provider') ||
    hasIssueWithPrefix(issues, 'headless.stt.base_url') ||
    hasIssueWithPrefix(issues, 'headless.stt.model');

  const showWakewordDetails =
    config.headless.wakeword.enabled ||
    hasIssueWithPrefix(issues, 'headless.wakeword.model') ||
    hasIssueWithPrefix(issues, 'headless.wakeword.window_secs');

  const showTtsDetails =
    config.headless.tts.enabled || hasIssueWithPrefix(issues, 'headless.tts');

  const showReplayDetails =
    config.voice_replay.enabled || hasIssueWithPrefix(issues, 'voice_replay');

  const showMusicDetails =
    config.music_backend.enabled || hasIssueWithPrefix(issues, 'music_backend');

  return (
    <div className={styles.formPane}>
      {/* 1. Bot */}
      <section id="section-bot" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.bot.heading}</h2>
        </div>
        <div className={styles.fieldGrid}>
          <Field
            id="bot-nickname"
            fieldKey="bot.nickname"
            label={copy.bot.nickname}
            tip={copy.bot.nicknameTip}
            issues={issuesByField.get('bot.nickname')}
            locale={locale}
            copy={copy}
          >
            <input
              id="bot-nickname"
              type="text"
              value={config.bot.nickname}
              onChange={(e) =>
                onChange({
                  ...config,
                  bot: { ...config.bot, nickname: e.target.value },
                })
              }
              placeholder="TSClaw"
              className={inputClass('bot.nickname')}
            />
          </Field>

          <Field
            id="bot-reply-mode"
            fieldKey="bot.default_reply_mode"
            label={copy.bot.defaultReplyMode}
            tip={copy.bot.defaultReplyModeTip}
            issues={issuesByField.get('bot.default_reply_mode')}
            locale={locale}
            copy={copy}
          >
            <select
              id="bot-reply-mode"
              value={config.bot.default_reply_mode}
              onChange={(e) =>
                onChange({
                  ...config,
                  bot: {
                    ...config.bot,
                    default_reply_mode: e.target.value as ReplyMode,
                  },
                })
              }
              className={selectClass('bot.default_reply_mode')}
            >
              {REPLY_MODES.map((mode) => (
                <option key={mode} value={mode}>
                  {copy.bot.replyModes[mode]}
                </option>
              ))}
            </select>
          </Field>

          <Field
            id="bot-trigger-prefixes"
            fieldKey="bot.trigger_prefixes"
            label={copy.bot.triggerPrefixes}
            tip={copy.bot.triggerPrefixesTip}
            issues={issuesByField.get('bot.trigger_prefixes')}
            locale={locale}
            copy={copy}
            spanFull
          >
            <StringListInput
              id="bot-trigger-prefixes"
              values={config.bot.trigger_prefixes}
              onChange={(values) =>
                onChange({
                  ...config,
                  bot: { ...config.bot, trigger_prefixes: values },
                })
              }
              placeholder={copy.bot.triggerPrefixesPlaceholder}
              hasError={fieldSeverity(issuesByField, 'bot.trigger_prefixes').hasError}
              copy={copy}
            />
          </Field>

          <ToggleField
            id="bot-respond-private"
            fieldKey="bot.respond_to_private"
            label={copy.bot.respondToPrivate}
            tip={copy.bot.respondToPrivateTip}
            checked={config.bot.respond_to_private}
            onChange={(checked) =>
              onChange({
                ...config,
                bot: { ...config.bot, respond_to_private: checked },
              })
            }
            issues={issuesByField.get('bot.respond_to_private')}
            locale={locale}
            copy={copy}
            spanFull
          />
        </div>
      </section>

      {/* 2. LLM */}
      <section id="section-llm" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.llm.heading}</h2>
        </div>
        <div className={styles.fieldGrid}>
          <Field
            id="llm-base-url"
            fieldKey="llm.base_url"
            label={copy.llm.baseUrl}
            tip={copy.llm.baseUrlTip}
            issues={issuesByField.get('llm.base_url')}
            locale={locale}
            copy={copy}
            spanFull
          >
            <input
              id="llm-base-url"
              type="url"
              value={config.llm.base_url}
              onChange={(e) =>
                onChange({
                  ...config,
                  llm: { ...config.llm, base_url: e.target.value },
                })
              }
              placeholder="https://api.openai.com/v1"
              spellCheck={false}
              className={inputClass('llm.base_url', true)}
            />
          </Field>

          <Field
            id="llm-api-key"
            fieldKey="llm.api_key"
            label={copy.llm.apiKey}
            tip={copy.llm.apiKeyTip}
            issues={issuesByField.get('llm.api_key')}
            locale={locale}
            copy={copy}
          >
            <PasswordInput
              id="llm-api-key"
              value={config.llm.api_key}
              onChange={(val) =>
                onChange({
                  ...config,
                  llm: { ...config.llm, api_key: val },
                })
              }
              placeholder={copy.llm.apiKeyPlaceholder}
              hasError={fieldSeverity(issuesByField, 'llm.api_key').hasError}
              copy={copy}
            />
          </Field>

          <Field
            id="llm-model"
            fieldKey="llm.model"
            label={copy.llm.model}
            tip={copy.llm.modelTip}
            issues={issuesByField.get('llm.model')}
            locale={locale}
            copy={copy}
          >
            <input
              id="llm-model"
              type="text"
              value={config.llm.model}
              onChange={(e) =>
                onChange({
                  ...config,
                  llm: { ...config.llm, model: e.target.value },
                })
              }
              placeholder="gpt-4o"
              spellCheck={false}
              className={inputClass('llm.model', true)}
            />
          </Field>

          <Field
            id="llm-max-context"
            fieldKey="llm.max_context_turns"
            label={copy.llm.maxContextTurns}
            tip={copy.llm.maxContextTurnsTip}
            issues={issuesByField.get('llm.max_context_turns')}
            locale={locale}
            copy={copy}
          >
            <input
              id="llm-max-context"
              type="number"
              min={0}
              step={1}
              value={
                Number.isFinite(config.llm.max_context_turns)
                  ? config.llm.max_context_turns
                  : ''
              }
              onChange={(e) =>
                onChange({
                  ...config,
                  llm: {
                    ...config.llm,
                    max_context_turns: parseIntInput(e.target.value),
                  },
                })
              }
              className={inputClass('llm.max_context_turns', true)}
            />
          </Field>

          <ToggleField
            id="llm-omni-model"
            fieldKey="llm.omni_model"
            label={copy.llm.omniModel}
            tip={copy.llm.omniModelTip}
            checked={config.llm.omni_model}
            onChange={(checked) =>
              onChange({
                ...config,
                llm: { ...config.llm, omni_model: checked },
              })
            }
            issues={issuesByField.get('llm.omni_model')}
            locale={locale}
            copy={copy}
          />
        </div>
      </section>

      {/* 3. TeamSpeak ([headless]) */}
      <section id="section-headless" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.headless.heading}</h2>
        </div>
        <div className={styles.fieldGrid}>
          <Field
            id="ts-server-address"
            fieldKey="headless.server_address"
            label={copy.headless.serverAddress}
            tip={copy.headless.serverAddressTip}
            issues={issuesByField.get('headless.server_address')}
            locale={locale}
            copy={copy}
          >
            <input
              id="ts-server-address"
              type="text"
              value={config.headless.server_address}
              onChange={(e) =>
                onChange({
                  ...config,
                  headless: { ...config.headless, server_address: e.target.value },
                })
              }
              placeholder="127.0.0.1"
              spellCheck={false}
              className={inputClass('headless.server_address', true)}
            />
          </Field>

          <Field
            id="ts-server-port"
            fieldKey="headless.server_port"
            label={copy.headless.serverPort}
            tip={copy.headless.serverPortTip}
            issues={issuesByField.get('headless.server_port')}
            locale={locale}
            copy={copy}
          >
            <input
              id="ts-server-port"
              type="number"
              min={1}
              max={65535}
              step={1}
              value={
                Number.isFinite(config.headless.server_port)
                  ? config.headless.server_port
                  : ''
              }
              onChange={(e) =>
                onChange({
                  ...config,
                  headless: {
                    ...config.headless,
                    server_port: parseIntInput(e.target.value),
                  },
                })
              }
              className={inputClass('headless.server_port', true)}
            />
          </Field>

          <Field
            id="ts-server-password"
            fieldKey="headless.server_password"
            label={copy.headless.serverPassword}
            tip={copy.headless.serverPasswordTip}
            issues={issuesByField.get('headless.server_password')}
            locale={locale}
            copy={copy}
          >
            <PasswordInput
              id="ts-server-password"
              value={config.headless.server_password}
              onChange={(val) =>
                onChange({
                  ...config,
                  headless: { ...config.headless, server_password: val },
                })
              }
              copy={copy}
            />
          </Field>

          <Field
            id="ts-channel-password"
            fieldKey="headless.channel_password"
            label={copy.headless.channelPassword}
            tip={copy.headless.channelPasswordTip}
            issues={issuesByField.get('headless.channel_password')}
            locale={locale}
            copy={copy}
          >
            <PasswordInput
              id="ts-channel-password"
              value={config.headless.channel_password}
              onChange={(val) =>
                onChange({
                  ...config,
                  headless: { ...config.headless, channel_password: val },
                })
              }
              copy={copy}
            />
          </Field>

          <Field
            id="ts-channel-id"
            fieldKey="headless.channel_id"
            label={copy.headless.channelId}
            tip={copy.headless.channelIdTip}
            issues={issuesByField.get('headless.channel_id')}
            locale={locale}
            copy={copy}
          >
            <input
              id="ts-channel-id"
              type="text"
              value={config.headless.channel_id}
              onChange={(e) =>
                onChange({
                  ...config,
                  headless: { ...config.headless, channel_id: e.target.value },
                })
              }
              placeholder={copy.headless.channelIdPlaceholder}
              spellCheck={false}
              className={inputClass('headless.channel_id')}
            />
          </Field>
        </div>
      </section>

      {/* 4. Voice & Wakeword (STT, Wakeword, TTS, Voice Replay with progressive disclosure) */}
      <section id="section-voice" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.voice.heading}</h2>
        </div>

        {/* STT */}
        <div className={styles.subSection}>
          <div className={styles.subSectionHeader}>
            <h3 className={styles.subSectionTitle}>{copy.voice.sttTitle}</h3>
          </div>
          <div className={styles.fieldGrid}>
            <ToggleField
              id="stt-enabled"
              fieldKey="headless.stt.enabled"
              label={copy.voice.sttEnabled}
              tip={copy.voice.sttEnabledTip}
              checked={config.headless.stt.enabled}
              onChange={(checked) =>
                onChange({
                  ...config,
                  headless: {
                    ...config.headless,
                    stt: { ...config.headless.stt, enabled: checked },
                  },
                })
              }
              issues={issuesByField.get('headless.stt.enabled')}
              locale={locale}
              copy={copy}
              spanFull
            />

            {showSttDetails ? (
              <>
                <Field
                  id="stt-base-url"
                  fieldKey="headless.stt.base_url"
                  label={copy.voice.sttBaseUrl}
                  tip={copy.voice.sttBaseUrlTip}
                  issues={issuesByField.get('headless.stt.base_url')}
                  locale={locale}
                  copy={copy}
                  spanFull
                >
                  <input
                    id="stt-base-url"
                    type="url"
                    value={config.headless.stt.base_url}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          stt: { ...config.headless.stt, base_url: e.target.value },
                        },
                      })
                    }
                    placeholder="http://stt-api:9000/inference"
                    spellCheck={false}
                    className={inputClass('headless.stt.base_url', true)}
                  />
                </Field>

                <Field
                  id="stt-provider"
                  fieldKey="headless.stt.provider"
                  label={copy.voice.sttProvider}
                  tip={copy.voice.sttProviderTip}
                  issues={issuesByField.get('headless.stt.provider')}
                  locale={locale}
                  copy={copy}
                >
                  <input
                    id="stt-provider"
                    type="text"
                    value={config.headless.stt.provider}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          stt: { ...config.headless.stt, provider: e.target.value },
                        },
                      })
                    }
                    placeholder="openai-compatibility"
                    spellCheck={false}
                    className={inputClass('headless.stt.provider', true)}
                  />
                </Field>

                <Field
                  id="stt-api-key"
                  fieldKey="headless.stt.api_key"
                  label={copy.voice.sttApiKey}
                  tip={copy.voice.sttApiKeyTip}
                  issues={issuesByField.get('headless.stt.api_key')}
                  locale={locale}
                  copy={copy}
                >
                  <PasswordInput
                    id="stt-api-key"
                    value={config.headless.stt.api_key}
                    onChange={(val) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          stt: { ...config.headless.stt, api_key: val },
                        },
                      })
                    }
                    copy={copy}
                  />
                </Field>

                <Field
                  id="stt-model"
                  fieldKey="headless.stt.model"
                  label={copy.voice.sttModel}
                  tip={copy.voice.sttModelTip}
                  issues={issuesByField.get('headless.stt.model')}
                  locale={locale}
                  copy={copy}
                >
                  <input
                    id="stt-model"
                    type="text"
                    value={config.headless.stt.model}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          stt: { ...config.headless.stt, model: e.target.value },
                        },
                      })
                    }
                    placeholder="ggml-large-v3-turbo"
                    spellCheck={false}
                    className={inputClass('headless.stt.model', true)}
                  />
                </Field>

                <Field
                  id="stt-language"
                  fieldKey="headless.stt.language"
                  label={copy.voice.sttLanguage}
                  tip={copy.voice.sttLanguageTip}
                  issues={issuesByField.get('headless.stt.language')}
                  locale={locale}
                  copy={copy}
                >
                  <input
                    id="stt-language"
                    type="text"
                    value={config.headless.stt.language}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          stt: { ...config.headless.stt, language: e.target.value },
                        },
                      })
                    }
                    placeholder="zh"
                    spellCheck={false}
                    className={inputClass('headless.stt.language', true)}
                  />
                </Field>
              </>
            ) : null}
          </div>
        </div>

        {/* Wakeword */}
        <div className={styles.subSection}>
          <div className={styles.subSectionHeader}>
            <h3 className={styles.subSectionTitle}>{copy.voice.wakewordTitle}</h3>
          </div>
          <div className={styles.fieldGrid}>
            <ToggleField
              id="wakeword-enabled"
              fieldKey="headless.wakeword.enabled"
              label={copy.voice.wakewordEnabled}
              tip={copy.voice.wakewordEnabledTip}
              checked={config.headless.wakeword.enabled}
              onChange={(checked) =>
                onChange({
                  ...config,
                  headless: {
                    ...config.headless,
                    wakeword: { ...config.headless.wakeword, enabled: checked },
                  },
                })
              }
              issues={issuesByField.get('headless.wakeword.enabled')}
              locale={locale}
              copy={copy}
              spanFull
            />

            {showWakewordDetails ? (
              <>
                <Field
                  id="wakeword-model"
                  fieldKey="headless.wakeword.model"
                  label={copy.voice.wakewordModel}
                  tip={copy.voice.wakewordModelTip}
                  issues={issuesByField.get('headless.wakeword.model')}
                  locale={locale}
                  copy={copy}
                >
                  <input
                    id="wakeword-model"
                    type="text"
                    value={config.headless.wakeword.model}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          wakeword: {
                            ...config.headless.wakeword,
                            model: e.target.value,
                          },
                        },
                      })
                    }
                    placeholder="wakeword.onnx"
                    spellCheck={false}
                    className={inputClass('headless.wakeword.model', true)}
                  />
                </Field>

                <Field
                  id="wakeword-window"
                  fieldKey="headless.wakeword.window_secs"
                  label={copy.voice.wakewordWindow}
                  tip={copy.voice.wakewordWindowTip}
                  issues={issuesByField.get('headless.wakeword.window_secs')}
                  locale={locale}
                  copy={copy}
                >
                  <input
                    id="wakeword-window"
                    type="number"
                    min={1}
                    max={300}
                    step={1}
                    value={
                      Number.isFinite(config.headless.wakeword.window_secs)
                        ? config.headless.wakeword.window_secs
                        : ''
                    }
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          wakeword: {
                            ...config.headless.wakeword,
                            window_secs: parseIntInput(e.target.value),
                          },
                        },
                      })
                    }
                    className={inputClass('headless.wakeword.window_secs', true)}
                  />
                </Field>
              </>
            ) : null}
          </div>
        </div>

        {/* TTS */}
        <div className={styles.subSection}>
          <div className={styles.subSectionHeader}>
            <h3 className={styles.subSectionTitle}>{copy.voice.ttsTitle}</h3>
          </div>
          <div className={styles.fieldGrid}>
            <ToggleField
              id="tts-enabled"
              fieldKey="headless.tts.enabled"
              label={copy.voice.ttsEnabled}
              tip={copy.voice.ttsEnabledTip}
              checked={config.headless.tts.enabled}
              onChange={(checked) =>
                onChange({
                  ...config,
                  headless: {
                    ...config.headless,
                    tts: { ...config.headless.tts, enabled: checked },
                  },
                })
              }
              issues={issuesByField.get('headless.tts.enabled')}
              locale={locale}
              copy={copy}
              spanFull
            />

            {showTtsDetails ? (
              <>
                <Field
                  id="tts-provider"
                  fieldKey="headless.tts.provider"
                  label={copy.voice.ttsProvider}
                  tip={copy.voice.ttsProviderTip}
                  issues={issuesByField.get('headless.tts.provider')}
                  locale={locale}
                  copy={copy}
                >
                  <select
                    id="tts-provider"
                    value={config.headless.tts.provider}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          tts: {
                            ...config.headless.tts,
                            provider: e.target.value as TtsProvider,
                          },
                        },
                      })
                    }
                    className={selectClass('headless.tts.provider')}
                  >
                    {TTS_PROVIDERS.map((provider) => (
                      <option key={provider} value={provider}>
                        {copy.voice.ttsProviders[provider]}
                      </option>
                    ))}
                  </select>
                </Field>

                <Field
                  id="tts-api-key"
                  fieldKey="headless.tts.api_key"
                  label={copy.voice.ttsApiKey}
                  tip={copy.voice.ttsApiKeyTip}
                  issues={issuesByField.get('headless.tts.api_key')}
                  locale={locale}
                  copy={copy}
                >
                  <PasswordInput
                    id="tts-api-key"
                    value={config.headless.tts.api_key}
                    onChange={(val) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          tts: { ...config.headless.tts, api_key: val },
                        },
                      })
                    }
                    copy={copy}
                  />
                </Field>

                <Field
                  id="tts-base-url"
                  fieldKey="headless.tts.base_url"
                  label={copy.voice.ttsBaseUrl}
                  tip={copy.voice.ttsBaseUrlTip}
                  issues={issuesByField.get('headless.tts.base_url')}
                  locale={locale}
                  copy={copy}
                  spanFull
                >
                  <input
                    id="tts-base-url"
                    type="url"
                    value={config.headless.tts.base_url}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          tts: { ...config.headless.tts, base_url: e.target.value },
                        },
                      })
                    }
                    placeholder={
                      config.headless.tts.provider === 'mimo'
                        ? 'https://api.xiaomimimo.com/v1'
                        : 'https://api.openai.com/v1'
                    }
                    spellCheck={false}
                    className={inputClass('headless.tts.base_url', true)}
                  />
                </Field>

                <Field
                  id="tts-model"
                  fieldKey="headless.tts.model"
                  label={copy.voice.ttsModel}
                  tip={copy.voice.ttsModelTip}
                  issues={issuesByField.get('headless.tts.model')}
                  locale={locale}
                  copy={copy}
                >
                  <input
                    id="tts-model"
                    type="text"
                    value={config.headless.tts.model}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          tts: { ...config.headless.tts, model: e.target.value },
                        },
                      })
                    }
                    placeholder={
                      config.headless.tts.provider === 'mimo'
                        ? 'mimo-v2.5-tts'
                        : 'gpt-4o-mini-tts'
                    }
                    spellCheck={false}
                    className={inputClass('headless.tts.model', true)}
                  />
                </Field>

                <Field
                  id="tts-voice"
                  fieldKey="headless.tts.voice"
                  label={copy.voice.ttsVoice}
                  tip={copy.voice.ttsVoiceTip}
                  issues={issuesByField.get('headless.tts.voice')}
                  locale={locale}
                  copy={copy}
                >
                  <input
                    id="tts-voice"
                    type="text"
                    value={config.headless.tts.voice}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        headless: {
                          ...config.headless,
                          tts: { ...config.headless.tts, voice: e.target.value },
                        },
                      })
                    }
                    placeholder={
                      config.headless.tts.provider === 'mimo'
                        ? 'mimo_default'
                        : 'alloy'
                    }
                    spellCheck={false}
                    className={inputClass('headless.tts.voice', true)}
                  />
                </Field>
              </>
            ) : null}
          </div>
        </div>

        {/* Voice Replay */}
        <div className={styles.subSection}>
          <div className={styles.subSectionHeader}>
            <h3 className={styles.subSectionTitle}>{copy.voice.replayTitle}</h3>
          </div>
          <div className={styles.fieldGrid}>
            <ToggleField
              id="replay-enabled"
              fieldKey="voice_replay.enabled"
              label={copy.voice.replayEnabled}
              tip={copy.voice.replayEnabledTip}
              checked={config.voice_replay.enabled}
              onChange={(checked) =>
                onChange({
                  ...config,
                  voice_replay: { ...config.voice_replay, enabled: checked },
                })
              }
              issues={issuesByField.get('voice_replay.enabled')}
              locale={locale}
              copy={copy}
              spanFull
            />

            {showReplayDetails ? (
              <>
                <Field
                  id="replay-window"
                  fieldKey="voice_replay.window_secs"
                  label={copy.voice.replayWindow}
                  tip={copy.voice.replayWindowTip}
                  issues={issuesByField.get('voice_replay.window_secs')}
                  locale={locale}
                  copy={copy}
                >
                  <input
                    id="replay-window"
                    type="number"
                    min={1}
                    max={120}
                    step={1}
                    value={
                      Number.isFinite(config.voice_replay.window_secs)
                        ? config.voice_replay.window_secs
                        : ''
                    }
                    onChange={(e) =>
                      onChange({
                        ...config,
                        voice_replay: {
                          ...config.voice_replay,
                          window_secs: parseIntInput(e.target.value),
                        },
                      })
                    }
                    className={inputClass('voice_replay.window_secs', true)}
                  />
                </Field>

                <Field
                  id="replay-commands"
                  fieldKey="voice_replay.direct_commands"
                  label={copy.voice.replayCommands}
                  tip={copy.voice.replayCommandsTip}
                  issues={issuesByField.get('voice_replay.direct_commands')}
                  locale={locale}
                  copy={copy}
                  spanFull
                >
                  <StringListInput
                    id="replay-commands"
                    values={config.voice_replay.direct_commands}
                    onChange={(values) =>
                      onChange({
                        ...config,
                        voice_replay: {
                          ...config.voice_replay,
                          direct_commands: values,
                        },
                      })
                    }
                    placeholder={copy.voice.replayCommandsPlaceholder}
                    copy={copy}
                  />
                </Field>
              </>
            ) : null}
          </div>
        </div>
      </section>

      {/* 5. Web Search */}
      <section id="section-web_search" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.webSearch.heading}</h2>
        </div>
        <div className={styles.fieldGrid}>
          <Field
            id="web-search-provider"
            fieldKey="web_search.provider"
            label={copy.webSearch.provider}
            tip={copy.webSearch.providerTip}
            issues={issuesByField.get('web_search.provider')}
            locale={locale}
            copy={copy}
            spanFull
          >
            <select
              id="web-search-provider"
              value={config.web_search.provider}
              onChange={(e) =>
                onChange({
                  ...config,
                  web_search: {
                    provider: e.target.value as WebSearchProvider,
                  },
                })
              }
              className={selectClass('web_search.provider')}
            >
              {WEB_SEARCH_PROVIDERS.map((provider) => (
                <option key={provider} value={provider}>
                  {copy.webSearch.providers[provider]}
                </option>
              ))}
            </select>
          </Field>
        </div>
      </section>

      {/* 6. Music Backend */}
      <section id="section-music_backend" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.musicBackend.heading}</h2>
        </div>
        <div className={styles.fieldGrid}>
          <ToggleField
            id="music-enabled"
            fieldKey="music_backend.enabled"
            label={copy.musicBackend.enabled}
            tip={copy.musicBackend.enabledTip}
            checked={config.music_backend.enabled}
            onChange={(checked) =>
              onChange({
                ...config,
                music_backend: { ...config.music_backend, enabled: checked },
              })
            }
            issues={issuesByField.get('music_backend.enabled')}
            locale={locale}
            copy={copy}
            spanFull
          />

          {showMusicDetails ? (
            <>
              <Field
                id="music-backend-type"
                fieldKey="music_backend.backend"
                label={copy.musicBackend.backend}
                tip={copy.musicBackend.backendTip}
                issues={issuesByField.get('music_backend.backend')}
                locale={locale}
                copy={copy}
              >
                <select
                  id="music-backend-type"
                  value={config.music_backend.backend}
                  onChange={(e) => {
                    const nextBackend = e.target.value as MusicBackendType;
                    onChange({
                      ...config,
                      music_backend: {
                        ...config.music_backend,
                        backend: nextBackend,
                        base_url:
                          nextBackend === 'tsbot_backend'
                            ? config.music_backend.base_url
                            : '',
                      },
                    });
                  }}
                  className={selectClass('music_backend.backend')}
                >
                  {MUSIC_BACKENDS.map((backend) => (
                    <option key={backend} value={backend}>
                      {copy.musicBackend.backends[backend]}
                    </option>
                  ))}
                </select>
              </Field>

              <Field
                id="music-bot-name"
                fieldKey="music_backend.musicbot_name"
                label={copy.musicBackend.musicbotName}
                tip={copy.musicBackend.musicbotNameTip}
                issues={issuesByField.get('music_backend.musicbot_name')}
                locale={locale}
                copy={copy}
              >
                <input
                  id="music-bot-name"
                  type="text"
                  value={config.music_backend.musicbot_name}
                  onChange={(e) =>
                    onChange({
                      ...config,
                      music_backend: {
                        ...config.music_backend,
                        musicbot_name: e.target.value,
                      },
                    })
                  }
                  placeholder={
                    config.music_backend.backend === 'tsbot_backend'
                      ? 'TSBot'
                      : 'TS3AudioBot'
                  }
                  className={inputClass('music_backend.musicbot_name')}
                />
              </Field>

              {config.music_backend.backend === 'tsbot_backend' ? (
                <Field
                  id="music-base-url"
                  fieldKey="music_backend.base_url"
                  label={copy.musicBackend.baseUrl}
                  tip={copy.musicBackend.baseUrlTip}
                  issues={issuesByField.get('music_backend.base_url')}
                  locale={locale}
                  copy={copy}
                  spanFull
                >
                  <input
                    id="music-base-url"
                    type="url"
                    value={config.music_backend.base_url}
                    onChange={(e) =>
                      onChange({
                        ...config,
                        music_backend: {
                          ...config.music_backend,
                          base_url: e.target.value,
                        },
                      })
                    }
                    placeholder={copy.musicBackend.baseUrlPlaceholder}
                    spellCheck={false}
                    className={inputClass('music_backend.base_url', true)}
                  />
                </Field>
              ) : null}
            </>
          ) : null}
        </div>
      </section>

      {/* 7. IM Connectors */}
      <section id="section-im_connectors" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.imConnectors.heading}</h2>
          <div className={styles.sectionActions}>
            <button
              type="button"
              className={`${styles.btnSecondary} ${styles.btnSmall}`}
              onClick={() => addImConnector('telegram')}
            >
              <PlusIcon size={14} />
              <span>{copy.imConnectors.addTelegram}</span>
            </button>
            <button
              type="button"
              className={`${styles.btnSecondary} ${styles.btnSmall}`}
              onClick={() => addImConnector('satori')}
            >
              <PlusIcon size={14} />
              <span>{copy.imConnectors.addSatori}</span>
            </button>
          </div>
        </div>

        {config.im_connectors.length === 0 ? (
          <p className={styles.emptyState}>{copy.imConnectors.emptyText}</p>
        ) : (
          <div className={styles.itemList}>
            {config.im_connectors.map((connector, idx) => {
              const prefix = `im_connectors[${idx}]`;
              return (
                <div key={idx} className={styles.listItem}>
                  <div className={styles.listItemHeader}>
                    <div className={styles.listItemMeta}>
                      <span className={styles.itemKindLabel}>
                        {connector.platform === 'telegram'
                          ? copy.imConnectors.platformTelegram
                          : copy.imConnectors.platformSatori}
                      </span>
                      {connector.id ? (
                        <span className={styles.itemMonoMeta}>{connector.id}</span>
                      ) : null}
                    </div>
                    <div className={styles.listItemControls}>
                      <button
                        type="button"
                        className={`${styles.iconBtn} ${styles.iconBtnDanger}`}
                        aria-label={copy.controls.deleteItem}
                        onClick={() => removeImConnector(idx)}
                      >
                        <TrashIcon size={15} />
                      </button>
                    </div>
                  </div>

                  <div className={styles.fieldGrid}>
                    <Field
                      id={`im-${idx}-id`}
                      fieldKey={`${prefix}.id`}
                      label={copy.imConnectors.id}
                      tip={copy.imConnectors.idTip}
                      issues={issuesByField.get(`${prefix}.id`)}
                      locale={locale}
                      copy={copy}
                    >
                      <input
                        id={`im-${idx}-id`}
                        type="text"
                        value={connector.id}
                        onChange={(e) =>
                          updateImConnector(idx, { id: e.target.value })
                        }
                        placeholder={
                          connector.platform === 'telegram' ? 'tg-main' : 'satori-qq'
                        }
                        spellCheck={false}
                        className={inputClass(`${prefix}.id`, true)}
                      />
                    </Field>

                    <div className={styles.inlineToggles}>
                      <ToggleField
                        id={`im-${idx}-enabled`}
                        fieldKey={`${prefix}.enabled`}
                        label={copy.imConnectors.enabled}
                        checked={connector.enabled}
                        onChange={(checked) =>
                          updateImConnector(idx, { enabled: checked })
                        }
                        issues={issuesByField.get(`${prefix}.enabled`)}
                        locale={locale}
                        copy={copy}
                      />
                      <ToggleField
                        id={`im-${idx}-writable`}
                        fieldKey={`${prefix}.writable`}
                        label={copy.imConnectors.writable}
                        tip={copy.imConnectors.writableTip}
                        checked={connector.writable}
                        onChange={(checked) =>
                          updateImConnector(idx, { writable: checked })
                        }
                        issues={issuesByField.get(`${prefix}.writable`)}
                        locale={locale}
                        copy={copy}
                      />
                    </div>

                    {connector.platform === 'telegram' ? (
                      <>
                        <Field
                          id={`im-${idx}-bot-token`}
                          fieldKey={`${prefix}.bot_token`}
                          label={copy.imConnectors.botToken}
                          tip={copy.imConnectors.botTokenTip}
                          issues={issuesByField.get(`${prefix}.bot_token`)}
                          locale={locale}
                          copy={copy}
                        >
                          <PasswordInput
                            id={`im-${idx}-bot-token`}
                            value={connector.bot_token}
                            onChange={(val) =>
                              updateImConnector(idx, { bot_token: val })
                            }
                            hasError={
                              fieldSeverity(issuesByField, `${prefix}.bot_token`)
                                .hasError
                            }
                            copy={copy}
                          />
                        </Field>

                        <Field
                          id={`im-${idx}-api-base-url`}
                          fieldKey={`${prefix}.api_base_url`}
                          label={copy.imConnectors.apiBaseUrl}
                          tip={copy.imConnectors.apiBaseUrlTip}
                          issues={issuesByField.get(`${prefix}.api_base_url`)}
                          locale={locale}
                          copy={copy}
                        >
                          <input
                            id={`im-${idx}-api-base-url`}
                            type="url"
                            value={connector.api_base_url}
                            onChange={(e) =>
                              updateImConnector(idx, {
                                api_base_url: e.target.value,
                              })
                            }
                            placeholder="https://api.telegram.org"
                            spellCheck={false}
                            className={inputClass(`${prefix}.api_base_url`, true)}
                          />
                        </Field>
                      </>
                    ) : (
                      <>
                        <Field
                          id={`im-${idx}-endpoint`}
                          fieldKey={`${prefix}.endpoint`}
                          label={copy.imConnectors.endpoint}
                          tip={copy.imConnectors.endpointTip}
                          issues={issuesByField.get(`${prefix}.endpoint`)}
                          locale={locale}
                          copy={copy}
                        >
                          <input
                            id={`im-${idx}-endpoint`}
                            type="url"
                            value={connector.endpoint}
                            onChange={(e) =>
                              updateImConnector(idx, { endpoint: e.target.value })
                            }
                            placeholder="http://127.0.0.1:5500/v1"
                            spellCheck={false}
                            className={inputClass(`${prefix}.endpoint`, true)}
                          />
                        </Field>

                        <Field
                          id={`im-${idx}-token`}
                          fieldKey={`${prefix}.token`}
                          label={copy.imConnectors.token}
                          tip={copy.imConnectors.tokenTip}
                          issues={issuesByField.get(`${prefix}.token`)}
                          locale={locale}
                          copy={copy}
                        >
                          <PasswordInput
                            id={`im-${idx}-token`}
                            value={connector.token}
                            onChange={(val) =>
                              updateImConnector(idx, { token: val })
                            }
                            hasError={
                              fieldSeverity(issuesByField, `${prefix}.token`).hasError
                            }
                            copy={copy}
                          />
                        </Field>

                        <Field
                          id={`im-${idx}-satori-platform`}
                          fieldKey={`${prefix}.satori_platform`}
                          label={copy.imConnectors.satoriPlatform}
                          tip={copy.imConnectors.satoriPlatformTip}
                          issues={issuesByField.get(`${prefix}.satori_platform`)}
                          locale={locale}
                          copy={copy}
                        >
                          <input
                            id={`im-${idx}-satori-platform`}
                            type="text"
                            value={connector.satori_platform}
                            onChange={(e) =>
                              updateImConnector(idx, {
                                satori_platform: e.target.value,
                              })
                            }
                            placeholder="qq"
                            spellCheck={false}
                            className={inputClass(`${prefix}.satori_platform`, true)}
                          />
                        </Field>

                        <Field
                          id={`im-${idx}-satori-self-id`}
                          fieldKey={`${prefix}.satori_self_id`}
                          label={copy.imConnectors.satoriSelfId}
                          tip={copy.imConnectors.satoriSelfIdTip}
                          issues={issuesByField.get(`${prefix}.satori_self_id`)}
                          locale={locale}
                          copy={copy}
                        >
                          <input
                            id={`im-${idx}-satori-self-id`}
                            type="text"
                            value={connector.satori_self_id}
                            onChange={(e) =>
                              updateImConnector(idx, {
                                satori_self_id: e.target.value,
                              })
                            }
                            spellCheck={false}
                            className={inputClass(`${prefix}.satori_self_id`, true)}
                          />
                        </Field>
                      </>
                    )}

                    <Field
                      id={`im-${idx}-allowed-chats`}
                      fieldKey={`${prefix}.allowed_chats`}
                      label={copy.imConnectors.allowedChats}
                      tip={copy.imConnectors.allowedChatsTip}
                      issues={issuesByField.get(`${prefix}.allowed_chats`)}
                      locale={locale}
                      copy={copy}
                    >
                      <StringListInput
                        id={`im-${idx}-allowed-chats`}
                        values={connector.allowed_chats}
                        onChange={(values) =>
                          updateImConnector(idx, { allowed_chats: values })
                        }
                        placeholder={copy.imConnectors.allowedChatsPlaceholder}
                        hasError={
                          fieldSeverity(issuesByField, `${prefix}.allowed_chats`)
                            .hasError
                        }
                        copy={copy}
                      />
                    </Field>

                    <Field
                      id={`im-${idx}-allowed-users`}
                      fieldKey={`${prefix}.allowed_users`}
                      label={copy.imConnectors.allowedUsers}
                      tip={copy.imConnectors.allowedUsersTip}
                      issues={issuesByField.get(`${prefix}.allowed_users`)}
                      locale={locale}
                      copy={copy}
                    >
                      <StringListInput
                        id={`im-${idx}-allowed-users`}
                        values={connector.allowed_users}
                        onChange={(values) =>
                          updateImConnector(idx, { allowed_users: values })
                        }
                        placeholder={copy.imConnectors.allowedUsersPlaceholder}
                        hasError={
                          fieldSeverity(issuesByField, `${prefix}.allowed_users`)
                            .hasError
                        }
                        copy={copy}
                      />
                    </Field>

                    <Field
                      id={`im-${idx}-trigger-prefixes`}
                      fieldKey={`${prefix}.trigger_prefixes`}
                      label={copy.imConnectors.triggerPrefixes}
                      tip={copy.imConnectors.triggerPrefixesTip}
                      issues={issuesByField.get(`${prefix}.trigger_prefixes`)}
                      locale={locale}
                      copy={copy}
                    >
                      <StringListInput
                        id={`im-${idx}-trigger-prefixes`}
                        values={connector.trigger_prefixes}
                        onChange={(values) =>
                          updateImConnector(idx, { trigger_prefixes: values })
                        }
                        placeholder={copy.imConnectors.triggerPrefixesPlaceholder}
                        hasError={
                          fieldSeverity(issuesByField, `${prefix}.trigger_prefixes`)
                            .hasError
                        }
                        copy={copy}
                      />
                    </Field>

                    <Field
                      id={`im-${idx}-trusted-role`}
                      fieldKey={`${prefix}.trusted_role`}
                      label={copy.imConnectors.trustedRole}
                      tip={copy.imConnectors.trustedRoleTip}
                      issues={issuesByField.get(`${prefix}.trusted_role`)}
                      locale={locale}
                      copy={copy}
                    >
                      <input
                        id={`im-${idx}-trusted-role`}
                        type="text"
                        list={trustedRoleListId}
                        value={connector.trusted_role}
                        onChange={(e) =>
                          updateImConnector(idx, {
                            trusted_role: e.target.value,
                          })
                        }
                        placeholder={copy.imConnectors.trustedRolePlaceholder}
                        spellCheck={false}
                        className={inputClass(`${prefix}.trusted_role`, true)}
                      />
                    </Field>

                    <Field
                      id={`im-${idx}-trusted-users`}
                      fieldKey={`${prefix}.trusted_users`}
                      label={copy.imConnectors.trustedUsers}
                      tip={copy.imConnectors.trustedUsersTip}
                      issues={issuesByField.get(`${prefix}.trusted_users`)}
                      locale={locale}
                      copy={copy}
                      spanFull
                    >
                      <StringListInput
                        id={`im-${idx}-trusted-users`}
                        values={connector.trusted_users}
                        onChange={(values) =>
                          updateImConnector(idx, { trusted_users: values })
                        }
                        placeholder={copy.imConnectors.trustedUsersPlaceholder}
                        hasError={
                          fieldSeverity(issuesByField, `${prefix}.trusted_users`)
                            .hasError
                        }
                        copy={copy}
                      />
                    </Field>
                  </div>
                </div>
              );
            })}
            <datalist id={trustedRoleListId}>
              {roleOptions.map((roleName) => (
                <option key={roleName} value={roleName} />
              ))}
            </datalist>
          </div>
        )}
      </section>

      {/* 8. MCP Servers (strict 3+3 local/cloud model) */}
      <section id="section-mcp_servers" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.mcpServers.heading}</h2>
          <div className={styles.sectionActions}>
            <button
              type="button"
              className={`${styles.btnSecondary} ${styles.btnSmall}`}
              onClick={() => addMcpServer('local')}
            >
              <PlusIcon size={14} />
              <span>{copy.mcpServers.addLocal}</span>
            </button>
            <button
              type="button"
              className={`${styles.btnSecondary} ${styles.btnSmall}`}
              onClick={() => addMcpServer('cloud')}
            >
              <PlusIcon size={14} />
              <span>{copy.mcpServers.addCloud}</span>
            </button>
          </div>
        </div>

        {config.mcp_servers.length === 0 ? (
          <p className={styles.emptyState}>{copy.mcpServers.emptyText}</p>
        ) : (
          <div className={styles.itemList}>
            {config.mcp_servers.map((server, idx) => {
              const prefix = `mcp_servers[${idx}]`;
              if (server.kind === 'local') {
                const validName = isValidMcpServerName(server.name)
                  ? server.name
                  : null;
                return (
                  <div key={idx} className={styles.listItem}>
                    <div className={styles.listItemHeader}>
                      <div className={styles.listItemMeta}>
                        <span className={styles.itemKindLabel}>
                          {copy.mcpServers.localBadge}
                        </span>
                        {validName ? (
                          <span className={styles.derivedReadout}>
                            <span>{copy.mcpServers.derivedPrefixLabel}</span>
                            <code className={styles.derivedCode}>
                              {`mcp:${validName}:*`}
                            </code>
                          </span>
                        ) : null}
                      </div>
                      <div className={styles.listItemControls}>
                        <button
                          type="button"
                          className={`${styles.iconBtn} ${styles.iconBtnDanger}`}
                          aria-label={copy.controls.deleteItem}
                          onClick={() => removeMcpServer(idx)}
                        >
                          <TrashIcon size={15} />
                        </button>
                      </div>
                    </div>

                    <div className={styles.fieldGrid}>
                      <Field
                        id={`mcp-${idx}-name`}
                        fieldKey={`${prefix}.name`}
                        label={copy.mcpServers.name}
                        tip={copy.mcpServers.nameTip}
                        issues={issuesByField.get(`${prefix}.name`)}
                        locale={locale}
                        copy={copy}
                      >
                        <input
                          id={`mcp-${idx}-name`}
                          type="text"
                          value={server.name}
                          onChange={(e) =>
                            updateMcpServer(idx, {
                              ...server,
                              name: e.target.value,
                            })
                          }
                          placeholder={copy.mcpServers.namePlaceholder}
                          spellCheck={false}
                          className={inputClass(`${prefix}.name`, true)}
                        />
                      </Field>

                      <Field
                        id={`mcp-${idx}-description`}
                        fieldKey={`${prefix}.description`}
                        label={copy.mcpServers.description}
                        tip={copy.mcpServers.descriptionTip}
                        issues={issuesByField.get(`${prefix}.description`)}
                        locale={locale}
                        copy={copy}
                      >
                        <input
                          id={`mcp-${idx}-description`}
                          type="text"
                          value={server.description}
                          onChange={(e) =>
                            updateMcpServer(idx, {
                              ...server,
                              description: e.target.value,
                            })
                          }
                          placeholder={copy.mcpServers.descriptionPlaceholder}
                          className={inputClass(`${prefix}.description`)}
                        />
                      </Field>

                      <Field
                        id={`mcp-${idx}-command`}
                        fieldKey={`${prefix}.command`}
                        label={copy.mcpServers.command}
                        tip={copy.mcpServers.commandTip}
                        issues={issuesByField.get(`${prefix}.command`)}
                        locale={locale}
                        copy={copy}
                        spanFull
                      >
                        <input
                          id={`mcp-${idx}-command`}
                          type="text"
                          value={server.command}
                          onChange={(e) =>
                            updateMcpServer(idx, {
                              ...server,
                              command: e.target.value,
                            })
                          }
                          placeholder={copy.mcpServers.commandPlaceholder}
                          spellCheck={false}
                          className={inputClass(`${prefix}.command`, true)}
                        />
                      </Field>
                    </div>
                  </div>
                );
              }

              const derivedName = deriveCloudMcpName(server.url);
              return (
                <div key={idx} className={styles.listItem}>
                  <div className={styles.listItemHeader}>
                    <div className={styles.listItemMeta}>
                      <span className={styles.itemKindLabel}>
                        {copy.mcpServers.cloudBadge}
                      </span>
                      {derivedName ? (
                        <span className={styles.derivedReadout}>
                          <code className={styles.itemMonoMeta}>
                            {derivedName}
                          </code>
                          <code className={styles.derivedCode}>
                            {`mcp:${derivedName}:*`}
                          </code>
                        </span>
                      ) : null}
                    </div>
                    <div className={styles.listItemControls}>
                      <button
                        type="button"
                        className={`${styles.iconBtn} ${styles.iconBtnDanger}`}
                        aria-label={copy.controls.deleteItem}
                        onClick={() => removeMcpServer(idx)}
                      >
                        <TrashIcon size={15} />
                      </button>
                    </div>
                  </div>

                  <div className={styles.fieldGrid}>
                    <Field
                      id={`mcp-${idx}-url`}
                      fieldKey={`${prefix}.url`}
                      label={copy.mcpServers.url}
                      tip={copy.mcpServers.urlTip}
                      issues={issuesByField.get(`${prefix}.url`)}
                      locale={locale}
                      copy={copy}
                      spanFull
                    >
                      <input
                        id={`mcp-${idx}-url`}
                        type="text"
                        value={server.url}
                        onChange={(e) =>
                          updateMcpServer(idx, {
                            ...server,
                            url: e.target.value,
                          })
                        }
                        placeholder={copy.mcpServers.urlPlaceholder}
                        spellCheck={false}
                        className={inputClass(`${prefix}.url`, true)}
                      />
                    </Field>

                    <Field
                      id={`mcp-${idx}-client-id`}
                      fieldKey={`${prefix}.client_id`}
                      label={copy.mcpServers.clientId}
                      tip={copy.mcpServers.clientIdTip}
                      issues={issuesByField.get(`${prefix}.client_id`)}
                      locale={locale}
                      copy={copy}
                    >
                      <input
                        id={`mcp-${idx}-client-id`}
                        type="text"
                        value={server.client_id}
                        onChange={(e) =>
                          updateMcpServer(idx, {
                            ...server,
                            client_id: e.target.value,
                          })
                        }
                        spellCheck={false}
                        className={inputClass(`${prefix}.client_id`, true)}
                      />
                    </Field>

                    <Field
                      id={`mcp-${idx}-client-secret`}
                      fieldKey={`${prefix}.client_secret`}
                      label={copy.mcpServers.clientSecret}
                      tip={copy.mcpServers.clientSecretTip}
                      issues={issuesByField.get(`${prefix}.client_secret`)}
                      locale={locale}
                      copy={copy}
                    >
                      <PasswordInput
                        id={`mcp-${idx}-client-secret`}
                        value={server.client_secret}
                        onChange={(val) =>
                          updateMcpServer(idx, {
                            ...server,
                            client_secret: val,
                          })
                        }
                        hasError={
                          fieldSeverity(issuesByField, `${prefix}.client_secret`)
                            .hasError
                        }
                        copy={copy}
                      />
                    </Field>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </section>

      {/* 9. Memory & Schedule */}
      <section id="section-memory_schedule" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>
            {copy.memorySchedule.heading}
          </h2>
        </div>
        <div className={styles.fieldGrid}>
          <ToggleField
            id="memory-enabled"
            fieldKey="memory.enabled"
            label={copy.memorySchedule.memoryEnabled}
            tip={copy.memorySchedule.memoryEnabledTip}
            checked={config.memory.enabled}
            onChange={(checked) =>
              onChange({
                ...config,
                memory: { enabled: checked },
              })
            }
            issues={issuesByField.get('memory.enabled')}
            locale={locale}
            copy={copy}
          />

          <ToggleField
            id="schedule-enabled"
            fieldKey="schedule.enabled"
            label={copy.memorySchedule.scheduleEnabled}
            tip={copy.memorySchedule.scheduleEnabledTip}
            checked={config.schedule.enabled}
            onChange={(checked) =>
              onChange({
                ...config,
                schedule: { enabled: checked },
              })
            }
            issues={issuesByField.get('schedule.enabled')}
            locale={locale}
            copy={copy}
          />
        </div>
      </section>

      {/* 10. Logging */}
      <section id="section-logging" className={styles.section}>
        <div className={styles.sectionHeader}>
          <h2 className={styles.sectionTitle}>{copy.logging.heading}</h2>
        </div>
        <div className={styles.fieldGrid}>
          <Field
            id="logging-file-level"
            fieldKey="logging.file_level"
            label={copy.logging.fileLevel}
            tip={copy.logging.fileLevelTip}
            issues={issuesByField.get('logging.file_level')}
            locale={locale}
            copy={copy}
          >
            <select
              id="logging-file-level"
              value={config.logging.file_level}
              onChange={(e) =>
                onChange({
                  ...config,
                  logging: {
                    ...config.logging,
                    file_level: e.target.value as LogLevel,
                  },
                })
              }
              className={selectClass('logging.file_level')}
            >
              {LOG_LEVELS.map((level) => (
                <option key={level} value={level}>
                  {copy.logging.levels[level]}
                </option>
              ))}
            </select>
          </Field>

          <Field
            id="logging-max-days"
            fieldKey="logging.max_log_days"
            label={copy.logging.maxLogDays}
            tip={copy.logging.maxLogDaysTip}
            issues={issuesByField.get('logging.max_log_days')}
            locale={locale}
            copy={copy}
          >
            <input
              id="logging-max-days"
              type="number"
              min={1}
              step={1}
              value={
                Number.isFinite(config.logging.max_log_days)
                  ? config.logging.max_log_days
                  : ''
              }
              onChange={(e) =>
                onChange({
                  ...config,
                  logging: {
                    ...config.logging,
                    max_log_days: parseIntInput(e.target.value),
                  },
                })
              }
              className={inputClass('logging.max_log_days', true)}
            />
          </Field>
        </div>
      </section>
    </div>
  );
}
