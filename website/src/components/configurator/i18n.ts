import type {
  BuiltinToolName,
  LogLevel,
  MusicBackendType,
  ReplyMode,
  TtsProvider,
  WebSearchProvider,
} from '../../lib/configSchema';

export type Locale = 'zh' | 'en';

export type ConfigFileTab = 'settings' | 'acl';

export type SettingsSectionId =
  | 'bot'
  | 'llm'
  | 'headless'
  | 'voice'
  | 'web_search'
  | 'music_backend'
  | 'im_connectors'
  | 'mcp_servers'
  | 'memory_schedule'
  | 'logging';

export type AclSectionId = 'default' | 'admin' | 'roles';

export interface ConfigCopy {
  pageTitle: string;
  pageDescription: string;
  toolbar: {
    fileSwitcherAria: string;
    importBtn: string;
    resetBtn: string;
    downloadSettings: string;
    downloadAcl: string;
    errorsCount: (n: number) => string;
    warningsCount: (n: number) => string;
    issuesJumpAria: string;
    resetNotice: (file: string) => string;
    undoBtn: string;
    dismissBtn: string;
    importWarningsTitle: (count: number) => string;
  };
  nav: {
    ariaLabel: string;
    settings: Record<SettingsSectionId, string>;
    acl: Record<AclSectionId, string>;
  };
  preview: {
    copyBtn: string;
    copiedBtn: string;
    copyFailed: string;
    issuesHeading: (count: number) => string;
    jumpToField: string;
  };
  importModal: {
    title: (filename: string) => string;
    chooseFile: string;
    pasteLabel: string;
    pastePlaceholder: string;
    applyBtn: string;
    cancelBtn: string;
    emptyError: string;
    parseErrorPrefix: (line: number) => string;
    closeAria: string;
  };
  controls: {
    addItem: string;
    removeItemAria: (item: string) => string;
    showSecret: string;
    hideSecret: string;
    helpAria: (label: string) => string;
    invalidPositiveInteger: string;
    invalidChannelAlias: string;
    aliasNotAllowedInServerGroups: string;
    enabled: string;
    disabled: string;
    moveUp: string;
    moveDown: string;
    deleteItem: string;
  };
  bot: {
    heading: string;
    nickname: string;
    nicknameTip: string;
    defaultReplyMode: string;
    defaultReplyModeTip: string;
    replyModes: Record<ReplyMode, string>;
    triggerPrefixes: string;
    triggerPrefixesTip: string;
    triggerPrefixesPlaceholder: string;
    respondToPrivate: string;
    respondToPrivateTip: string;
  };
  llm: {
    heading: string;
    apiKey: string;
    apiKeyTip: string;
    apiKeyPlaceholder: string;
    baseUrl: string;
    baseUrlTip: string;
    model: string;
    modelTip: string;
    maxContextTurns: string;
    maxContextTurnsTip: string;
    omniModel: string;
    omniModelTip: string;
  };
  headless: {
    heading: string;
    serverAddress: string;
    serverAddressTip: string;
    serverPort: string;
    serverPortTip: string;
    channelId: string;
    channelIdTip: string;
    channelIdPlaceholder: string;
    serverPassword: string;
    serverPasswordTip: string;
    channelPassword: string;
    channelPasswordTip: string;
  };
  voice: {
    heading: string;
    sttTitle: string;
    sttEnabled: string;
    sttEnabledTip: string;
    sttProvider: string;
    sttProviderTip: string;
    sttBaseUrl: string;
    sttBaseUrlTip: string;
    sttApiKey: string;
    sttApiKeyTip: string;
    sttModel: string;
    sttModelTip: string;
    sttLanguage: string;
    sttLanguageTip: string;
    wakewordTitle: string;
    wakewordEnabled: string;
    wakewordEnabledTip: string;
    wakewordModel: string;
    wakewordModelTip: string;
    wakewordWindow: string;
    wakewordWindowTip: string;
    ttsTitle: string;
    ttsEnabled: string;
    ttsEnabledTip: string;
    ttsProvider: string;
    ttsProviderTip: string;
    ttsProviders: Record<TtsProvider, string>;
    ttsBaseUrl: string;
    ttsBaseUrlTip: string;
    ttsApiKey: string;
    ttsApiKeyTip: string;
    ttsModel: string;
    ttsModelTip: string;
    ttsVoice: string;
    ttsVoiceTip: string;
    replayTitle: string;
    replayEnabled: string;
    replayEnabledTip: string;
    replayWindow: string;
    replayWindowTip: string;
    replayCommands: string;
    replayCommandsTip: string;
    replayCommandsPlaceholder: string;
  };
  webSearch: {
    heading: string;
    provider: string;
    providerTip: string;
    providers: Record<WebSearchProvider, string>;
  };
  musicBackend: {
    heading: string;
    enabled: string;
    enabledTip: string;
    backend: string;
    backendTip: string;
    backends: Record<MusicBackendType, string>;
    baseUrl: string;
    baseUrlTip: string;
    baseUrlPlaceholder: string;
    musicbotName: string;
    musicbotNameTip: string;
  };
  imConnectors: {
    heading: string;
    addTelegram: string;
    addSatori: string;
    emptyText: string;
    platformTelegram: string;
    platformSatori: string;
    id: string;
    idTip: string;
    enabled: string;
    writable: string;
    writableTip: string;
    botToken: string;
    botTokenTip: string;
    apiBaseUrl: string;
    apiBaseUrlTip: string;
    endpoint: string;
    endpointTip: string;
    token: string;
    tokenTip: string;
    satoriPlatform: string;
    satoriPlatformTip: string;
    satoriSelfId: string;
    satoriSelfIdTip: string;
    allowedChats: string;
    allowedChatsTip: string;
    allowedChatsPlaceholder: string;
    allowedUsers: string;
    allowedUsersTip: string;
    allowedUsersPlaceholder: string;
    triggerPrefixes: string;
    triggerPrefixesTip: string;
    triggerPrefixesPlaceholder: string;
    trustedUsers: string;
    trustedUsersTip: string;
    trustedUsersPlaceholder: string;
    trustedRole: string;
    trustedRoleTip: string;
    trustedRolePlaceholder: string;
  };
  mcpServers: {
    heading: string;
    addLocal: string;
    addCloud: string;
    emptyText: string;
    localBadge: string;
    cloudBadge: string;
    derivedPrefixLabel: string;
    name: string;
    nameTip: string;
    namePlaceholder: string;
    description: string;
    descriptionTip: string;
    descriptionPlaceholder: string;
    command: string;
    commandTip: string;
    commandPlaceholder: string;
    url: string;
    urlTip: string;
    urlPlaceholder: string;
    clientId: string;
    clientIdTip: string;
    clientSecret: string;
    clientSecretTip: string;
  };
  memorySchedule: {
    heading: string;
    memoryEnabled: string;
    memoryEnabledTip: string;
    scheduleEnabled: string;
    scheduleEnabledTip: string;
  };
  logging: {
    heading: string;
    fileLevel: string;
    fileLevelTip: string;
    levels: Record<LogLevel, string>;
    maxLogDays: string;
    maxLogDaysTip: string;
  };
  acl: {
    defaultHeading: string;
    defaultNote: string;
    denyTools: string;
    denyToolsTip: string;
    defaultExtraTools: string;
    defaultExtraToolsTip: string;
    adminHeading: string;
    adminNote: string;
    serverGroups: string;
    serverGroupsTip: string;
    serverGroupsPlaceholder: string;
    channelGroups: string;
    channelGroupsTip: string;
    channelGroupsPlaceholder: string;
    uids: string;
    uidsTip: string;
    uidsPlaceholder: string;
    adminExtraTools: string;
    adminExtraToolsTip: string;
    rolesHeading: string;
    rolesNote: string;
    addRole: string;
    addChannelAdminPreset: string;
    emptyRolesText: string;
    untitledRole: (index: number) => string;
    roleSummaryServer: (items: readonly (number | string)[]) => string;
    roleSummaryChannel: (items: readonly (number | string)[]) => string;
    roleSummaryUids: (count: number) => string;
    roleSummaryImOnly: string;
    roleName: string;
    roleNameTip: string;
    roleNamePlaceholder: string;
    canTargetAdmins: string;
    canTargetAdminsTip: string;
    allowTools: string;
    allowToolsTip: string;
    restrictedGroupLabel: string;
    regularGroupLabel: string;
    builtinTools: Record<BuiltinToolName, string>;
    mcpAllPatternLabel: string;
    mcpSuggestionsLabel: string;
    customToolPlaceholder: string;
    defaultChannelAdminAliasHint: string;
  };
}

