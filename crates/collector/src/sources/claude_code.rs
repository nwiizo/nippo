//! Claude Code JSONL セッションファイルのパーサ。
//!
//! ~/.claude/projects/ 以下に保存される JSONL ファイルを読み取り、
//! ユーザーのプロンプト・アシスタントの応答・ツール使用状況を抽出する。
//! rayon による並列パースと、2パスデシリアライズによる高速化を行う。

use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::remote_envelope::{self, Envelope};
use super::{extract_project_from_cwd, truncate_prompt};
use crate::filter::DateFilter;
use crate::session::{ParsedAssistantEntry, ParsedUserEntry, RawSession};

// ---------------------------------------------------------------------------
// JSONL エントリ型（実データの構造に基づく）
//
// トップレベル type: user, assistant, queue-operation, progress,
//                    file-history-snapshot, system, last-prompt
// このうち日報生成に必要なのは user と assistant のみ。
// ---------------------------------------------------------------------------

/// JSONL 1行ごとのエントリ。type フィールドで判別する。
#[derive(Deserialize)]
#[serde(tag = "type")]
enum JournalEntry {
    #[serde(rename = "user")]
    User(UserEntry),
    #[serde(rename = "assistant")]
    Assistant(AssistantEntry),
    /// queue-operation, progress 等は構造を見ないため unit で受ける
    #[serde(other)]
    Other,
}

/// ユーザーメッセージ
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserEntry {
    timestamp: Option<String>,
    session_id: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    #[serde(default)]
    is_sidechain: Option<bool>,
    /// hook の出力・system-reminder・他セッションからのメッセージ等、ハーネスが差し込んだ行
    #[serde(default)]
    is_meta: Option<bool>,
    is_synthetic: Option<bool>,
    is_compact_summary: Option<bool>,
    origin: Option<MessageOrigin>,
    message: Option<UserMessage>,
}

#[derive(Deserialize)]
struct MessageOrigin {
    kind: Option<String>,
}

impl UserEntry {
    fn is_meta(&self) -> bool {
        self.is_meta.unwrap_or(false)
            || self.is_synthetic.unwrap_or(false)
            || self.is_compact_summary.unwrap_or(false)
            || matches!(
                self.origin
                    .as_ref()
                    .and_then(|origin| origin.kind.as_deref()),
                Some(
                    "peer"
                        | "task-notification"
                        | "coordinator"
                        | "auto-continuation"
                        | "unclassified"
                )
            )
    }
}

#[derive(Deserialize)]
struct UserMessage {
    content: MessageContent,
}

/// message.content は文字列またはブロック配列のどちらかが来る
#[derive(Deserialize)]
#[serde(untagged)]
enum MessageContent {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

/// コンテンツブロックの種別
#[derive(Deserialize)]
#[serde(tag = "type")]
enum ContentBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "tool_use")]
    ToolUse {
        name: Option<String>,
        input: Option<serde_json::Value>,
    },
    /// `tool_result`, thinking 等は中身を使わない
    #[serde(other)]
    Unknown,
}

/// アシスタントメッセージ
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssistantEntry {
    uuid: Option<String>,
    timestamp: Option<String>,
    session_id: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    message: Option<AssistantMessage>,
}

#[derive(Deserialize)]
struct AssistantMessage {
    id: Option<String>,
    content: Option<Vec<ContentBlock>>,
    usage: Option<TokenUsage>,
}

#[derive(Deserialize)]
struct TokenUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

/// 2パスデシリアライズ用の軽量ヘッダ。
/// 1パス目で type と timestamp だけ読み、フィルタを通過したものだけ2パス目でフル展開する。
#[derive(Deserialize)]
struct EntryHeader {
    #[serde(rename = "type")]
    entry_type: Option<String>,
    timestamp: Option<String>,
}

// ---------------------------------------------------------------------------
// パース結果の中間表現
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// セッションファイルの探索
// ---------------------------------------------------------------------------

pub struct SessionFile {
    pub path: PathBuf,
    pub mtime: SystemTime,
}

