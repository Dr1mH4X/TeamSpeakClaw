use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_text(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn collect_files_with_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    if !dir.exists() {
        return;
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to list {}: {err}", dir.display()))
        .map(|entry| entry.expect("valid dir entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files_with_ext(&path, ext, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some(ext) {
            out.push(path);
        }
    }
}

fn strip_fenced_code_blocks(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut in_fence = false;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            out.push('\n');
            continue;
        }
        if !in_fence {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

fn extract_markdown_links(stripped_markdown: &str) -> Vec<String> {
    let mut links = Vec::new();
    for line in stripped_markdown.lines() {
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                i += 1;
                while i < bytes.len() && bytes[i] != b'`' {
                    i += 1;
                }
                i += 1;
                continue;
            }
            if bytes[i] == b']' && bytes.get(i + 1) == Some(&b'(') {
                let start = i + 2;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b')' {
                    end += 1;
                }
                if end < bytes.len() {
                    let target = line[start..end].trim();
                    if !target.is_empty() {
                        links.push(target.to_string());
                    }
                    i = end + 1;
                    continue;
                }
            }
            i += 1;
        }
    }
    links
}

fn has_file_line_reference(line: &str) -> Option<String> {
    const EXTS: &[&str] = &[
        ".rs:", ".toml:", ".yml:", ".yaml:", ".md:", ".ts:", ".tsx:", ".json:",
    ];
    for ext in EXTS {
        let mut search_from = 0;
        while let Some(pos) = line[search_from..].find(ext) {
            let abs_pos = search_from + pos;
            let after = &line[abs_pos + ext.len()..];
            let digit_len = after.bytes().take_while(|b| b.is_ascii_digit()).count();
            let before = &line[..abs_pos];
            let is_url = before.ends_with("http")
                || before.contains("http://")
                || before.contains("https://")
                || before.ends_with("127.0.0.1");
            if digit_len > 0 && !is_url {
                let token_start = before
                    .rfind(|c: char| {
                        !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.'))
                    })
                    .map_or(0, |idx| idx + 1);
                let candidate = &line[token_start..abs_pos + ext.len() + digit_len];
                if !candidate.starts_with('.')
                    || candidate.starts_with("./")
                    || candidate.starts_with("../")
                {
                    return Some(candidate.to_string());
                }
            }
            search_from = abs_pos + ext.len();
        }
    }
    None
}

fn contains_emoji(text: &str) -> Option<char> {
    text.chars().find(|&ch| {
        ('\u{1F300}'..='\u{1FAFF}').contains(&ch) || ('\u{2600}'..='\u{27BF}').contains(&ch)
    })
}

fn parse_yyyy_mm_dd(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
}

#[test]
fn handwritten_rust_forbids_allow_attributes_and_standalone_test_files() {
    let root = repo_root();
    let mut rs_files = Vec::new();
    collect_files_with_ext(&root.join("src"), "rs", &mut rs_files);
    collect_files_with_ext(&root.join("tests"), "rs", &mut rs_files);

    for file in &rs_files {
        let rel_path = rel(&root, file);
        if rel_path.starts_with("src/") {
            let file_name = file.file_name().and_then(|s| s.to_str()).unwrap_or("");
            assert!(
                file_name != "tests.rs" && !file_name.ends_with("_test.rs"),
                "{rel_path}: unit tests must live inline inside implementation modules (`#[cfg(test)] mod tests`), not standalone test files"
            );
        }

        let content = read_text(file);
        let allow_needle_a = ["#[", "allow("].concat();
        let allow_needle_b = ["#![", "allow("].concat();
        let count = content
            .lines()
            .filter(|line| {
                let trimmed = line.trim_start();
                trimmed.starts_with(&allow_needle_a) || trimmed.starts_with(&allow_needle_b)
            })
            .count();
        if rel_path == "src/adapter/headless.rs" {
            assert!(
                count <= 1 && content.contains("tonic::include_proto!(\"tsbot.voice.v1\")"),
                "{rel_path}: at most one allow attribute is permitted around tonic::include_proto!, found {count}"
            );
        } else {
            assert_eq!(
                count, 0,
                "{rel_path}: warning suppression via allow attributes is forbidden; fix the root cause instead"
            );
        }
    }
}

fn production_code(rust_source: &str) -> &str {
    rust_source
        .split("\n#[cfg(test)]\nmod tests")
        .next()
        .unwrap_or(rust_source)
}