const ZH_COPY: ConfigCopy = {
  pageTitle: '配置生成器',
  pageDescription: '可视化编辑、实时校验并导出 TeamSpeakClaw 的 settings.toml 与 acl.toml。',
  toolbar: {
    fileSwitcherAria: '切换配置文件',
    importBtn: '导入 TOML',
    resetBtn: '重置',
    downloadSettings: '下载 settings.toml',
    downloadAcl: '下载 acl.toml',
    errorsCount: (n) => `${n} 个错误`,
    warningsCount: (n) => `${n} 个警告`,
    issuesJumpAria: '跳转到第一个校验问题',
    resetNotice: (file) => `已将 ${file} 重置为默认配置。`,
    undoBtn: '撤销',
    dismissBtn: '关闭',
    importWarningsTitle: (n) => `导入成功，忽略了 ${n} 项未识别或冲突配置：`,
  },
  nav: {
    ariaLabel: '配置区段导航',
    settings: {
      bot: 'Bot',
      llm: 'LLM',
      headless: 'TeamSpeak',
      voice: '语音与唤醒',
      web_search: '联网搜索',
      music_backend: '音乐后端',
      im_connectors: 'IM 连接器',
      mcp_servers: 'MCP 服务器',
      memory_schedule: '记忆与提醒',
      logging: '日志',
    },
    acl: {
      default: '默认策略',
      admin: '管理员',
      roles: '自定义角色',
    },
  },
  preview: {
    copyBtn: '复制',
    copiedBtn: '已复制',
    copyFailed: '复制失败',
    issuesHeading: (n) => `校验问题（${n}）`,
    jumpToField: '定位到字段',
  },
  importModal: {
    title: (filename) => `导入 ${filename}`,
    chooseFile: '选择 .toml 文件',
    pasteLabel: '粘贴 TOML 内容',
    pastePlaceholder: '将现有 TOML 配置粘贴到此处，或通过上方按钮读取本地文件',
    applyBtn: '应用导入',
    cancelBtn: '取消',
    emptyError: '请先选择文件或粘贴 TOML 内容。',
    parseErrorPrefix: (line) => `第 ${line} 行`,
    closeAria: '关闭导入窗口',
  },
  controls: {
    addItem: '添加',
    removeItemAria: (item) => `移除 ${item}`,
    showSecret: '显示密钥',
    hideSecret: '隐藏密钥',
    helpAria: (label) => `查看 ${label} 说明`,
    invalidPositiveInteger: '组 ID 必须是大于 0 的整数',
    invalidChannelAlias: '频道组仅支持内置别名 @default_channel_admin',
    aliasNotAllowedInServerGroups: '服务器组不支持 @ 别名（@default_channel_admin 仅可用于频道组）',
    enabled: '已启用',
    disabled: '未启用',
    moveUp: '上移角色',
    moveDown: '下移角色',
    deleteItem: '删除',
  },
  bot: {
    heading: 'Bot',
    nickname: '机器人昵称',
    nicknameTip: '机器人在 TeamSpeak 服务器中显示的昵称。',
    defaultReplyMode: '默认回复模式',
    defaultReplyModeTip: '在频道或服务器广播中触发时的回复方式；私聊触发始终私聊回复。',
    replyModes: {
      private: '私聊回复（private）',
      channel: '当前频道回复（channel）',
      server: '服务器广播（server）',
    },
    triggerPrefixes: '触发前缀',
    triggerPrefixesTip: '在频道或服务器消息中以这些前缀开头才会触发机器人。',
    triggerPrefixesPlaceholder: '输入前缀后按回车，如 !tsclaw',
    respondToPrivate: '响应私聊消息',
    respondToPrivateTip: '开启后，向机器人发送私聊消息无需触发前缀即可直接对话。',
  },
  llm: {
    heading: 'LLM',
    apiKey: 'API Key',
    apiKeyTip: 'OpenAI 兼容接口密钥；本地免鉴权推理服务可留空。',
    apiKeyPlaceholder: 'sk-...',
    baseUrl: 'API 基地址',
    baseUrlTip: 'OpenAI 兼容的 Chat Completions 基地址，仅支持 http:// 或 https://。',
    model: '模型名称',
    modelTip: '请求接口时使用的模型标识符。',
    maxContextTurns: '最大上下文轮数',
    maxContextTurnsTip: '每个会话保留的最大对话轮数；填 0 表示不保留历史上下文。',
    omniModel: '多模态语音直连（omni_model）',
    omniModelTip: '直接将语音作为 input_audio 发给支持音频输入的模型并跳过 STT；语音回复仍需另行开启 TTS。',
  },
  headless: {
    heading: 'TeamSpeak',
    serverAddress: '服务器地址',
    serverAddressTip: 'TeamSpeak 服务器的主机名或 IP 地址。',
    serverPort: '服务器端口',
    serverPortTip: 'TeamSpeak UDP 语音端口，默认 9987（范围 1–65535）。',
    channelId: '频道 ID 或频道名',
    channelIdTip: '留空进入服务器默认频道；支持填数字频道 ID、频道名或分级路径（如 语音/大厅，名称含 / 时用 \\/ 转义）。',
    channelIdPlaceholder: '如 12、大厅 或 语音/大厅',
    serverPassword: '服务器密码',
    serverPasswordTip: '服务器未设置密码时留空。',
    channelPassword: '频道密码',
    channelPasswordTip: '进入目标频道所需的密码，无密码时留空。',
  },
  voice: {
    heading: '语音与唤醒',
    sttTitle: '语音识别（STT）',
    sttEnabled: '启用语音识别',
    sttEnabledTip: '将频道语音转写为文本以触发机器人；若已开启 llm.omni_model 则此项会被忽略。',
    sttProvider: 'STT 提供方',
    sttProviderTip: '目前支持 openai-compatibility（兼容 whisper.cpp 与 OpenAI Whisper 接口）。',
    sttBaseUrl: 'STT 接口地址',
    sttBaseUrlTip: '本地 whisper.cpp 服务或在线 OpenAI 兼容 STT 端点。',
    sttApiKey: 'STT API Key',
    sttApiKeyTip: '本地服务可留空，在线接口按服务商要求填写。',
    sttModel: 'STT 模型',
    sttModelTip: '请求体中的 model 字段；本地 whisper.cpp 服务端会忽略该值。',
    sttLanguage: '识别语言',
    sttLanguageTip: 'ISO 语言代码，例如 zh、en、ja、ko。',
    wakewordTitle: '语音唤醒',
    wakewordEnabled: '启用唤醒词',
    wakewordEnabledTip: '需同时启用 STT 或多模态语音直连（omni_model），并在 models/ 目录放置 ONNX 模型。',
    wakewordModel: '唤醒词模型文件',
    wakewordModelTip: '位于 models/ 目录下的完整文件名（含 .onnx 后缀）。',
    wakewordWindow: '唤醒对话窗口（秒）',
    wakewordWindowTip: '唤醒后免重复唤醒的连续对话时长，有效范围 1–300 秒。',
    ttsTitle: '语音合成（TTS）',
    ttsEnabled: '启用语音回复',
    ttsEnabledTip: '将模型文本回复合成为语音并在 TeamSpeak 频道中播放。',
    ttsProvider: 'TTS 提供方',
    ttsProviderTip: '选择小米 MiMo 语音接口或通用 OpenAI 兼容 TTS 接口。',
    ttsProviders: {
      mimo: 'MiMo（mimo）',
      'openai-compatibility': 'OpenAI 兼容（openai-compatibility）',
    },
    ttsBaseUrl: 'TTS 接口地址',
    ttsBaseUrlTip: '语音合成服务的 API 基地址。',
    ttsApiKey: 'TTS API Key',
    ttsApiKeyTip: 'TTS 服务鉴权密钥；本地免鉴权服务可留空。',
    ttsModel: 'TTS 模型',
    ttsModelTip: '语音合成模型名称，如 mimo-v2.5-tts 或 gpt-4o-mini-tts。',
    ttsVoice: '音色名称',
    ttsVoiceTip: '目标发音人音色标识符，如 mimo_default 或 alloy。',
    replayTitle: '语音回放',
    replayEnabled: '启用语音回放',
    replayEnabledTip: '滚动录制频道近期说话人音频，允许通过 !replay 或工具按窗回放（修改后需重启进程）。',
    replayWindow: '录音窗口时长（秒）',
    replayWindowTip: '保留的近期语音缓冲时长，有效范围 1–120 秒。',
    replayCommands: '频道直呼命令',
    replayCommandsTip: '在频道聊天中直接触发回放的前缀列表。',
    replayCommandsPlaceholder: '输入命令后按回车，如 !replay',
  },
  webSearch: {
    heading: '联网搜索',
    provider: '搜索服务商',
    providerTip: '为 web_search 工具选择外部搜索提供方；修改后需重启进程生效。',
    providers: {
      exa: 'Exa（默认，支持 numResults 与 type）',
      parallel: 'Parallel（匿名 Fast 模式，无需账号）',
    },
  },
  musicBackend: {
    heading: '音乐后端',
    enabled: '启用音乐后端',
    enabledTip: '关闭后不输出 [music_backend] 区段，音乐控制功能将处于禁用状态。',
    backend: '后端类型',
    backendTip: '选择与当前部署的音乐机器人对应的控制方式。',
    backends: {
      ts3audiobot: 'TS3AudioBot（TeamSpeak 私信控制）',
      tsmusicbot: 'TSMusicBot（TeamSpeak 私信控制）',
      tsbot_backend: 'NeteaseTSBot（HTTP API 控制）',
    },
    baseUrl: 'HTTP 服务地址',
    baseUrlTip: 'NeteaseTSBot 后端地址（或反向代理后的 /api 前缀），仅 tsbot_backend 必填。',
    baseUrlPlaceholder: 'http://127.0.0.1:8009',
    musicbotName: '音乐机器人昵称',
    musicbotNameTip: '按子串匹配音乐机器人昵称；其语音不会被送入 STT 或录进语音回放。',
  },
  imConnectors: {
    heading: 'IM 连接器',
    addTelegram: '添加 Telegram',
    addSatori: '添加 Satori',
    emptyText: '接入 Telegram 或 Satori v1 协议桥（QQ、微信、Discord 等），无需公网回调域名。',
    platformTelegram: 'Telegram',
    platformSatori: 'Satori',
    id: '连接器 ID',
    idTip: '全局唯一标识符，仅允许 ASCII 字母、数字、- 或 _。',
    enabled: '启用连接器',
    writable: '允许主动外发',
    writableTip: '允许 send_message 工具向 allowed_chats 白名单主动发消息；启用时 allowed_chats 不能为空。',
    botToken: 'Bot Token',
    botTokenTip: '从 @BotFather 获取的 Telegram 机器人令牌（启用时必填）。',
    apiBaseUrl: 'Telegram API 基地址',
    apiBaseUrlTip: '默认 https://api.telegram.org，可改为自建 Bot API 地址（禁止内嵌凭据或查询参数）。',
    endpoint: 'Satori HTTP 地址',
    endpointTip: 'Satori v1 HTTP 基地址（如 http://127.0.0.1:5500/v1），程序自动派生 WebSocket 事件地址。',
    token: '访问令牌',
    tokenTip: 'Satori 协议端鉴权令牌（启用时必填）。',
    satoriPlatform: '限定上游平台',
    satoriPlatformTip: '可选，如 qq；留空自动采用 READY 事件中的首个登录态。',
    satoriSelfId: '限定机器人账号 ID',
    satoriSelfIdTip: '可选，指定上游机器人账号 ID；留空取首个登录态。',
    allowedChats: '允许的会话 ID',
    allowedChatsTip: '白名单会话 ID；allowed_chats 与 allowed_users 均为空时默认拒绝所有入站消息。',
    allowedChatsPlaceholder: '输入会话 ID 后按回车',
    allowedUsers: '允许的发送者 ID',
    allowedUsersTip: '白名单发送者 ID；与 allowed_chats 同时非空时需同时命中。',
    allowedUsersPlaceholder: '输入用户 ID 后按回车',
    triggerPrefixes: '群聊触发前缀',
    triggerPrefixesTip: '群聊消息触发前缀；私聊、@机器人或直接回复无需前缀。',
    triggerPrefixesPlaceholder: '输入前缀后按回车，如 !claw',
    trustedUsers: '受信任发送者 ID',
    trustedUsersTip: '命中该列表的发送者按 trusted_role（默认 admin）评估权限；其他准入用户自动使用 acl.toml 的 [default] 规则。',
    trustedUsersPlaceholder: '输入受信任用户 ID',
    trustedRole: '受信任用户角色',
    trustedRoleTip: 'trusted_users 继承的角色名称，可填 "admin" 或 acl.toml 中已定义的 [[roles]].name（默认 "admin"）。',
    trustedRolePlaceholder: 'admin',
  },
  mcpServers: {
    heading: 'MCP 服务器',
    addLocal: '添加本地 MCP',
    addCloud: '添加云端 MCP',
    emptyText: '通过本地 stdio 命令或云端 HTTP 端点接入外部 MCP 工具，并在 acl.toml 中按服务授权。',
    localBadge: '本地（stdio）',
    cloudBadge: '云端（HTTP）',
    derivedPrefixLabel: 'ACL 前缀',
    name: '服务器名称',
    nameTip: '全局唯一名称，1–32 位 ASCII 字母、数字、- 或 _，用于 ACL 规则 mcp:<name>:*。',
    namePlaceholder: 'filesystem',
    description: '服务简介',
    descriptionTip: '可选，向模型展示在 mcp_tools 列表摘要中。',
    descriptionPlaceholder: '读取指定目录下的本地文件',
    command: '启动命令',
    commandTip: '单行 POSIX shell 命令，支持开头 KEY=VAL 环境变量与单/双引号转义。',
    commandPlaceholder: 'npx -y @modelcontextprotocol/server-filesystem /tmp',
    url: '端点 URL',
    urlTip: 'HTTP(S) 端点（省略协议时自动补全 https://）；服务名由主机名自动推导。',
    urlPlaceholder: 'https://mcp.example.com/mcp',
    clientId: 'OAuth Client ID',
    clientIdTip: '可选，OAuth 2.0 client_credentials 客户端 ID，需与 client_secret 成对填写或同留空。',
    clientSecret: 'OAuth Client Secret',
    clientSecretTip: '可选，OAuth 2.0 client_credentials 客户端密钥，需与 client_id 成对填写或同留空。',
  },
  memorySchedule: {
    heading: '记忆与提醒',
    memoryEnabled: '启用持久化记忆（[memory]）',
    memoryEnabledTip: '开启后暴露 memory 工具，数据保存在 data/ 目录；跨平台身份绑定与修改他人档案需额外授予 memory:bind 或 [admin]。',
    scheduleEnabled: '启用定时提醒（[schedule]）',
    scheduleEnabledTip: '开启后暴露 schedule 工具，数据保存在 data/schedules.json；语音 TTS 播报需额外授予 schedule:tts 或 [admin]。',
  },
  logging: {
    heading: '日志',
    fileLevel: '文件日志级别',
    fileLevelTip: '写入日志文件的最低日志等级。',
    levels: {
      trace: 'trace（最详细）',
      debug: 'debug（调试）',
      info: 'info（常规）',
      warn: 'warn（警告）',
      error: 'error（仅错误）',
    },
    maxLogDays: '日志保留天数',
    maxLogDaysTip: '超出该天数的历史日志文件将被自动清理（至少 1 天）。',
  },
  acl: {
    defaultHeading: '默认策略（[default]）',
    defaultNote:
      '7 项常规内置工具默认对所有人开放（仍受 settings.toml 功能开关约束，且非管理员的 send_message 仅限当前会话回复）；管理类工具、子权限与外部 MCP 默认拒绝。',
    denyTools: '默认禁用的常规工具（deny_tools）',
    denyToolsTip: '仅从默认开放的 7 项常规工具中扣除，不会阻止 [admin] 或 [[roles]] 显式授予的权限。',
    defaultExtraTools: '全员额外授权（extra_tools）',
    defaultExtraToolsTip: '向所有人额外开放的受限内置能力或外部 MCP 权限模式。',
    adminHeading: '管理员（[admin]）',
    adminNote:
      '命中 [admin] 自动获得全部内置工具与子权限、跨会话消息与取消他人提醒能力，并受目标保护（非管理员无法对其踢出/封禁/移动）。外部 MCP 不会自动授予，需在下方 extra_tools 显式声明。',
    serverGroups: '服务器组（server_groups）',
    serverGroupsTip: '支持不区分大小写的 Regular 组名（如 Server Admin）或正整数 ID（如 6）；自动忽略 Template/Query 组。',
    serverGroupsPlaceholder: '输入组名或正整数 ID 后按回车，如 Server Admin 或 6',
    channelGroups: '频道组（channel_groups）',
    channelGroupsTip: '支持 Regular 组名、正整数 ID，或内置别名 @default_channel_admin。与服务器组均非空时需同时匹配。',
    channelGroupsPlaceholder: '输入组名、正整数 ID 或 @default_channel_admin',
    uids: 'TeamSpeak UID（uids）',
    uidsTip: '按客户端唯一标识符直接命中，不受组同步状态影响；推荐为 MCP 授权同时绑定 UID。',
    uidsPlaceholder: '输入 TeamSpeak UID 后按回车',
    adminExtraTools: '管理员额外权限（extra_tools）',
    adminExtraToolsTip: '[admin] 已内置全部 built-in 工具；此处用于显式授予外部 MCP（mcp:*、mcp:<server>:* 或 mcp:<server>:<raw_tool>）。',
    rolesHeading: '自定义角色（[[roles]]）',
    rolesNote:
      '可选。用于为频道管理员、VIP 或 IM 连接器 trusted_role 定义精细权限；当 server_groups、channel_groups、uids 均为空时不会在 TeamSpeak 中自动匹配，但仍可被 IM trusted_role 引用。',
    addRole: '添加角色',
    addChannelAdminPreset: '添加 channel_admin 预设',
    emptyRolesText: '当前未定义自定义角色。仅保留 [default] 与 [admin] 即可正常工作。',
    untitledRole: (index) => `角色 #${index + 1}`,
    roleSummaryServer: (items) => `服务器组 ${items.join(', ')}`,
    roleSummaryChannel: (items) => `频道组 ${items.join(', ')}`,
    roleSummaryUids: (count) => `${count} 个 UID`,
    roleSummaryImOnly: '无 TS 匹配条件（仅限 IM trusted_role 引用）',
    roleName: '角色名称（name）',
    roleNameTip: '必填且唯一，仅允许 ASCII 字母、数字、- 或 _；不可为保留名 admin 或 default（不区分大小写）。',
    roleNamePlaceholder: '如 channel_admin',
    canTargetAdmins: '允许操作管理员（can_target_admins）',
    canTargetAdminsTip: '开启后允许对命中 [admin] 的成员执行踢出、封禁或移动操作。',
    allowTools: '授予的能力（allow_tools）',
    allowToolsTip: '用户同时命中多个角色时权限取并集；不再支持裸写 "*" 或 "mcp_tools"。',
    restrictedGroupLabel: '受限内置工具与子权限',
    regularGroupLabel: '常规内置工具（可用于为本角色恢复 [default].deny_tools 禁用的工具）',
    builtinTools: {
      get_client_info: '查看用户信息',
      music_control: '音乐控制',
      web_search: '联网搜索',
      web_fetch: '抓取网页正文',
      send_message: '发送消息（非管理员仅限当前会话回复）',
      memory: '个人持久化记忆',
      schedule: '个人文本定时提醒',
      kick_client: '踢出用户',
      ban_client: '封禁用户',
      move_client: '移动用户频道',
      poke_client: '戳一戳用户',
      voice_replay: '语音窗口回放',
      'memory:bind': '跨平台身份绑定与修改他人档案',
      'schedule:tts': '语音 TTS 定时播报',
    },
    mcpAllPatternLabel: '全部已配置 MCP（mcp:*）',
    mcpSuggestionsLabel: 'MCP 快捷授权',
    customToolPlaceholder: 'mcp:*、mcp:<server>:* 或 mcp:<server>:<raw_tool>',
    defaultChannelAdminAliasHint: '快捷添加内置别名',
  },
};

