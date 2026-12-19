//! 人が読む要約テキストを組み立てる。

use std::fmt::Write;

use super::{CollectorOutput, SourceMeta};

/// 人間が読みやすいサマリーテキストを生成する
pub fn format_summary(output: &CollectorOutput) -> String {
    let mut buf = String::new();
    let s = &output.stats;

    if output.meta.total_sessions == 0 {
        writeln!(
            buf,
            "指定期間（{}）にセッションデータが見つかりませんでした。",
            output.meta.filter_label
        )
        .ok();
        writeln!(buf, "ソース: {}", format_source_line(&output.meta.source)).ok();
        writeln!(buf).ok();
        writeln!(buf, "ヒント:").ok();
        writeln!(buf, "  - 期間を広げてみてください: --days 7 や --days 30").ok();
        writeln!(
            buf,
            "  - プロジェクトフィルタを外してみてください（--project を省略）"
        )
        .ok();
        writeln!(buf, "  - 全期間を確認: --days 0").ok();
        return buf;
    }

    writeln!(buf, "ソース: {}", format_source_line(&output.meta.source)).ok();
    writeln!(
        buf,
        "期間: {} | セッション: {} | プロジェクト: {} | 判断の候補: {}",
        output.meta.filter_label,
        output.meta.total_sessions,
        s.projects_worked_on.len(),
        output.decisions.len(),
    )
    .ok();
    writeln!(
        buf,
        "メッセージ: user {} / assistant {} | ツール使用: {}",
        s.total_user_messages, s.total_assistant_messages, s.total_tool_uses,
    )
    .ok();
    writeln!(
        buf,
        "トークン: input {} / output {}",
        s.total_input_tokens, s.total_output_tokens,
    )
    .ok();
    writeln!(
        buf,
        "集中: {} ブロック | 最長: {} 分 | プロジェクト切替: {} 回",
        s.focus.focus_blocks, s.focus.longest_focus_minutes, s.focus.context_switches,
    )
    .ok();

    if !s.projects_worked_on.is_empty() {
        writeln!(buf).ok();
        writeln!(buf, "プロジェクト:").ok();
        for p in &s.projects_worked_on {
            writeln!(
                buf,
                "  {:<30} {:>3} セッション  {:>6} メッセージ",
                p.name, p.session_count, p.message_count,
            )
            .ok();
        }
    }

    if !s.tool_frequency.is_empty() {
        writeln!(buf).ok();
        writeln!(buf, "ツール:").ok();
        let mut tools: Vec<_> = s.tool_frequency.iter().collect();
        tools.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        #[expect(
            clippy::cast_precision_loss,
            reason = "a display percentage; tool counts stay far below 2^52"
        )]
        let total = s.total_tool_uses.max(1) as f64;
        for (name, count) in tools.iter().take(8) {
            let pct = (f64::from(**count) / total) * 100.0;
            writeln!(buf, "  {name:<12} {count:>5} ({pct:.1}%)").ok();
        }
    }

    if !output.decisions.is_empty() {
        writeln!(buf).ok();
        writeln!(
            buf,
            "判断の候補として抽出した発言（{}件）",
            output.decisions.len()
        )
        .ok();
        for d in output.decisions.iter().take(5) {
            let mut chars = d.user_prompt.chars();
            let excerpt: String = chars.by_ref().take(60).collect();
            let ellipsis = if chars.next().is_some() { "…" } else { "" };
            writeln!(buf, "  [{}] {excerpt}{ellipsis}", d.project).ok();
        }
        if output.decisions.len() > 5 {
            writeln!(buf, "  ... 他 {} 件", output.decisions.len() - 5).ok();
        }
    }

    buf
}

fn format_source_line(source: &SourceMeta) -> String {
    let resolved = if source.resolved.is_empty() {
        "なし".to_string()
    } else {
        source.resolved.join(", ")
    };

    format!("requested {} | resolved {}", source.requested, resolved)
}