#[test]
fn architectural_boundaries_and_single_entry_points_hold() {
    let root = repo_root();

    // 1. main.rs 只做装配与信号收尾，不直接触碰底层协议客户端或路由子模块细节
    let main_rs = read_text(&root.join("src/main.rs"));
    for forbidden in [
        "tsclient_rs",
        "reqwest",
        "tonic",
        "tokio_tungstenite",
        "crate::router::",
    ] {
        assert!(
            !main_rs.contains(forbidden),
            "src/main.rs must remain pure wiring and not depend directly on `{forbidden}`"
        );
    }

    // 2. 路由层不管理连接建立与外层重连生命周期
    let mut router_files = Vec::new();
    collect_files_with_ext(&root.join("src/router"), "rs", &mut router_files);
    router_files.push(root.join("src/router.rs"));
    for file in &router_files {
        let rel_path = rel(&root, file);
        let raw = read_text(file);
        let prod_code = production_code(&raw);
        for forbidden in [
            "TsAdapter::connect",
            "start_connectors",
            "TelegramConnector::start",
            "SatoriConnector::start",
            "ReconnectOptions",
            "ReconnectState",
            "run_retry_loop",
        ] {
            assert!(
                !prod_code.contains(forbidden),
                "{rel_path}: router layer must not own connection/reconnect lifecycle (`{forbidden}`)"
            );
        }
    }

    // 3. TS 文本发送、音频发送、全局 tracing 初始化与语音桥文本接管各自单一入口
    let mut src_files = Vec::new();
    collect_files_with_ext(&root.join("src"), "rs", &mut src_files);
    let mut text_takeover_callers = BTreeSet::new();
    for file in &src_files {
        let rel_path = rel(&root, file);
        let raw = read_text(file);
        let prod_code = production_code(&raw);

        for raw_ts_send in [
            ".send_private_message(",
            ".send_channel_message(",
            ".send_server_message(",
        ] {
            if prod_code.contains(raw_ts_send) {
                assert_eq!(
                    rel_path, "src/adapter/headless/text_util.rs",
                    "{rel_path}: TeamSpeak text sending must go through text_util::send_text_message(), found `{raw_ts_send}`"
                );
            }
        }

        if prod_code.contains(".send_voice(") {
            assert_eq!(
                rel_path, "src/adapter/headless/actor.rs",
                "{rel_path}: outbound TeamSpeak voice frames must go through actor::ts3_actor pacer"
            );
        }

        if prod_code.contains("tracing_subscriber::registry()")
            && (prod_code.contains(".init()") || prod_code.contains(".try_init()"))
        {
            assert_eq!(
                rel_path, "src/log.rs",
                "{rel_path}: global tracing subscriber must only be installed once in src/log.rs"
            );
        }

        if prod_code.contains("should_route_text_through_bridge(") {
            text_takeover_callers.insert(rel_path.clone());
        }
    }
    assert!(
        text_takeover_callers.contains("src/adapter/headless.rs")
            && text_takeover_callers.contains("src/router/ts_router.rs")
            && text_takeover_callers.len() == 2,
        "should_route_text_through_bridge must be defined in src/adapter/headless.rs and called only in src/router/ts_router.rs, got {text_takeover_callers:?}"
    );

    // 4. 进程内 gRPC 语音桥只绑定回环地址；提示词不作为配置文件暴露
    let headless_rs = read_text(&root.join("src/adapter/headless.rs"));
    assert!(
        headless_rs.contains("pub const INTERNAL_GRPC_ADDR: &str = \"127.0.0.1:"),
        "INTERNAL_GRPC_ADDR must bind loopback 127.0.0.1 only"
    );
    assert!(
        !root.join("examples/config/prompts.toml").exists()
            && !root.join("src/config/prompts.rs").exists(),
        "system and TTS prompts are compile-time constants in src/prompt/, not config files"
    );
}

