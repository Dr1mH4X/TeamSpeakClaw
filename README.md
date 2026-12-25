<div align="center">
  <img alt="LOGO" src="https://tsclaw.dreamhax.cc/img/tsclaw-400.png" width="200" height="200" />
  <h1>TeamSpeakClaw</h1>

  <img src="https://count.getloli.com/get/@TeamSpeakClaw?theme=booru-lewd" alt=":name" /></p>
  
  <a href="https://github.com/Dr1mH4X/TeamSpeakClaw/actions">
    <img src="https://img.shields.io/github/actions/workflow/status/Dr1mH4X/TeamSpeakClaw/ci.yml?style=for-the-badge&label=Build" alt="TeamSpeakClaw Build Status">
  </a>

  <a href="https://github.com/Dr1mH4X/TeamSpeakClaw/releases">
    <img src="https://img.shields.io/github/v/release/Dr1mH4X/TeamSpeakClaw?style=for-the-badge&color=blue&label=Latest%20Release" alt="TeamSpeakClaw Latest Release">
  </a>

  <a href="https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/LICENSE">
    <img src="https://img.shields.io/badge/AGPL--3.0-red?style=for-the-badge" alt="License">
  </a>

  <img src="https://img.shields.io/badge/TeamSpeak-2580C3?style=for-the-badge&logo=teamspeak&logoColor=white" alt="TeamSpeak Support">

  <a href="https://t.me/+6SV537naGlg2NmRl">
    <img src="https://img.shields.io/badge/Telegram-OpenTeamSpeak-26A5E4?style=for-the-badge&logo=telegram&logoColor=white" alt="OpenTeamSpeak Telegram 群组">
  </a>
</div>

<div align="center">
  <a href="https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/README.md">中文</a> · <a href="https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/README_EN.md">English</a> · 由 <a href="https://github.com/Dr1mH4X/tsclient-rs">tsclient-rs</a> 驱动 · 已接入 <a href="https://github.com/Dr1mH4X/tsclient-rs/blob/master/docs/open-protocol.md">OpenProtocol</a>
</div>

> ⚠️ 自 v0.5.0 起，配置文件与 `identity.json` 不再兼容旧版本。升级前请参考最新的[配置模板](https://github.com/Dr1mH4X/TeamSpeakClaw/tree/main/examples)重新编写配置文件。



TeamSpeakClaw 是一个基于 LLM (大语言模型) 的 TeamSpeak 智能助手。

它通过无头客户端连接到您的 TeamSpeak 服务器，允许用户使用自然语言与服务器进行交互。无论是播放音乐、管理成员还是查询信息，您只需在频道中说出来，TSClaw 就会理解您的意图并自动执行相应的操作。它不仅能直接管理服务器，还能与其他机器人及其插件协同工作，为您提供无缝的语音服务器体验。

## 功能特性

- **🧠 自然语言交互**：告别繁琐的指令手册。直接说"播放周杰伦的歌"或"把那个刚进频道的人踢出去"。
- **🛡️ 细粒度权限控制**：内置强大的权限系统。您可以为不同的 TeamSpeak 服务器组/用户组配置特定的技能权限。
- **🔌 灵活的技能系统**：
    - **音乐控制**：支持三种外部音乐机器人后端：[TS3AudioBot](https://github.com/ZHANGTIANYAO1/TS3AudioBot-NetEaseCloudmusic-plugin)、[TSMusicBot](https://github.com/ZHANGTIANYAO1/teamspeak-music-bot)、[NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot)。
    - **服务器管理**：支持踢出 (Kick)、戳一戳 (Poke)、移动用户等操作。
    - **信息查询**：获取在线用户列表/信息、服务器状态等。
    - **语音回放**：回放120秒内指定说话人/所有频道内成员的语音。
    - **etc.**
- **📱 多平台 IM 连接器**：内置 Telegram Long Polling 与 Satori v1 协议桥（兼容 QQ/微信/Discord 等），支持故障隔离、显式 ACL 映射与 fail-closed 出站门控
- **🤖 广泛的模型支持**：兼容 OpenAI 接口格式，轻松接入 DeepSeek、Xiaomi Mimo 等多种大模型。

## 文档

 - [用户 & 开发者文档](http://tsclaw.dreamhax.cc/)

## 社区

- [OpenTeamSpeak Telegram 群组](https://t.me/+6SV537naGlg2NmRl) — FlSpeak 与 TeamSpeakClaw 交流及正式版发版通知。

## 致谢

- [TS3AudioBot](https://github.com/Splamy/TS3AudioBot)
- [NetEaseCloudmusic-plugin](https://github.com/ZHANGTIANYAO1/TS3AudioBot-NetEaseCloudmusic-plugin)
- [TSMusicBot](https://github.com/ZHANGTIANYAO1/teamspeak-music-bot)
- [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot)
- [Satori Protocol](https://satori.chat/)

## 声明

本软件使用 [GNU Affero General Public License v3.0 only](https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/LICENSE) 开源

openWakeWord 预训练模型采用 [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/)，社区模型库下载的模型按其站点[商业许可](https://openwakeword.com/license)条款分发，详见 [models/README.md](models/README.md)。

![Alt](https://repobeats.axiom.co/api/embed/e20c0a7a0fb24465f50fb3882dadf4416456dd24.svg "Repobeats analytics image")
