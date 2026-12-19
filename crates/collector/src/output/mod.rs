//! collect の集計結果を JSON と要約テキストに変換する。
//!
//! 出力型と組み立てをここに置き、判断候補の抽出・集中度・統計・要約表示は
//! それぞれのサブモジュールが担う。

mod decisions;
mod focus;
mod stats;
mod summary;

use chrono::{DateTime, Local, Utc};
use serde::Serialize;
use std::collections::HashMap;

use crate::session::{
    DateRange, RawSession, SessionSummary, sort_sessions_by_recency, summarize_session,
};

use decisions::extract_decisions;
pub(crate) use focus::FocusStats;
use focus::{FocusCalculation, compute_focus, parsed_session_range};
use stats::compute_stats;
pub use summary::format_summary;

// ---------------------------------------------------------------------------
// Output structures (serialized to JSON for Claude)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct CollectorOutput {
    pub meta: OutputMeta,
    pub sessions: Vec<SessionSummary>,
    pub decisions: Vec<DecisionPoint>,
    pub stats: AggregateStats,
    pub render_helpers: RenderHelpers,
}

#[derive(Serialize)]
pub struct OutputMeta {
    /// 出力を生成した nippo の版。古いバイナリによる報告を見分けるために残す
    pub nippo_version: &'static str,
    pub generated_at: String,
    pub filter_label: String,
    pub period: OutputPeriod,
    pub source: SourceMeta,
    pub total_sessions: usize,
    pub total_files_scanned: usize,
}

#[derive(Serialize)]
pub struct OutputPeriod {
    pub from: Option<String>,
    pub to: Option<String>,
    pub timezone: String,
}

#[derive(Serialize)]
pub struct SourceMeta {
    pub requested: String,
    pub resolved: Vec<String>,
}

#[derive(Serialize)]
pub struct DecisionPoint {
    pub timestamp: String,
    pub project: String,
    pub context: String,
    pub user_prompt: String,
}

#[derive(Serialize)]
pub struct AggregateStats {
    pub projects_worked_on: Vec<ProjectStat>,
    pub total_user_messages: usize,
    pub total_assistant_messages: usize,
    pub total_tool_uses: usize,
    pub tool_frequency: HashMap<String, u32>,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub decisions_by_project: Vec<DecisionsByProject>,
    pub total_decisions: usize,
    pub sessions_by_hour: HashMap<String, u32>,
    pub overall_time_range: DateRange,
    pub prompt_stats: PromptStats,
    pub(crate) focus: FocusStats,
}

#[derive(Serialize)]
pub struct ProjectStat {
    pub name: String,
    pub session_count: usize,
    pub message_count: usize,
    pub time_range: DateRange,
    pub tool_usage: HashMap<String, u32>,
    pub files_touched: Vec<String>,
}

#[derive(Serialize)]
pub struct PromptStats {
    pub avg_length: usize,
    pub short_prompts: usize,
    pub total_prompts: usize,
}

#[derive(Serialize)]
pub struct DecisionsByProject {
    pub project: String,
    pub count: usize,
}

#[derive(Serialize)]
pub struct RenderHelpers {
    pub sessions_local: Vec<LocalSession>,
    pub main_work_window_local: Option<MainWorkWindowLocal>,
    pub tool_frequency_top5: Vec<ToolFrequencyItem>,
}

#[derive(Serialize)]
pub struct LocalSession {
    pub session_id: String,
    pub project: String,
    pub start_local: Option<String>,
    pub end_local: Option<String>,
}

#[derive(Serialize)]
pub struct MainWorkWindowLocal {
    pub start: String,
    pub end: String,
    pub method: &'static str,
}

#[derive(Serialize)]
pub struct ToolFrequencyItem {
    pub name: String,
    pub count: u32,
}

// ---------------------------------------------------------------------------
// Build output
// ---------------------------------------------------------------------------