#[test]
fn markdown_docs_resolve_relative_links_and_ban_file_line_and_emoji() {
    let root = repo_root();
    let mut md_files = vec![
        root.join("AGENTS.md"),
        root.join("CONTRIBUTING.md"),
        root.join("src/config/AGENTS.md"),
        root.join("website/AGENTS.md"),
        root.join(".agents/notes/AGENTS.md"),
        root.join(".agents/notes/implemented/AGENTS.md"),
        root.join(".agents/notes/archived/AGENTS.md"),
    ];
    collect_files_with_ext(&root.join("docs"), "md", &mut md_files);
    collect_files_with_ext(&root.join(".agents/skills"), "md", &mut md_files);
    collect_files_with_ext(&root.join(".agents/notes/implemented"), "md", &mut md_files);
    collect_files_with_ext(&root.join(".agents/notes/proposed"), "md", &mut md_files);
    collect_files_with_ext(&root.join(".agents/notes/rejected"), "md", &mut md_files);
    md_files.sort();
    md_files.dedup();

    for file in &md_files {
        let rel_path = rel(&root, file);
        let content = read_text(file);
        if let Some(emoji) = contains_emoji(&content) {
            panic!("{rel_path}: emoji `{emoji}` is forbidden in repository documentation");
        }

        let stripped = strip_fenced_code_blocks(&content);
        for (line_no, line) in stripped.lines().enumerate() {
            if let Some(hit) = has_file_line_reference(line) {
                panic!(
                    "{rel_path}:{}: file:line reference `{hit}` is forbidden; cite module path + symbol instead",
                    line_no + 1
                );
            }
        }

        let parent = file.parent().expect("file has parent dir");
        for target in extract_markdown_links(&stripped) {
            if target.starts_with("http://")
                || target.starts_with("https://")
                || target.starts_with("mailto:")
                || target.starts_with('#')
            {
                continue;
            }
            assert!(
                !target.starts_with('/'),
                "{rel_path}: link `{target}` must be relative, not root-anchored"
            );
            let path_part = target.split('#').next().unwrap_or("");
            if path_part.is_empty() || path_part.contains('<') || path_part.contains('{') {
                continue;
            }
            let resolved = parent.join(path_part);
            assert!(
                resolved.exists(),
                "{rel_path}: broken relative Markdown link `{target}` (resolved to {})",
                resolved.display()
            );
        }
    }
}

#[test]
fn subsystem_docs_match_architecture_index_and_four_section_order() {
    let root = repo_root();
    let arch_md = strip_fenced_code_blocks(&read_text(&root.join("docs/architecture.md")));
    let indexed_subsystems: BTreeSet<String> = extract_markdown_links(&arch_md)
        .into_iter()
        .filter_map(|link| {
            let clean = link.split('#').next().unwrap_or("");
            clean
                .strip_prefix("subsystems/")
                .filter(|name| *name != "AGENTS.md")
                .map(str::to_string)
        })
        .collect();

    let mut subsystem_files = Vec::new();
    collect_files_with_ext(&root.join("docs/subsystems"), "md", &mut subsystem_files);
    let actual_subsystems: BTreeSet<String> = subsystem_files
        .iter()
        .filter_map(|path| path.file_name().and_then(|s| s.to_str()))
        .filter(|name| *name != "AGENTS.md")
        .map(str::to_string)
        .collect();

    assert_eq!(
        indexed_subsystems, actual_subsystems,
        "docs/architecture.md subsystem table drifted from docs/subsystems/*.md"
    );

    for file in &subsystem_files {
        if file.file_name().and_then(|s| s.to_str()) == Some("AGENTS.md") {
            continue;
        }
        let rel_path = rel(&root, file);
        let stripped = strip_fenced_code_blocks(&read_text(file));
        let h2s: Vec<&str> = stripped
            .lines()
            .filter(|line| line.starts_with("## "))
            .collect();
        let valid = h2s == ["## 职责", "## 关键路径与序列", "## 不变量"]
            || h2s == ["## 职责", "## 关键路径与序列", "## 不变量", "## 相关决策"];
        assert!(
            valid,
            "{rel_path}: subsystem doc must have exact H2 order [职责, 关键路径与序列, 不变量, (可选) 相关决策], got {h2s:?}"
        );
        if let Some(tail) = stripped.split("## 相关决策").nth(1) {
            let trimmed = tail.trim();
            assert!(
                !trimmed.is_empty() && trimmed != "无" && trimmed.contains("]("),
                "{rel_path}: `## 相关决策` must link to notes or be omitted entirely"
            );
        }
    }
}

