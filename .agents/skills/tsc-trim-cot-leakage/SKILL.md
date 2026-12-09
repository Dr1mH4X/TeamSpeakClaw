---
name: tsc-trim-cot-leakage
description: 审计或清理文档、代码注释与决策记录中的会话思维链泄漏（审计代号、之前/不再/这一版等时间指代、评审对话、辩解式注释、含糊对冲）时使用。
---

# 清理思维链泄漏

上位写作判据见 [docs/AGENTS.md](../../../docs/AGENTS.md) 与 [.agents/notes/AGENTS.md](../../notes/AGENTS.md)。核心判据只有一条：**仅凭当前 `HEAD` 仓库内容（不看聊天记录、PR 评审或草稿），读者能否解析每一处引用并验证每一句断言？**

## 工作流步骤

1. **划定范围**：覆盖 `src/` 注释、`docs/`（排除已冻结的 `.agents/notes/archived/`；`docs/release/` 按 [发版说明规则](../../../docs/release/AGENTS.md) 单独核对；`website/i18n/` 随中文源文同步）、活跃 `.agents/notes/`。
2. **定位并改写八类泄漏**：
   - **会话代号**（`decision 7`、`audit C2`、`plan §1.4`）：改为仓库内文档/代码引用或直接陈述结论。
   - **PR/分支视角**（「本 PR 新增」「后续 PR」）：改为当前已交付机制，未做事项转 `TODO` 或 Issue 号。
   - **变更叙事与版本指代**（「之前」「不再」「本轮」「这一版」）：架构与注释统一改为现在时事实或反事实回归条件（「缺少 X 时会导致 Y」）。
   - **评审对话与自证辩解**（「按评审意见」「这样写是安全的，因为…」）：删去对话痕迹，只留使代码成立的不变量。
   - **控制流复述与含糊对冲**（「先做 X 再做 Y」「目前应该够用」）：删去字面复述，对冲改为明确边界常量或 `TODO`。
   - **混杂工作语言**：清理中文文档里未翻译的英文草稿残片。
3. **保留合法引用**：Issue/PR 编号（`#109`）、`#[allow(..., reason = "...")]` 的豁免原因、实测基准数据、运行期新旧连接状态词、外部 RFC/上游文档及 `proposed` 笔记内部选项代号均属合法内容，不得误删。
4. **核对事实守恒**：逐段确认清理后未丢失限制条件、未将假设强化为既成事实，再跑静态门禁验证链接与骨架。

## 验证命令

```sh
grep -rnE "\((decision|ruling|audit) ?[0-9A-Z]|设计稿 ?§|plan ?§" docs/ src/ .agents/notes/implemented/ .agents/notes/proposed/
grep -rnE "之前|不再|曾经|本轮|本批|这一版|第 ?[0-9]+ ?稿|目前应该|大概率|评审|reviewer" docs/ src/ .agents/notes/implemented/ .agents/notes/proposed/
cargo test --test repo_rules --locked
```

## 报告要求

给出扫描范围、各探针命中与保留/改写/删除判定理由、被改写事实的落点位置，以及未触动的模型可见运行期文案。