pub fn build_output(
    mut sessions: Vec<RawSession>,
    filter_label: &str,
    period: OutputPeriod,
    total_files_scanned: usize,
    stats_only: bool,
    source: SourceMeta,
) -> CollectorOutput {
    sort_sessions_by_recency(&mut sessions);

    let decisions = extract_decisions(&sessions);
    let focus = compute_focus(&sessions);
    let stats = compute_stats(&sessions, &decisions, focus.stats);
    let render_helpers = build_render_helpers(&sessions, &stats, &focus, stats_only);

    let session_summaries = if stats_only {
        Vec::new()
    } else {
        sessions.iter().map(summarize_session).collect()
    };

    CollectorOutput {
        meta: OutputMeta {
            nippo_version: env!("CARGO_PKG_VERSION"),
            generated_at: chrono::Utc::now().to_rfc3339(),
            filter_label: filter_label.to_string(),
            period,
            source,
            total_sessions: sessions.len(),
            total_files_scanned,
        },
        sessions: session_summaries,
        decisions,
        stats,
        render_helpers,
    }
}

fn build_render_helpers(
    sessions: &[RawSession],
    stats: &AggregateStats,
    focus: &FocusCalculation,
    stats_only: bool,
) -> RenderHelpers {
    let sessions_local = if stats_only {
        Vec::new()
    } else {
        sessions
            .iter()
            .map(|session| {
                let range = parsed_session_range(session);
                LocalSession {
                    session_id: session.session_id.clone(),
                    project: session.project.clone(),
                    start_local: range.as_ref().map(|(start, _)| format_local_time(start)),
                    end_local: range.as_ref().map(|(_, end)| format_local_time(end)),
                }
            })
            .collect()
    };

    let main_work_window_local =
        focus
            .main_work_window
            .as_ref()
            .map(|(start, end)| MainWorkWindowLocal {
                start: format_local_time(start),
                end: format_local_time(end),
                method: "longest_block_with_gaps_under_30_minutes",
            });

    let mut tools: Vec<_> = stats.tool_frequency.iter().collect();
    tools.sort_by(|left, right| right.1.cmp(left.1).then_with(|| left.0.cmp(right.0)));
    let tool_frequency_top5 = tools
        .into_iter()
        .take(5)
        .map(|(name, count)| ToolFrequencyItem {
            name: name.clone(),
            count: *count,
        })
        .collect();

    RenderHelpers {
        sessions_local,
        main_work_window_local,
        tool_frequency_top5,
    }
}