#[test]
fn skills_have_valid_ascii_frontmatter_and_required_sections() {
    let root = repo_root();
    let skills_root = root.join(".agents/skills");
    let mut skill_files = Vec::new();
    collect_files_with_ext(&skills_root, "md", &mut skill_files);

    for file in &skill_files {
        if file.file_name().and_then(|s| s.to_str()) == Some("AGENTS.md") {
            continue;
        }
        let rel_path = rel(&root, file);
        assert_eq!(
            file.file_name().and_then(|s| s.to_str()),
            Some("SKILL.md"),
            "{rel_path}: skill definition file must be named SKILL.md"
        );
        let dir_name = file
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .expect("skill directory name");
        assert!(
            dir_name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{rel_path}: skill directory `{dir_name}` must be lowercase ASCII kebab-case"
        );

        let content = read_text(file);
        let rest = content
            .strip_prefix("---\n")
            .unwrap_or_else(|| panic!("{rel_path}: missing YAML frontmatter"));
        let (frontmatter, body) = rest
            .split_once("\n---\n")
            .unwrap_or_else(|| panic!("{rel_path}: unterminated YAML frontmatter"));
        let fm_lines: Vec<&str> = frontmatter.lines().collect();
        assert_eq!(
            fm_lines.len(),
            2,
            "{rel_path}: SKILL.md frontmatter must have exact two fields: name and description"
        );
        let name = fm_lines[0]
            .strip_prefix("name:")
            .map(str::trim)
            .unwrap_or_else(|| panic!("{rel_path}: first frontmatter field must be `name:`"));
        let desc = fm_lines[1]
            .strip_prefix("description:")
            .map(str::trim)
            .unwrap_or_else(|| {
                panic!("{rel_path}: second frontmatter field must be `description:`")
            });
        assert_eq!(
            name, dir_name,
            "{rel_path}: frontmatter name `{name}` must match directory `{dir_name}`"
        );
        assert!(
            !desc.is_empty(),
            "{rel_path}: frontmatter description must not be empty"
        );

        let stripped_body = strip_fenced_code_blocks(body);
        let mut last_idx = 0;
        for required_h2 in ["## 工作流步骤", "## 验证命令", "## 报告要求"] {
            let pos = stripped_body[last_idx..]
                .find(required_h2)
                .unwrap_or_else(|| {
                    panic!("{rel_path}: missing or out-of-order section `{required_h2}`")
                });
            last_idx += pos + required_h2.len();
        }
    }
}