const EN_COPY: ConfigCopy = {
  pageTitle: 'Config Builder',
  pageDescription: 'Visually edit, validate, and export TeamSpeakClaw settings.toml and acl.toml.',
  toolbar: {
    fileSwitcherAria: 'Switch configuration file',
    importBtn: 'Import TOML',
    resetBtn: 'Reset',
    downloadSettings: 'Download settings.toml',
    downloadAcl: 'Download acl.toml',
    errorsCount: (n) => (n === 1 ? '1 error' : `${n} errors`),
    warningsCount: (n) => (n === 1 ? '1 warning' : `${n} warnings`),
    issuesJumpAria: 'Jump to first validation issue',
    resetNotice: (file) => `Reset ${file} to defaults.`,
    undoBtn: 'Undo',
    dismissBtn: 'Dismiss',
    importWarningsTitle: (n) =>
      `Imported with ${n} ignored unknown or conflicting ${n === 1 ? 'key' : 'keys'}:`,
  },
  nav: {
    ariaLabel: 'Configuration sections',
    settings: {
      bot: 'Bot',
      llm: 'LLM',
      headless: 'TeamSpeak',
      voice: 'Voice & Wakeword',
      web_search: 'Web Search',
      music_backend: 'Music Backend',
      im_connectors: 'IM Connectors',
      mcp_servers: 'MCP Servers',
      memory_schedule: 'Memory & Schedule',
      logging: 'Logging',
    },
    acl: {
      default: 'Default Policy',
      admin: 'Admin',
      roles: 'Custom Roles',
    },
  },
  preview: {
    copyBtn: 'Copy',
    copiedBtn: 'Copied',
    copyFailed: 'Copy failed',
    issuesHeading: (n) => `Validation issues (${n})`,
    jumpToField: 'Focus field',
  },
  importModal: {
    title: (filename) => `Import ${filename}`,
    chooseFile: 'Choose .toml file',
    pasteLabel: 'Paste TOML content',
    pastePlaceholder: 'Paste an existing TOML file here or load one from disk above',
    applyBtn: 'Apply import',
    cancelBtn: 'Cancel',
    emptyError: 'Select a file or paste TOML content first.',
    parseErrorPrefix: (line) => `Line ${line}`,
    closeAria: 'Close import dialog',
  },
  controls: {
    addItem: 'Add',
    removeItemAria: (item) => `Remove ${item}`,
    showSecret: 'Show secret',
    hideSecret: 'Hide secret',
    helpAria: (label) => `Help for ${label}`,
    invalidPositiveInteger: 'Group ID must be a positive integer (> 0)',
    invalidChannelAlias: 'Only the built-in alias @default_channel_admin is supported for channel groups',
    aliasNotAllowedInServerGroups: '@ aliases are not allowed in server_groups (@default_channel_admin is channel_groups only)',
    enabled: 'Enabled',
    disabled: 'Disabled',
    moveUp: 'Move role up',
    moveDown: 'Move role down',
    deleteItem: 'Delete',
  },
  bot: {
    heading: 'Bot',
    nickname: 'Bot nickname',
    nicknameTip: 'Display nickname used by the bot on the TeamSpeak server.',
    defaultReplyMode: 'Default reply mode',
    defaultReplyModeTip:
      'Where to send replies triggered from channel or server chat; private triggers always reply privately.',
    replyModes: {
      private: 'Private message (private)',
      channel: 'Current channel (channel)',
      server: 'Server broadcast (server)',
    },
    triggerPrefixes: 'Trigger prefixes',
    triggerPrefixesTip: 'Channel or server messages must start with one of these prefixes to invoke the bot.',
    triggerPrefixesPlaceholder: 'Type a prefix and press Enter, e.g. !tsclaw',
    respondToPrivate: 'Respond to private messages',
    respondToPrivateTip: 'Allow users to message the bot directly without typing a trigger prefix.',
  },
  llm: {
    heading: 'LLM',
    apiKey: 'API key',
    apiKeyTip: 'OpenAI-compatible API key; leave empty for unauthenticated local endpoints.',
    apiKeyPlaceholder: 'sk-...',
    baseUrl: 'API base URL',
    baseUrlTip: 'OpenAI-compatible Chat Completions base URL (http:// or https:// only).',
    model: 'Model name',
    modelTip: 'Model identifier passed in chat completion requests.',
    maxContextTurns: 'Max context turns',
    maxContextTurnsTip: 'Conversation turns retained per session; set 0 to disable history.',
    omniModel: 'Multimodal audio input (omni_model)',
    omniModelTip:
      'Send speech directly as input_audio to an audio-capable model and skip STT; spoken replies still require TTS.',
  },
  headless: {
    heading: 'TeamSpeak',
    serverAddress: 'Server address',
    serverAddressTip: 'Hostname or IP address of the TeamSpeak server.',
    serverPort: 'Server port',
    serverPortTip: 'TeamSpeak UDP voice port, default 9987 (1–65535).',
    channelId: 'Channel ID or name',
    channelIdTip: 'Leave empty for the server default channel. Accepts a numeric channel ID, channel name, or path (e.g. Voice/Lobby; escape literal / as \\/).',
    channelIdPlaceholder: 'e.g. 12, Lobby, or Voice/Lobby',
    serverPassword: 'Server password',
    serverPasswordTip: 'Leave empty if the server does not require a password.',
    channelPassword: 'Channel password',
    channelPasswordTip: 'Password for the target channel; leave empty if none.',
  },
  voice: {
    heading: 'Voice & Wakeword',
    sttTitle: 'Speech-to-text (STT)',
    sttEnabled: 'Enable STT',
    sttEnabledTip: 'Transcribe channel speech to text; ignored when llm.omni_model is enabled.',
    sttProvider: 'STT provider',
    sttProviderTip: 'Currently openai-compatibility (works with whisper.cpp and OpenAI Whisper APIs).',
    sttBaseUrl: 'STT endpoint URL',
    sttBaseUrlTip: 'Local whisper.cpp server or remote OpenAI-compatible STT endpoint.',
    sttApiKey: 'STT API key',
    sttApiKeyTip: 'Leave empty for local services; set when required by an online provider.',
    sttModel: 'STT model',
    sttModelTip: 'Model field sent in requests; local whisper.cpp ignores this value.',
    sttLanguage: 'Language code',
    sttLanguageTip: 'ISO language code such as zh, en, ja, or ko.',
    wakewordTitle: 'Wakeword',
    wakewordEnabled: 'Enable wakeword',
    wakewordEnabledTip:
      'Requires STT or llm.omni_model to be enabled and the ONNX models placed in models/.',
    wakewordModel: 'Wakeword model file',
    wakewordModelTip: 'Filename inside models/ including the .onnx extension.',
    wakewordWindow: 'Wake window (seconds)',
    wakewordWindowTip: 'Seconds after activation during which follow-up speech needs no wakeword (1–300).',
    ttsTitle: 'Text-to-speech (TTS)',
    ttsEnabled: 'Enable voice replies',
    ttsEnabledTip: 'Synthesize assistant replies into speech and play them in the TeamSpeak channel.',
    ttsProvider: 'TTS provider',
    ttsProviderTip: 'Choose Xiaomi MiMo or a generic OpenAI-compatible TTS endpoint.',
    ttsProviders: {
      mimo: 'MiMo (mimo)',
      'openai-compatibility': 'OpenAI-compatible (openai-compatibility)',
    },
    ttsBaseUrl: 'TTS endpoint URL',
    ttsBaseUrlTip: 'Base URL for the text-to-speech service.',
    ttsApiKey: 'TTS API key',
    ttsApiKeyTip: 'Authentication key for the TTS endpoint; leave empty if not required.',
    ttsModel: 'TTS model',
    ttsModelTip: 'TTS model identifier such as mimo-v2.5-tts or gpt-4o-mini-tts.',
    ttsVoice: 'Voice ID',
    ttsVoiceTip: 'Target voice identifier such as mimo_default or alloy.',
    replayTitle: 'Voice replay',
    replayEnabled: 'Enable voice replay',
    replayEnabledTip: 'Buffer recent channel speech for !replay or tool playback (restart required on change).',
    replayWindow: 'Recording window (seconds)',
    replayWindowTip: 'Rolling audio buffer length in seconds (1–120).',
    replayCommands: 'Direct channel commands',
    replayCommandsTip: 'Chat prefixes that trigger instant voice replay.',
    replayCommandsPlaceholder: 'Type a command and press Enter, e.g. !replay',
  },
  webSearch: {
    heading: 'Web Search',
    provider: 'Search provider',
    providerTip: 'External backend used by the web_search tool (restart required on change).',
    providers: {
      exa: 'Exa (default; supports numResults and type)',
      parallel: 'Parallel (anonymous Fast mode; no API key required)',
    },
  },
  musicBackend: {
    heading: 'Music Backend',
    enabled: 'Enable music backend',
    enabledTip: 'When off, [music_backend] is omitted from settings.toml and music control is disabled.',
    backend: 'Backend type',
    backendTip: 'Select the control mechanism matching your deployed music bot.',
    backends: {
      ts3audiobot: 'TS3AudioBot (TeamSpeak private messages)',
      tsmusicbot: 'TSMusicBot (TeamSpeak private messages)',
      tsbot_backend: 'NeteaseTSBot (HTTP API)',
    },
    baseUrl: 'HTTP base URL',
    baseUrlTip: 'NeteaseTSBot HTTP service URL (or reverse-proxied /api prefix); required only for tsbot_backend.',
    baseUrlPlaceholder: 'http://127.0.0.1:8009',
    musicbotName: 'Music bot nickname',
    musicbotNameTip: 'Substring matched against the music bot nickname; its audio is excluded from STT and replay.',
  },
  imConnectors: {
    heading: 'IM Connectors',
    addTelegram: 'Add Telegram',
    addSatori: 'Add Satori',
    emptyText: 'Connect Telegram or Satori v1 bridges (QQ, WeChat, Discord) without a public webhook URL.',
    platformTelegram: 'Telegram',
    platformSatori: 'Satori',
    id: 'Connector ID',
    idTip: 'Globally unique identifier using ASCII letters, digits, "-" or "_".',
    enabled: 'Enabled',
    writable: 'Allow outbound sends',
    writableTip: 'Allow send_message tool delivery to allowed_chats; requires non-empty allowed_chats when enabled.',
    botToken: 'Bot token',
    botTokenTip: 'Telegram bot token from @BotFather (required when enabled).',
    apiBaseUrl: 'Telegram API base URL',
    apiBaseUrlTip: 'Defaults to https://api.telegram.org; must not embed credentials, queries, or fragments.',
    endpoint: 'Satori HTTP endpoint',
    endpointTip: 'Satori v1 HTTP base URL (e.g. http://127.0.0.1:5500/v1); derives ws(s)://.../events automatically.',
    token: 'Access token',
    tokenTip: 'Satori bridge authentication token (required when enabled).',
    satoriPlatform: 'Upstream platform filter',
    satoriPlatformTip: 'Optional upstream platform filter (e.g. qq); empty uses the first READY login.',
    satoriSelfId: 'Bot account ID filter',
    satoriSelfIdTip: 'Optional bot self ID filter; empty uses the first READY login.',
    allowedChats: 'Allowed chat IDs',
    allowedChatsTip: 'Chat allowlist; when both allowed_chats and allowed_users are empty, all inbound messages are denied.',
    allowedChatsPlaceholder: 'Type chat ID and press Enter',
    allowedUsers: 'Allowed user IDs',
    allowedUsersTip: 'Sender allowlist; when combined with allowed_chats, both must match.',
    allowedUsersPlaceholder: 'Type user ID and press Enter',
    triggerPrefixes: 'Group trigger prefixes',
    triggerPrefixesTip: 'Prefixes required in group chats; DMs, mentions, and direct replies need no prefix.',
    triggerPrefixesPlaceholder: 'Type prefix and press Enter, e.g. !claw',
    trustedUsers: 'Trusted user IDs',
    trustedUsersTip: 'Senders matching this list are evaluated with trusted_role (default "admin"); other admitted users use [default] from acl.toml.',
    trustedUsersPlaceholder: 'Type trusted user ID',
    trustedRole: 'Trusted user role',
    trustedRoleTip: 'Role inherited by trusted_users: "admin" or a [[roles]].name defined in acl.toml (default "admin").',
    trustedRolePlaceholder: 'admin',
  },
  mcpServers: {
    heading: 'MCP Servers',
    addLocal: 'Add Local MCP',
    addCloud: 'Add Cloud MCP',
    emptyText: 'Attach external MCP tools via local stdio commands or cloud HTTP endpoints, then grant access in acl.toml.',
    localBadge: 'Local (stdio)',
    cloudBadge: 'Cloud (HTTP)',
    derivedPrefixLabel: 'ACL prefix',
    name: 'Server name',
    nameTip: 'Globally unique 1–32 char ASCII identifier (letters, digits, "-", "_") used in mcp:<name>:*.',
    namePlaceholder: 'filesystem',
    description: 'Description',
    descriptionTip: 'Optional concise summary shown to the model in mcp_tools listings.',
    descriptionPlaceholder: 'Read local files under a specified directory',
    command: 'Launch command',
    commandTip: 'Single POSIX shell command supporting leading KEY=VAL env vars and quotes/escapes.',
    commandPlaceholder: 'npx -y @modelcontextprotocol/server-filesystem /tmp',
    url: 'Endpoint URL',
    urlTip: 'HTTP(S) endpoint (bare host auto-defaults to https://); server name is derived from hostname.',
    urlPlaceholder: 'https://mcp.example.com/mcp',
    clientId: 'OAuth client ID',
    clientIdTip: 'Optional OAuth 2.0 client_credentials ID; must be paired with client_secret or both left empty.',
    clientSecret: 'OAuth client secret',
    clientSecretTip: 'Optional OAuth 2.0 client_credentials secret; must be paired with client_id or both left empty.',
  },
  memorySchedule: {
    heading: 'Memory & Schedule',
    memoryEnabled: 'Enable persistent memory ([memory])',
    memoryEnabledTip: 'Exposes the memory tool backed by data/; cross-platform identity binding and editing others require memory:bind or [admin].',
    scheduleEnabled: 'Enable scheduled reminders ([schedule])',
    scheduleEnabledTip: 'Exposes the schedule tool backed by data/schedules.json; voice TTS reminders require schedule:tts or [admin].',
  },
  logging: {
    heading: 'Logging',
    fileLevel: 'File log level',
    fileLevelTip: 'Minimum severity written to log files.',
    levels: {
      trace: 'trace (most verbose)',
      debug: 'debug',
      info: 'info',
      warn: 'warn',
      error: 'error (errors only)',
    },
    maxLogDays: 'Log retention days',
    maxLogDaysTip: 'Log files older than this many days are pruned automatically (minimum 1).',
  },
  acl: {
    defaultHeading: 'Default Policy ([default])',
    defaultNote:
      'All 7 regular built-in tools are open to everyone by default (subject to settings.toml feature flags, with send_message limited to current-session replies for non-admins); moderation, sub-permissions, and MCP are denied by default.',
    denyTools: 'Denied regular tools (deny_tools)',
    denyToolsTip: 'Subtracted only from the 7 default regular tools; never blocks permissions granted by [admin] or [[roles]].',
    defaultExtraTools: 'Extra tools for everyone (extra_tools)',
    defaultExtraToolsTip: 'Restricted built-in capabilities or MCP patterns granted to all callers.',
    adminHeading: 'Admin ([admin])',
    adminNote:
      'Matching [admin] automatically grants all built-in tools and sub-permissions, cross-session messaging, cancelling any schedule, and target protection against non-admins. External MCP is NOT included by default and must be listed under extra_tools.',
    serverGroups: 'Server groups (server_groups)',
    serverGroupsTip: 'Case-insensitive Regular group names (e.g. Server Admin) or positive integer IDs (e.g. 6); Template and Query groups are ignored.',
    serverGroupsPlaceholder: 'Type group name or positive ID and press Enter, e.g. Server Admin or 6',
    channelGroups: 'Channel groups (channel_groups)',
    channelGroupsTip: 'Regular group names, positive integer IDs, or @default_channel_admin. When both server_groups and channel_groups are non-empty, both must match.',
    channelGroupsPlaceholder: 'Type group name, positive ID, or @default_channel_admin',
    uids: 'TeamSpeak UIDs (uids)',
    uidsTip: 'Matches callers directly by client UID regardless of group sync state; recommended alongside MCP grants.',
    uidsPlaceholder: 'Type TeamSpeak UID and press Enter',
    adminExtraTools: 'Admin extra permissions (extra_tools)',
    adminExtraToolsTip: '[admin] already includes every built-in tool; use extra_tools to grant external MCP patterns (mcp:*, mcp:<server>:*, or mcp:<server>:<raw_tool>).',
    rolesHeading: 'Custom Roles ([[roles]])',
    rolesNote:
      'Optional custom roles for channel admins, VIPs, or IM trusted_role targets. A role with empty server_groups, channel_groups, and uids matches no TeamSpeak caller directly but can still be referenced by IM trusted_role.',
    addRole: 'Add Role',
    addChannelAdminPreset: 'Add channel_admin preset',
    emptyRolesText: 'No custom roles defined. [default] and [admin] alone are sufficient for standard setups.',
    untitledRole: (index) => `Role #${index + 1}`,
    roleSummaryServer: (items) => `Server groups ${items.join(', ')}`,
    roleSummaryChannel: (items) => `Channel groups ${items.join(', ')}`,
    roleSummaryUids: (count) => `${count} ${count === 1 ? 'UID' : 'UIDs'}`,
    roleSummaryImOnly: 'No TS matchers (IM trusted_role only)',
    roleName: 'Role name (name)',
    roleNameTip: 'Required unique ASCII identifier ([A-Za-z0-9_-]); cannot be "admin" or "default" (case-insensitive).',
    roleNamePlaceholder: 'e.g. channel_admin',
    canTargetAdmins: 'Can target admins (can_target_admins)',
    canTargetAdminsTip: 'Allow kicking, banning, or moving members who match [admin].',
    allowTools: 'Allowed capabilities (allow_tools)',
    allowToolsTip: 'Matching roles are unioned; bare "*" and bare "mcp_tools" are invalid.',
    restrictedGroupLabel: 'Restricted built-in tools & sub-permissions',
    regularGroupLabel: 'Regular built-in tools (can re-grant items denied in [default].deny_tools)',
    builtinTools: {
      get_client_info: 'Get client info',
      music_control: 'Music control',
      web_search: 'Web search',
      web_fetch: 'Fetch web page',
      send_message: 'Send message (current-session reply for non-admins)',
      memory: 'Personal persistent memory',
      schedule: 'Personal text reminders',
      kick_client: 'Kick client',
      ban_client: 'Ban client',
      move_client: 'Move client to channel',
      poke_client: 'Poke client',
      voice_replay: 'Voice replay',
      'memory:bind': 'Cross-platform identity binding & editing others',
      'schedule:tts': 'Voice TTS scheduled reminders',
    },
    mcpAllPatternLabel: 'All configured MCP servers (mcp:*)',
    mcpSuggestionsLabel: 'MCP quick grants',
    customToolPlaceholder: 'mcp:*, mcp:<server>:*, or mcp:<server>:<raw_tool>',
    defaultChannelAdminAliasHint: 'Quick-add built-in alias',
  },
};

export function getCopy(locale: Locale): ConfigCopy {
  return locale === 'en' ? EN_COPY : ZH_COPY;
}

export function resolveLocale(docusaurusLocale: string): Locale {
  return docusaurusLocale.toLowerCase().startsWith('en') ? 'en' : 'zh';
}
