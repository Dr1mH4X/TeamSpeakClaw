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
    <img src="https://img.shields.io/badge/Telegram-OpenTeamSpeak-26A5E4?style=for-the-badge&logo=telegram&logoColor=white" alt="OpenTeamSpeak Telegram Group">
  </a>
</div>

<div align="center">
  <a href="https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/README.md">中文</a> · <a href="https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/README_EN.md">English</a> · Powered by <a href="https://github.com/Dr1mH4X/tsclient-rs">tsclient-rs</a> · Supports <a href="https://github.com/Dr1mH4X/tsclient-rs/blob/master/docs/open-protocol.md">OpenProtocol</a>
</div>

> ⚠️ Since v0.5.0, config files and `identity.json` are no longer compatible with older versions. Please refer to the latest [config templates](https://github.com/Dr1mH4X/TeamSpeakClaw/tree/main/examples) before upgrading.

TeamSpeakClaw is an LLM (Large Language Model) powered intelligent assistant for TeamSpeak.

It connects to your TeamSpeak server via a headless client, allowing users to interact with the server using natural language. Whether playing music, managing members, or querying information, simply speak in the channel and TSClaw will understand your intent and execute the corresponding actions. It can not only manage the server directly but also work seamlessly with other bots and plugins, providing a smooth voice server experience.

## Features

- **🧠 Natural Language Interaction**: No more memorizing complicated commands. Just say "play Jay Chou's song" or "kick that guy who just joined the channel".
- **🛡️ Layered Permission Control**: Everyday tools work out of the box while moderation and external MCP tools stay restricted by default; grant access by TeamSpeak server/channel group name (including the default channel admin alias) or UID, with safe built-in defaults even without an `acl.toml`.
- **🔌 Flexible Skill System**:
  - **Music Control**: Supports three external music bot backends: [TS3AudioBot](https://github.com/ZHANGTIANYAO1/TS3AudioBot-NetEaseCloudmusic-plugin), [TSMusicBot](https://github.com/ZHANGTIANYAO1/teamspeak-music-bot) or [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot).
  - **Server Administration**: Support for kick, poke, move user, etc.
  - **Information Query**: Get online user list/info, server status, etc.
  - **Voice Replay**: Replay the voice of a specified speaker or all channel members within the last 120 seconds.
  - **etc.**
- **📱 Multi-Platform IM Connectors**: Built-in Telegram Long Polling and Satori v1 protocol bridge (compatible with QQ, WeChat, Discord, etc.) with fault isolation, role-based `trusted_role` permissions, and fail-closed outbound gating
- **🤖 Broad Model Support**: Compatible with OpenAI API format, easily integrates with DeepSeek, Xiaomi Mimo, and various other LLMs.

## Documentation

 - [User & Developer Docs](http://tsclaw.dreamhax.cc/)

## Community

- [OpenTeamSpeak Community](https://t.me/+6SV537naGlg2NmRl)

## Acknowledgements

- [TS3AudioBot](https://github.com/Splamy/TS3AudioBot)
- [NetEaseCloudmusic-plugin](https://github.com/ZHANGTIANYAO1/TS3AudioBot-NetEaseCloudmusic-plugin)
- [TSMusicBot](https://github.com/ZHANGTIANYAO1/teamspeak-music-bot)
- [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot)
- [Satori Protocol](https://satori.chat/)

## Statement

This software is released under the [GNU Affero General Public License v3.0 only](https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/LICENSE).

openWakeWord pretrained models are licensed under [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/); models from the community model library are distributed under its site [commercial license](https://openwakeword.com/license). See [models/README.md](models/README.md).

![Alt](https://repobeats.axiom.co/api/embed/e20c0a7a0fb24465f50fb3882dadf4416456dd24.svg "Repobeats analytics image")
