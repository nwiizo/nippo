//! セッション全体とプロジェクト別の統計を集計する。

use chrono::{DateTime, Local, Timelike, Utc};
use std::collections::HashMap;

use super::{
    AggregateStats, DecisionPoint, DecisionsByProject, FocusStats, ProjectStat, PromptStats,
};
use crate::session::{DateRange, RawSession, assistant_message_count};

/// UTC タイムスタンプからローカル時間の時（HH）を抽出する
fn extract_local_hour(timestamp: &str) -> Option<String> {
    let dt = DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|d| d.with_timezone(&Utc))?;
    let local = dt.with_timezone(&Local);
    Some(format!("{:02}", local.hour()))
}

/// プロジェクト別集約用
#[derive(Default)]
struct ProjectAccum {
    session_count: usize,
    message_count: usize,
    timestamps: Vec<String>,
    tool_usage: HashMap<String, u32>,
    files: Vec<String>,
}

pub(super) fn compute_stats(
    sessions: &[RawSession],
    decisions: &[DecisionPoint],
    focus: FocusStats,
) -> AggregateStats {
    let mut total_user = 0usize;
    let mut total_assistant = 0usize;
    let mut total_tool_uses = 0usize;
    let mut tool_freq: HashMap<String, u32> = HashMap::new();
    let mut total_input_tokens: u64 = 0;
    let mut total_output_tokens: u64 = 0;
    let mut hour_counts: HashMap<String, u32> = HashMap::new();
    let mut all_timestamps: Vec<&str> = Vec::new();
    let mut total_prompt_chars: usize = 0;
    let mut short_prompts: usize = 0;
    let mut total_prompts: usize = 0;

    let mut project_accum: HashMap<String, ProjectAccum> = HashMap::new();

    for session in sessions {
        let assistant_messages = assistant_message_count(&session.assistant_entries);
        total_user += session.user_entries.len();
        total_assistant += assistant_messages;

        let msg_count = session.user_entries.len() + assistant_messages;
        let pa = project_accum.entry(session.project.clone()).or_default();
        pa.session_count += 1;
        pa.message_count += msg_count;

        for ue in &session.user_entries {
            all_timestamps.push(&ue.timestamp);
            pa.timestamps.push(ue.timestamp.clone());

            // 時間帯別集計
            if let Some(hour) = extract_local_hour(&ue.timestamp) {
                *hour_counts.entry(hour).or_insert(0) += 1;
            }

            // プロンプト統計
            // Count Unicode scalars, as prompt truncation does, so Japanese text is
            // not measured as three times its length.
            let prompt_chars = ue.text.chars().count();
            total_prompt_chars += prompt_chars;
            total_prompts += 1;
            if prompt_chars < 20 {
                short_prompts += 1;
            }
        }

        for ae in &session.assistant_entries {
            all_timestamps.push(&ae.timestamp);
            pa.timestamps.push(ae.timestamp.clone());

            for tool in &ae.tool_uses {
                *tool_freq.entry(tool.clone()).or_insert(0) += 1;
                *pa.tool_usage.entry(tool.clone()).or_insert(0) += 1;
                total_tool_uses += 1;
            }
            pa.files.extend(ae.file_paths.iter().cloned());
            total_input_tokens += ae.input_tokens;
            total_output_tokens += ae.output_tokens;
        }
    }

    // 全体の時間範囲
    all_timestamps.sort_unstable();
    let overall_time_range = DateRange {
        start: all_timestamps.first().map(std::string::ToString::to_string),
        end: all_timestamps.last().map(std::string::ToString::to_string),
    };

    // プロジェクト別集約
    let mut projects_worked_on: Vec<ProjectStat> = project_accum
        .into_iter()
        .map(|(name, mut pa)| {
            pa.timestamps.sort();
            pa.files.sort();
            pa.files.dedup();
            ProjectStat {
                name,
                session_count: pa.session_count,
                message_count: pa.message_count,
                time_range: DateRange {
                    start: pa.timestamps.first().cloned(),
                    end: pa.timestamps.last().cloned(),
                },
                tool_usage: pa.tool_usage,
                files_touched: pa.files,
            }
        })
        .collect();
    projects_worked_on.sort_by(|a, b| {
        b.message_count
            .cmp(&a.message_count)
            .then_with(|| a.name.cmp(&b.name))
    });

    // decisions のプロジェクト別集計
    let mut dec_counts: HashMap<String, usize> = HashMap::new();
    for d in decisions {
        *dec_counts.entry(d.project.clone()).or_insert(0) += 1;
    }
    let mut decisions_by_project: Vec<DecisionsByProject> = dec_counts
        .into_iter()
        .map(|(project, count)| DecisionsByProject { project, count })
        .collect();
    decisions_by_project.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.project.cmp(&b.project))
    });

    let avg_length = total_prompt_chars.checked_div(total_prompts).unwrap_or(0);
    AggregateStats {
        projects_worked_on,
        total_user_messages: total_user,
        total_assistant_messages: total_assistant,
        total_tool_uses,
        tool_frequency: tool_freq,
        total_input_tokens,
        total_output_tokens,
        decisions_by_project,
        total_decisions: decisions.len(),
        sessions_by_hour: hour_counts,
        overall_time_range,
        prompt_stats: PromptStats {
            avg_length,
            short_prompts,
            total_prompts,
        },
        focus,
    }
}