#[test]
fn agent_notes_obey_path_taxonomy_status_skeleton_and_root_links() {
    let root = repo_root();
    let notes_root = root.join(".agents/notes");
    assert!(
        !notes_root.join("INDEX.md").exists(),
        ".agents/notes/INDEX.md is forbidden; the directory tree is the index"
    );

    const CLASSES: &[&str] = &[
        "feature",
        "bug-fix",
        "simplification",
        "architecture",
        "process",
        "testing",
    ];

    for lifecycle in ["proposed", "implemented", "rejected", "archived"] {
        let lc_dir = notes_root.join(lifecycle);
        let mut files = Vec::new();
        collect_files_with_ext(&lc_dir, "md", &mut files);
        for file in files {
            if file.file_name().and_then(|s| s.to_str()) == Some("AGENTS.md") {
                continue;
            }
            let rel_note = rel(&notes_root, &file);
            let parts: Vec<&str> = rel_note.split('/').collect();
            assert_eq!(
                parts.len(),
                3,
                ".agents/notes/{rel_note}: note path must be `{lifecycle}/<class>/YYYY-MM-DD-<slug>.md`"
            );
            assert!(
                CLASSES.contains(&parts[1]),
                ".agents/notes/{rel_note}: unknown note class `{}`",
                parts[1]
            );
            let filename = parts[2];
            assert!(
                filename.len() > 14
                    && parse_yyyy_mm_dd(&filename[..10])
                    && filename.as_bytes()[10] == b'-',
                ".agents/notes/{rel_note}: filename must start with `YYYY-MM-DD-`"
            );

            let content = read_text(&file);
            let lines: Vec<&str> = content.lines().collect();
            assert!(
                lines.len() >= 5,
                ".agents/notes/{rel_note}: note is too short"
            );
            assert!(
                lines[0].starts_with("# Agent Note: ")
                    && !lines[0]["# Agent Note: ".len()..].trim().is_empty(),
                ".agents/notes/{rel_note}: line 1 must be `# Agent Note: <标题>`"
            );
            assert!(
                lines[1].is_empty(),
                ".agents/notes/{rel_note}: line 2 must be blank"
            );

            if lifecycle == "archived" {
                assert_eq!(
                    lines[2], "Status: implemented",
                    ".agents/notes/{rel_note}: archived note must keep `Status: implemented` on line 3"
                );
                let archived_date = lines[3].strip_prefix("Archived: ").unwrap_or_else(|| {
                    panic!(".agents/notes/{rel_note}: line 4 must be `Archived: YYYY-MM-DD`")
                });
                assert!(
                    parse_yyyy_mm_dd(archived_date),
                    ".agents/notes/{rel_note}: invalid Archived date `{archived_date}`"
                );
                continue;
            }

            match lifecycle {
                "proposed" => assert_eq!(
                    lines[2], "Status: proposed",
                    ".agents/notes/{rel_note}: line 3 must be exact `Status: proposed`"
                ),
                "implemented" => assert_eq!(
                    lines[2], "Status: implemented",
                    ".agents/notes/{rel_note}: line 3 must be exact `Status: implemented` (no trailing prose)"
                ),
                "rejected" => {
                    let reason = lines[2]
                        .strip_prefix("Status: rejected — ")
                        .unwrap_or_else(|| {
                            panic!(
                                ".agents/notes/{rel_note}: line 3 must be `Status: rejected — <reason>`"
                            )
                        });
                    assert!(
                        !reason.trim().is_empty(),
                        ".agents/notes/{rel_note}: rejected note must state a non-empty reason"
                    );
                }
                _ => unreachable!(),
            }

            let stripped = strip_fenced_code_blocks(&content);
            let h2s: Vec<&str> = stripped.lines().filter(|l| l.starts_with("## ")).collect();
            assert_eq!(
                h2s.first().copied(),
                Some("## Problem"),
                ".agents/notes/{rel_note}: first H2 must be `## Problem`"
            );
            for h2 in &h2s {
                assert!(
                    !h2.contains("Review") && !h2.contains("评审"),
                    ".agents/notes/{rel_note}: review-narration heading `{h2}` is CoT leakage"
                );
            }

            if lifecycle == "implemented" {
                for banned in ["## Proposal", "## Plan", "## Acceptance criteria"] {
                    assert!(
                        !h2s.contains(&banned),
                        ".agents/notes/{rel_note}: implemented note must not contain spec heading `{banned}`"
                    );
                }
                let mut cursor = 0;
                for req in [
                    "## Problem",
                    "## Decision",
                    "## Alternatives considered",
                    "## Consequences",
                ] {
                    let pos = h2s[cursor..].iter().position(|&h| h == req).unwrap_or_else(|| {
                        panic!(".agents/notes/{rel_note}: missing or out-of-order `{req}` in {h2s:?}")
                    });
                    cursor += pos + 1;
                }
            } else if lifecycle == "proposed" {
                assert!(
                    !h2s.contains(&"## Decision"),
                    ".agents/notes/{rel_note}: proposed note must use `## Proposal`, not `## Decision`"
                );
                let mut cursor = 0;
                for req in [
                    "## Problem",
                    "## Proposal",
                    "## Alternatives considered",
                    "## Acceptance criteria",
                    "## Risks",
                ] {
                    let pos = h2s[cursor..].iter().position(|&h| h == req).unwrap_or_else(|| {
                        panic!(".agents/notes/{rel_note}: missing or out-of-order `{req}` in {h2s:?}")
                    });
                    cursor += pos + 1;
                }
            }

            for link in extract_markdown_links(&stripped) {
                if link.contains("2026-") && !link.starts_with("http") {
                    assert!(
                        link.starts_with("../../"),
                        ".agents/notes/{rel_note}: cross-note link `{link}` must be rooted via `../../<lifecycle>/<class>/...`"
                    );
                }
            }
        }
    }
}