/// ~/.claude/projects/ 以下の全 JSONL ファイルを探索する
pub fn discover_session_files(claude_dir: &Path) -> Result<Vec<SessionFile>> {
    let projects_dir = claude_dir.join("projects");
    if !projects_dir.exists() {
        anyhow::bail!(
            "Claude Code のセッションデータが見つかりません: {}\n\n\
             Claude Code（CLI または VS Code 拡張）を使用すると、\n\
             セッションデータが自動的にこのディレクトリに保存されます。\n\
             カスタムディレクトリを指定する場合は --claude-dir オプションを使用してください。",
            projects_dir.display()
        );
    }

    let pattern = format!("{}/**/*.jsonl", projects_dir.display());
    let mut files = Vec::new();

    for entry in glob::glob(&pattern).context("Failed to read glob pattern")? {
        let Ok(path) = entry else {
            continue;
        };
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let mtime = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        files.push(SessionFile { path, mtime });
    }

    Ok(files)
}

// ---------------------------------------------------------------------------
// JSONL パース
// ---------------------------------------------------------------------------

/// ユーザーメッセージからテキスト部分を抽出する。封筒を開く前に切り詰めないよう、全文を返す
fn extract_user_text(content: &MessageContent) -> Option<String> {
    match content {
        MessageContent::Text(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        MessageContent::Blocks(blocks) => {
            let texts: Vec<&str> = blocks
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            if texts.is_empty() {
                None
            } else {
                Some(texts.join("\n"))
            }
        }
    }
}

/// アシスタント応答からツール名とファイルパスを抽出する
fn extract_tool_info(blocks: &[ContentBlock]) -> (Vec<String>, Vec<String>) {
    let mut tool_names = Vec::new();
    let mut file_paths = Vec::new();

    for block in blocks {
        if let ContentBlock::ToolUse {
            name: Some(n),
            input,
        } = block
        {
            tool_names.push(n.clone());

            // ファイル操作系ツールからパスを抽出
            if let Some(input_val) = input
                && matches!(n.as_str(), "Read" | "Write" | "Edit" | "Glob" | "Grep")
            {
                if let Some(fp) = input_val.get("file_path").and_then(|v| v.as_str()) {
                    file_paths.push(fp.to_string());
                }
                if let Some(fp) = input_val.get("path").and_then(|v| v.as_str()) {
                    file_paths.push(fp.to_string());
                }
            }
        }
    }

    (tool_names, file_paths)
}

/// 期間内の記録から最初に見つかったセッションの属性。
#[derive(Default)]
struct SessionAttributes {
    session_id: String,
    project: String,
    project_path: String,
    git_branch: Option<String>,
}

impl SessionAttributes {
    fn observe(&mut self, session_id: Option<&str>, cwd: Option<&str>, git_branch: Option<&str>) {
        if self.session_id.is_empty()
            && let Some(session_id) = session_id
        {
            self.session_id = session_id.to_string();
        }
        if self.project.is_empty()
            && let Some(cwd) = cwd
        {
            self.project = extract_project_from_cwd(cwd);
            self.project_path = cwd.to_string();
        }
        if self.git_branch.is_none() {
            self.git_branch = git_branch.map(str::to_string);
        }
    }
}

/// Read activity within the requested period.
pub fn parse_session_file(path: &Path, filter: &DateFilter) -> Result<Option<RawSession>> {
    let file = File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
    let reader = BufReader::new(file);

    let mut user_entries = Vec::new();
    let mut assistant_entries = Vec::new();
    let mut attributes = SessionAttributes::default();

    for line in reader.lines() {
        let Ok(line) = line else {
            continue;
        };

        if line.trim().is_empty() {
            continue;
        }

        // 1パス目: type と timestamp だけ確認してフィルタ
        let Ok(header) = serde_json::from_str::<EntryHeader>(&line) else {
            continue;
        };

        let entry_type = match &header.entry_type {
            Some(t) => t.as_str(),
            None => continue,
        };

        if !matches!(entry_type, "user" | "assistant") {
            continue;
        }

        let Some(ts) = &header.timestamp else {
            continue;
        };
        if !filter.matches(ts) {
            continue;
        }

        let Ok(entry) = serde_json::from_str::<JournalEntry>(&line) else {
            continue;
        };

        match entry {
            JournalEntry::User(user) => {
                let is_meta = user.is_meta();
                // サブエージェントの内部メッセージはスキップ
                if user.is_sidechain.unwrap_or(false) {
                    continue;
                }

                attributes.observe(
                    user.session_id.as_deref(),
                    user.cwd.as_deref(),
                    user.git_branch.as_deref(),
                );

                if let Some(msg) = &user.message
                    && let Some(text) = extract_user_text(&msg.content)
                {
                    // 封筒内の帰属は行全体の由来より具体的なので、そちらを優先する
                    let (text, is_meta) = match remote_envelope::unwrap(&text) {
                        Some(Envelope::Human(words)) => (words, false),
                        Some(Envelope::AgentOnly) => (text, true),
                        None => (text, is_meta),
                    };
                    user_entries.push(ParsedUserEntry {
                        timestamp: user.timestamp.unwrap_or_default(),
                        text: truncate_prompt(&text),
                        is_meta,
                    });
                }
            }
            JournalEntry::Assistant(assistant) => {
                let Some(msg) = assistant.message else {
                    continue;
                };
                let response_id = msg.id.filter(|id| !id.is_empty());
                attributes.observe(
                    assistant.session_id.as_deref(),
                    assistant.cwd.as_deref(),
                    assistant.git_branch.as_deref(),
                );

                let blocks = msg.content.as_deref().unwrap_or(&[]);
                let (tool_uses, file_paths) = extract_tool_info(blocks);
                let (input_tokens, output_tokens) = msg.usage.as_ref().map_or((0, 0), |u| {
                    (u.input_tokens.unwrap_or(0), u.output_tokens.unwrap_or(0))
                });

                assistant_entries.push(ParsedAssistantEntry {
                    response_id,
                    record_id: assistant.uuid,
                    timestamp: assistant.timestamp.unwrap_or_default(),
                    message_count: 1,
                    tool_uses,
                    input_tokens,
                    output_tokens,
                    file_paths,
                });
            }
            JournalEntry::Other => {}
        }
    }

    if user_entries.is_empty() && assistant_entries.is_empty() {
        return Ok(None);
    }

    // ファイル名をセッションIDのフォールバックに使う
    let SessionAttributes {
        mut session_id,
        project,
        project_path,
        git_branch,
    } = attributes;
    if session_id.is_empty() {
        session_id = path
            .file_stem()
            .map_or_default(|s| s.to_string_lossy().to_string());
    }

    Ok(Some(RawSession {
        session_id,
        project,
        project_path,
        git_branch,
        user_entries,
        assistant_entries,
    }))
}

// ---------------------------------------------------------------------------
// 並列収集
// ---------------------------------------------------------------------------

/// 全セッションファイルを並列でパースし、フィルタ済みの `RawSession` を返す
pub fn collect_sessions(files: &[SessionFile], filter: &DateFilter) -> Vec<RawSession> {
    // ファイルの更新日時で大半をスキップ（mtime プレフィルタ）
    let cutoff = filter.mtime_cutoff();
    files
        .par_iter()
        .filter(|f| cutoff.is_none_or(|c| f.mtime >= c))
        .filter_map(|sf| parse_session_file(&sf.path, filter).ok().flatten())
        .collect()
}

// Only IDs that occur in the report can need a baseline from an older file.
// None means the response has not been counted yet (zero-token responses count too).
type ResponseUsage = HashMap<String, Option<(u64, u64)>>;

pub fn account_response_usage(
    sessions: &mut [RawSession],
    files: &[SessionFile],
    filter: &DateFilter,
) -> Result<()> {
    let mut usage_by_session = HashMap::new();
    for session in sessions.iter() {
        let responses: ResponseUsage = session
            .assistant_entries
            .iter()
            .filter_map(|entry| entry.response_id.clone().map(|id| (id, None)))
            .collect();
        if !responses.is_empty() {
            usage_by_session.insert(session.session_id.clone(), responses);
        }
    }
    if filter.mtime_cutoff().is_some() && !usage_by_session.is_empty() {
        for file in files {
            read_prior_usage(&file.path, filter, &mut usage_by_session)?;
        }
    }
    // A session can span files. Attribute its counters after duplicate blocks
    // have been removed, using only increases over the period's baseline.
    for session in sessions {
        let Some(responses) = usage_by_session.get_mut(&session.session_id) else {
            continue;
        };
        for entry in &mut session.assistant_entries {
            let Some(usage) = entry
                .response_id
                .as_ref()
                .and_then(|id| responses.get_mut(id))
            else {
                continue;
            };
            entry.message_count = usize::from(usage.is_none());
            let (input, output) = usage.get_or_insert((0, 0));
            entry.input_tokens = entry.input_tokens.saturating_sub(*input);
            entry.output_tokens = entry.output_tokens.saturating_sub(*output);
            *input += entry.input_tokens;
            *output += entry.output_tokens;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsageRow {
    #[serde(rename = "type")]
    kind: String,
    session_id: Option<String>,
    timestamp: Option<String>,
    message: Option<UsageMessage>,
}

#[derive(Deserialize)]
struct UsageMessage {
    id: Option<String>,
    usage: Option<TokenUsage>,
}

fn read_prior_usage(
    path: &Path,
    filter: &DateFilter,
    sessions: &mut HashMap<String, ResponseUsage>,
) -> Result<()> {
    let Ok(file) = File::open(path) else {
        return Ok(());
    };
    let mut reader = BufReader::new(file);
    let mut session_id = None;
    for line in (&mut reader).split(b'\n') {
        if let Ok(row) = serde_json::from_slice::<UsageRow>(&line?)
            && matches!(row.kind.as_str(), "user" | "assistant")
            && row.session_id.is_some()
        {
            session_id = row.session_id;
            break;
        }
    }
    let id = session_id.as_deref().or_else(|| path.file_stem()?.to_str());
    let Some(responses) = id.and_then(|id| sessions.get_mut(id)) else {
        return Ok(());
    };
    reader.rewind()?;
    for line in reader.split(b'\n') {
        let Ok(row) = serde_json::from_slice::<UsageRow>(&line?) else {
            continue;
        };
        if row.kind != "assistant"
            || !row
                .timestamp
                .as_deref()
                .is_some_and(|ts| filter.before_start(ts))
        {
            continue;
        }
        let Some(msg) = row.message else { continue };
        let Some(previous) = msg.id.and_then(|id| responses.get_mut(&id)) else {
            continue;
        };
        let (input, output) = previous.get_or_insert((0, 0));
        if let Some(usage) = msg.usage {
            *input = (*input).max(usage.input_tokens.unwrap_or(0));
            *output = (*output).max(usage.output_tokens.unwrap_or(0));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn preserves_meta_user_entries_for_optional_filtering() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("session.jsonl");
        fs::write(
            &path,
            concat!(
                "{\"type\":\"user\",\"timestamp\":\"2026-10-07T03:00:00Z\",\"sessionId\":\"s1\",\"cwd\":\"/tmp/articles\",\"message\":{\"role\":\"user\",\"content\":\"記事はです・ます調にする\"}}\n",
                "{\"type\":\"user\",\"isMeta\":true,\"timestamp\":\"2026-10-07T03:01:00Z\",\"sessionId\":\"s1\",\"cwd\":\"/tmp/articles\",\"message\":{\"role\":\"user\",\"content\":\"Stop hook feedback:\\n[bash ~/.claude/hooks/stop-bye-trigger.sh]: ⚠️ 文脈が 301k トークンに達した\"}}\n",
                "{\"type\":\"user\",\"isMeta\":true,\"timestamp\":\"2026-10-07T03:02:00Z\",\"sessionId\":\"s1\",\"cwd\":\"/tmp/articles\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"Another Claude session sent a message: <teammate-message teammate_id=\\\"x\\\">ではなく</teammate-message>\"}]}}\n",
                "{\"type\":\"assistant\",\"timestamp\":\"2026-10-07T03:03:00Z\",\"sessionId\":\"s1\",\"cwd\":\"/tmp/articles\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}\n"
            ),
        )
        .expect("write session");

        let filter =
            DateFilter::from_range(Some("2026-10-07"), Some("2026-10-07")).expect("filter");
        let session = parse_session_file(&path, &filter)
            .expect("parse")
            .expect("session");

        let texts: Vec<&str> = session
            .user_entries
            .iter()
            .filter(|entry| !entry.is_meta)
            .map(|entry| entry.text.as_str())
            .collect();
        assert_eq!(texts, vec!["記事はです・ます調にする"]);
        assert_eq!(session.user_entries.len(), 3);
        assert!(session.user_entries[1].is_meta);
        assert!(session.user_entries[2].is_meta);
        assert_eq!(session.assistant_entries.len(), 1);
    }
}