fn format_local_time(timestamp: &DateTime<Utc>) -> String {
    timestamp
        .with_timezone(&Local)
        .format("%Y-%m-%dT%H:%M:%S%:z")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{ParsedAssistantEntry, ParsedUserEntry, RawSession};

    fn timed_session(project: &str, session_id: &str, start: &str, end: &str) -> RawSession {
        RawSession {
            session_id: session_id.to_string(),
            project: project.to_string(),
            project_path: format!("/tmp/{project}"),
            git_branch: Some("main".to_string()),
            user_entries: vec![ParsedUserEntry {
                timestamp: start.to_string(),
                text: "prompt".to_string(),
                is_meta: false,
            }],
            assistant_entries: vec![ParsedAssistantEntry {
                record_id: None,
                response_id: None,
                timestamp: end.to_string(),
                message_count: 1,
                tool_uses: Vec::new(),
                input_tokens: 0,
                output_tokens: 0,
                file_paths: Vec::new(),
            }],
        }
    }

    #[test]
    fn counts_project_switches_in_start_time_order() {
        let sessions = vec![
            timed_session("alpha", "a", "2026-04-01T09:00:00Z", "2026-04-01T09:10:00Z"),
            timed_session("beta", "b", "2026-04-01T09:20:00Z", "2026-04-01T09:30:00Z"),
            timed_session("beta", "c", "2026-04-01T09:40:00Z", "2026-04-01T09:50:00Z"),
            timed_session("alpha", "d", "2026-04-01T10:00:00Z", "2026-04-01T10:10:00Z"),
        ];

        assert_eq!(compute_focus(&sessions).stats.context_switches, 2);
    }

    #[test]
    fn does_not_count_project_switches_after_a_thirty_minute_gap() {
        let sessions = vec![
            timed_session("alpha", "a", "2026-04-01T09:00:00Z", "2026-04-01T09:10:00Z"),
            timed_session("beta", "b", "2026-04-01T09:40:00Z", "2026-04-01T10:00:00Z"),
        ];

        assert_eq!(compute_focus(&sessions).stats.context_switches, 0);
    }

    #[test]
    fn merges_blocks_when_the_gap_is_under_thirty_minutes() {
        let sessions = vec![
            timed_session("alpha", "a", "2026-04-01T09:00:00Z", "2026-04-01T09:10:00Z"),
            timed_session("alpha", "b", "2026-04-01T09:39:00Z", "2026-04-01T10:00:00Z"),
            timed_session("alpha", "c", "2026-04-01T11:00:00Z", "2026-04-01T11:20:00Z"),
        ];

        let focus = compute_focus(&sessions).stats;

        assert_eq!(focus.focus_blocks, 2);
        assert_eq!(focus.longest_focus_minutes, 60);
    }

    #[test]
    fn starts_a_new_block_at_the_thirty_minute_boundary() {
        let sessions = vec![
            timed_session("alpha", "a", "2026-04-01T09:00:00Z", "2026-04-01T09:10:00Z"),
            timed_session("alpha", "b", "2026-04-01T09:40:00Z", "2026-04-01T10:00:00Z"),
        ];

        let focus = compute_focus(&sessions).stats;

        assert_eq!(focus.focus_blocks, 2);
        assert_eq!(focus.longest_focus_minutes, 20);
    }

    #[test]
    fn splits_focus_blocks_by_internal_gaps_within_a_single_session() {
        // A session that spans many hours but goes idle for 30+ minutes in
        // the middle must not report the full span as one focus block. Old
        // session-range logic wrongly collapsed the whole range into one
        // 15-hour block; event-based logic breaks at the internal gap.
        let session = RawSession {
            session_id: "long".to_string(),
            project: "nippo".to_string(),
            project_path: "/tmp/nippo".to_string(),
            git_branch: Some("main".to_string()),
            user_entries: vec![
                ParsedUserEntry {
                    timestamp: "2026-08-24T03:33:00Z".to_string(),
                    text: "early morning".to_string(),
                    is_meta: false,
                },
                ParsedUserEntry {
                    timestamp: "2026-08-24T19:00:00Z".to_string(),
                    text: "evening".to_string(),
                    is_meta: false,
                },
            ],
            assistant_entries: vec![
                ParsedAssistantEntry {
                    record_id: None,
                    response_id: None,
                    timestamp: "2026-08-24T03:45:00Z".to_string(),
                    message_count: 1,
                    tool_uses: Vec::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    file_paths: Vec::new(),
                },
                ParsedAssistantEntry {
                    record_id: None,
                    response_id: None,
                    timestamp: "2026-08-24T19:01:00Z".to_string(),
                    message_count: 1,
                    tool_uses: Vec::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    file_paths: Vec::new(),
                },
            ],
        };

        let focus = compute_focus(&[session]).stats;

        assert_eq!(focus.focus_blocks, 2);
        // Longest block is the morning stretch 03:33 → 03:45 = 12 minutes.
        // Not 927 minutes.
        assert_eq!(focus.longest_focus_minutes, 12);
    }

    #[test]
    fn context_switches_stay_session_based_when_focus_blocks_split_internally() {
        // Guard rail: focus block detection moved to event-based splitting,
        // but context_switches must still be counted per session boundary
        // so parallel/interleaved event streams do not inflate the metric.
        // First session's internal messages straddle a 30+ minute gap;
        // event-based focus_blocks splits it, session-based
        // context_switches counts only the one alpha→beta transition.
        let long_session = RawSession {
            session_id: "alpha-long".to_string(),
            project: "alpha".to_string(),
            project_path: "/tmp/alpha".to_string(),
            git_branch: Some("main".to_string()),
            user_entries: vec![
                ParsedUserEntry {
                    timestamp: "2026-04-01T09:00:00Z".to_string(),
                    text: "morning".to_string(),
                    is_meta: false,
                },
                ParsedUserEntry {
                    timestamp: "2026-04-01T13:00:00Z".to_string(),
                    text: "afternoon".to_string(),
                    is_meta: false,
                },
            ],
            assistant_entries: vec![
                ParsedAssistantEntry {
                    record_id: None,
                    response_id: None,
                    timestamp: "2026-04-01T09:05:00Z".to_string(),
                    message_count: 1,
                    tool_uses: Vec::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    file_paths: Vec::new(),
                },
                ParsedAssistantEntry {
                    record_id: None,
                    response_id: None,
                    timestamp: "2026-04-01T13:05:00Z".to_string(),
                    message_count: 1,
                    tool_uses: Vec::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    file_paths: Vec::new(),
                },
            ],
        };
        let sessions = vec![
            long_session,
            timed_session("beta", "b", "2026-04-01T13:10:00Z", "2026-04-01T13:20:00Z"),
        ];

        let focus = compute_focus(&sessions).stats;

        assert!(focus.focus_blocks >= 2);
        assert_eq!(focus.context_switches, 1);
    }

    #[test]
    fn excludes_sessions_with_unparseable_timestamps() {
        let sessions = vec![
            timed_session(
                "alpha",
                "valid",
                "2026-04-01T09:00:00Z",
                "2026-04-01T09:20:00Z",
            ),
            timed_session("beta", "invalid", "not-a-timestamp", "2026-04-01T09:30:00Z"),
        ];

        let focus = compute_focus(&sessions).stats;

        assert_eq!(focus.focus_blocks, 1);
        assert_eq!(focus.context_switches, 0);
        assert_eq!(focus.longest_focus_minutes, 20);
    }

    #[test]
    fn deduplicates_decisions_by_timestamp_and_prompt() {
        let sessions = vec![
            RawSession {
                session_id: "session-a".to_string(),
                project: "nippo".to_string(),
                project_path: "/tmp/nippo".to_string(),
                git_branch: Some("main".to_string()),
                user_entries: vec![ParsedUserEntry {
                    timestamp: "2026-04-01T10:00:00Z".to_string(),
                    text: "Rust にする".to_string(),
                    is_meta: false,
                }],
                assistant_entries: Vec::<ParsedAssistantEntry>::new(),
            },
            RawSession {
                session_id: "session-b".to_string(),
                project: "nippo".to_string(),
                project_path: "/tmp/nippo".to_string(),
                git_branch: Some("main".to_string()),
                user_entries: vec![ParsedUserEntry {
                    timestamp: "2026-04-01T10:00:00Z".to_string(),
                    text: "Rust にする".to_string(),
                    is_meta: false,
                }],
                assistant_entries: Vec::<ParsedAssistantEntry>::new(),
            },
        ];

        let output = build_output(
            sessions,
            "today",
            OutputPeriod {
                from: Some("2026-04-01".to_string()),
                to: Some("2026-04-01".to_string()),
                timezone: "Asia/Tokyo".to_string(),
            },
            2,
            false,
            SourceMeta {
                requested: "all".to_string(),
                resolved: vec!["claude".to_string(), "codex".to_string()],
            },
        );

        assert_eq!(output.decisions.len(), 1);
        assert_eq!(output.stats.total_decisions, 1);
    }

    #[test]
    fn includes_source_metadata_in_summary() {
        let sessions = vec![RawSession {
            session_id: "session-a".to_string(),
            project: "nippo".to_string(),
            project_path: "/tmp/nippo".to_string(),
            git_branch: Some("main".to_string()),
            user_entries: vec![ParsedUserEntry {
                timestamp: "2026-04-01T10:00:00Z".to_string(),
                text: "進める".to_string(),
                is_meta: false,
            }],
            assistant_entries: Vec::<ParsedAssistantEntry>::new(),
        }];

        let output = build_output(
            sessions,
            "today",
            OutputPeriod {
                from: Some("2026-04-01".to_string()),
                to: Some("2026-04-01".to_string()),
                timezone: "Asia/Tokyo".to_string(),
            },
            1,
            false,
            SourceMeta {
                requested: "auto".to_string(),
                resolved: vec!["codex".to_string()],
            },
        );
        let summary = format_summary(&output);

        assert!(summary.contains("ソース: requested auto | resolved codex"));
        assert!(summary.contains("集中: 1 ブロック | 最長: 0 分 | プロジェクト切替: 0 回"));
        assert_eq!(output.meta.source.requested, "auto");
        assert_eq!(output.meta.source.resolved, vec!["codex".to_string()]);
    }

    #[test]
    fn summary_labels_candidate_prompts_and_marks_shortened_excerpts() {
        let prompt = format!("{}にする", "あ".repeat(61));
        let mut session =
            timed_session("demo", "s1", "2026-04-01T10:00:00Z", "2026-04-01T10:01:00Z");
        session.user_entries[0].text = prompt.clone();
        let output = build_output(
            vec![session],
            "all time",
            OutputPeriod {
                from: None,
                to: None,
                timezone: "UTC".into(),
            },
            1,
            false,
            SourceMeta {
                requested: "claude".into(),
                resolved: vec!["claude".into()],
            },
        );
        let summary = format_summary(&output);
        assert!(summary.contains("判断の候補: 1"));
        assert!(summary.contains(&format!("  [demo] {}…", "あ".repeat(60))));
        assert_eq!(output.decisions[0].user_prompt, prompt);
    }

    #[test]
    fn excludes_skill_preambles_from_decisions() {
        let sessions = vec![RawSession {
            session_id: "session-a".to_string(),
            project: "nippo".to_string(),
            project_path: "/tmp/nippo".to_string(),
            git_branch: Some("main".to_string()),
            user_entries: vec![
                ParsedUserEntry {
                    timestamp: "2026-08-13T10:00:00Z".to_string(),
                    text: "Base directory for this skill: /tmp/instead-of-this".to_string(),
                    is_meta: false,
                },
                ParsedUserEntry {
                    timestamp: "2026-08-13T10:01:00Z".to_string(),
                    text: "(Re-invocation of /switch-to-example)".to_string(),
                    is_meta: false,
                },
                ParsedUserEntry {
                    timestamp: "2026-08-13T10:02:00Z".to_string(),
                    text: "Python ではなく Rust にする".to_string(),
                    is_meta: false,
                },
            ],
            assistant_entries: Vec::new(),
        }];

        let output = build_output(
            sessions,
            "today",
            OutputPeriod {
                from: Some("2026-08-13".to_string()),
                to: Some("2026-08-13".to_string()),
                timezone: "Asia/Tokyo".to_string(),
            },
            1,
            false,
            SourceMeta {
                requested: "claude".to_string(),
                resolved: vec!["claude".to_string()],
            },
        );

        assert_eq!(output.decisions.len(), 1);
        assert_eq!(
            output.decisions[0].user_prompt,
            "Python ではなく Rust にする"
        );
    }

    #[test]
    fn builds_deterministic_render_helpers() {
        let sessions = vec![
            timed_session("alpha", "a", "2026-05-05T03:17:00Z", "2026-05-05T03:45:00Z"),
            timed_session("alpha", "b", "2026-05-05T04:00:00Z", "2026-05-05T04:17:00Z"),
        ];
        let mut sessions = sessions;
        sessions[0].assistant_entries[0].tool_uses = vec!["Read".to_string(), "Edit".to_string()];
        sessions[1].assistant_entries[0].tool_uses = vec!["Edit".to_string()];

        let output = build_output(
            sessions,
            "today",
            OutputPeriod {
                from: Some("2026-05-05".to_string()),
                to: Some("2026-05-05".to_string()),
                timezone: "Asia/Tokyo".to_string(),
            },
            2,
            false,
            SourceMeta {
                requested: "claude".to_string(),
                resolved: vec!["claude".to_string()],
            },
        );
        let value = serde_json::to_value(&output).expect("serialize output");
        assert_eq!(value["meta"]["period"]["from"], "2026-05-05");
        assert_eq!(value["meta"]["period"]["to"], "2026-05-05");
        assert_eq!(value["meta"]["period"]["timezone"], "Asia/Tokyo");
        let helpers = &value["render_helpers"];

        assert_eq!(helpers["sessions_local"].as_array().map(Vec::len), Some(2));
        assert_eq!(helpers["tool_frequency_top5"][0]["name"], "Edit");
        assert_eq!(helpers["tool_frequency_top5"][0]["count"], 2);
        assert_eq!(
            helpers["main_work_window_local"]["method"],
            "longest_block_with_gaps_under_30_minutes"
        );

        let start = helpers["main_work_window_local"]["start"]
            .as_str()
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .expect("local start");
        let end = helpers["main_work_window_local"]["end"]
            .as_str()
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .expect("local end");
        assert_eq!((end - start).num_minutes(), 60);
    }
}