#[test]
fn release_notes_are_user_facing_and_obey_format_and_banned_terms() {
    let root = repo_root();
    let mut release_files = Vec::new();
    collect_files_with_ext(&root.join("docs/release"), "md", &mut release_files);

    const EN_H2: &[&str] = &[
        "## Added",
        "## Fixed",
        "## Improved",
        "## Other",
        "## Upgrade Notes",
    ];
    const ZH_H2: &[&str] = &["## 新增", "## 修复", "## 优化", "## 其他", "## 升级注意"];
    const BANNED_DEIXIS_AND_FILLER: &[&str] = &[
        "这一版",
        "本版本",
        "本版",
        "本次更新",
        "此次更新",
        "在这个版本中",
        "无需用户额外操作",
        "所有改动向后兼容",
    ];
    const BANNED_PLUMBING_JARGON: &[&str] = &[
        "接线", "落盘", "补齐", "兜底", "收拢", "承接", "钻取", "降载", "遥测", "解耦", "规整",
        "泛洪", "变通",
    ];
    const BANNED_INTERNAL_CODE_TOKENS: &[&str] =
        &["src/", ".rs", ".agents/", "docs/release/", "::"];

    fn validate_block(
        rel_path: &str,
        version: &str,
        block: &str,
        allowed_h2: &[&str],
        upgrade_heading: &str,
        label: &str,
    ) -> (String, Vec<usize>) {
        let first_line = block.lines().next().unwrap_or("");
        let expected_prefix = format!("# {version} (");
        assert!(
            first_line.starts_with(&expected_prefix),
            "{rel_path}: {label} line 1 must start with `{expected_prefix}YYYY-MM-DD): <summary>`, got `{first_line}`"
        );
        let after_prefix = &first_line[expected_prefix.len()..];
        assert!(
            after_prefix.len() > 13
                && parse_yyyy_mm_dd(&after_prefix[..10])
                && after_prefix[10..].starts_with("): ")
                && !after_prefix[13..].trim().is_empty(),
            "{rel_path}: invalid {label} heading date/summary in `{first_line}`"
        );
        let date = after_prefix[..10].to_string();

        let h2s: Vec<&str> = block
            .lines()
            .filter(|line| line.starts_with("## "))
            .collect();
        assert!(
            !h2s.is_empty(),
            "{rel_path}: {label} block must have at least one category section"
        );
        let mut prev_pos = None;
        let mut has_change_category = false;
        let mut positions = Vec::new();
        for h2 in &h2s {
            let pos = allowed_h2
                .iter()
                .position(|allowed| allowed == h2)
                .unwrap_or_else(|| panic!("{rel_path}: disallowed {label} heading `{h2}`"));
            if pos < 4 {
                has_change_category = true;
            }
            if let Some(prev) = prev_pos {
                assert!(
                    pos > prev,
                    "{rel_path}: {label} section `{h2}` is duplicated or out of order ({h2s:?})"
                );
            }
            prev_pos = Some(pos);
            positions.push(pos);
        }
        assert!(
            has_change_category,
            "{rel_path}: {label} block must include at least one change category"
        );

        if let Some(after_upgrade) = block
            .split(upgrade_heading)
            .nth(1)
            .and_then(|rest| rest.split_once('\n').map(|(_, body)| body))
        {
            let body_before_next_h2 = after_upgrade.split("\n## ").next().unwrap_or("");
            let section_body = body_before_next_h2
                .lines()
                .filter(|line| !line.trim_start().starts_with("**Full Changelog**:"))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();
            assert!(
                !section_body.is_empty()
                    && section_body != "无"
                    && section_body != "- 无"
                    && !section_body.eq_ignore_ascii_case("none")
                    && !section_body.eq_ignore_ascii_case("- none"),
                "{rel_path}: omit `{upgrade_heading}` entirely when no user action is required"
            );
        }

        (date, positions)
    }

    for file in &release_files {
        let filename = file.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if filename == "AGENTS.md" {
            continue;
        }
        let rel_path = rel(&root, file);
        let tag = filename
            .strip_suffix(".md")
            .expect("release file ends with .md");
        let version = tag
            .strip_prefix('v')
            .unwrap_or_else(|| panic!("{rel_path}: release file must be named `v<semver>.md`"));

        let content = read_text(file);
        let stripped = strip_fenced_code_blocks(&content);
        let mut blocks = Vec::new();
        let mut current = Vec::new();
        for line in stripped.lines() {
            if line.trim() == "---" {
                let chunk = current.join("\n").trim().to_string();
                if !chunk.is_empty() {
                    blocks.push(chunk);
                }
                current.clear();
            } else {
                current.push(line);
            }
        }
        let tail = current.join("\n").trim().to_string();
        if !tail.is_empty() {
            blocks.push(tail);
        }
        assert!(
            matches!(blocks.len(), 1 | 2),
            "{rel_path}: release note must contain 1 legacy block or 2 bilingual blocks separated by `---`, found {}",
            blocks.len()
        );

        if blocks.len() == 1 {
            let uses_en = blocks[0].lines().any(|l| EN_H2.contains(&l.trim()));
            if uses_en {
                validate_block(
                    &rel_path,
                    version,
                    &blocks[0],
                    EN_H2,
                    "## Upgrade Notes",
                    "English",
                );
            } else {
                validate_block(
                    &rel_path,
                    version,
                    &blocks[0],
                    ZH_H2,
                    "## 升级注意",
                    "Chinese",
                );
            }
        } else {
            let (en_date, en_pos) = validate_block(
                &rel_path,
                version,
                &blocks[0],
                EN_H2,
                "## Upgrade Notes",
                "English",
            );
            let (zh_date, zh_pos) = validate_block(
                &rel_path,
                version,
                &blocks[1],
                ZH_H2,
                "## 升级注意",
                "Chinese",
            );
            assert_eq!(
                en_date, zh_date,
                "{rel_path}: English and Chinese block dates must match"
            );
            assert_eq!(
                en_pos, zh_pos,
                "{rel_path}: English and Chinese blocks must contain matching sections in order"
            );
        }

        for banned in BANNED_DEIXIS_AND_FILLER {
            assert!(
                !content.contains(banned),
                "{rel_path}: user-facing release note must not contain filler `{banned}`"
            );
        }
        for jargon in BANNED_PLUMBING_JARGON {
            assert!(
                !content.contains(jargon),
                "{rel_path}: user-facing release note must not contain internal engineering jargon `{jargon}`"
            );
        }
        for code_tok in BANNED_INTERNAL_CODE_TOKENS {
            assert!(
                !content.contains(code_tok),
                "{rel_path}: user-facing release note must not expose internal source/repo path or symbol `{code_tok}`"
            );
        }
    }
}

#[test]
fn website_bilingual_docs_stay_structurally_mirrored() {
    let root = repo_root();
    assert!(
        root.join("website/bun.lock").exists(),
        "website/bun.lock must exist"
    );
    for stale_lock in [
        "website/package-lock.json",
        "website/pnpm-lock.yaml",
        "website/pnpm-workspace.yaml",
    ] {
        assert!(
            !root.join(stale_lock).exists(),
            "website uses bun exclusively; stale {stale_lock} must not exist"
        );
    }

    let zh_dir = root.join("website/docs");
    let en_dir = root.join("website/i18n/en/docusaurus-plugin-content-docs/current");
    let mut zh_files = Vec::new();
    let mut en_files = Vec::new();
    collect_files_with_ext(&zh_dir, "md", &mut zh_files);
    collect_files_with_ext(&en_dir, "md", &mut en_files);

    let zh_rels: BTreeSet<String> = zh_files.iter().map(|p| rel(&zh_dir, p)).collect();
    let en_rels: BTreeSet<String> = en_files.iter().map(|p| rel(&en_dir, p)).collect();
    assert_eq!(
        zh_rels, en_rels,
        "website/docs and English i18n mirror file sets diverged"
    );

    for rel_doc in zh_rels {
        let zh_text = read_text(&zh_dir.join(&rel_doc));
        let en_text = read_text(&en_dir.join(&rel_doc));

        let zh_lines: Vec<&str> = zh_text.lines().collect();
        let en_lines: Vec<&str> = en_text.lines().collect();
        assert_eq!(
            zh_lines.len(),
            en_lines.len(),
            "website mirror `{rel_doc}` line count diverged (zh={}, en={})",
            zh_lines.len(),
            en_lines.len()
        );

        let heading_levels = |text: &str| -> Vec<usize> {
            strip_fenced_code_blocks(text)
                .lines()
                .filter_map(|line| {
                    let hashes = line.bytes().take_while(|&b| b == b'#').count();
                    (hashes > 0 && line.as_bytes().get(hashes) == Some(&b' ')).then_some(hashes)
                })
                .collect()
        };
        assert_eq!(
            heading_levels(&zh_text),
            heading_levels(&en_text),
            "website mirror `{rel_doc}` heading hierarchy diverged"
        );

        let fence_count = |lines: &[&str]| {
            lines
                .iter()
                .filter(|line| line.trim_start().starts_with("```"))
                .count()
        };
        assert_eq!(
            fence_count(&zh_lines),
            fence_count(&en_lines),
            "website mirror `{rel_doc}` code fence count diverged"
        );

        let table_rows = |text: &str| {
            strip_fenced_code_blocks(text)
                .lines()
                .filter(|line| line.trim_start().starts_with('|'))
                .count()
        };
        assert_eq!(
            table_rows(&zh_text),
            table_rows(&en_text),
            "website mirror `{rel_doc}` Markdown table row count diverged"
        );
    }
}
