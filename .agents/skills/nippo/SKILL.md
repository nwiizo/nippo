---
name: nippo
description: Claude Code・Codex・opencode の作業履歴から、日本語の日報、進捗報告、自己評価、振り返りを作る。nippo の指定や、AI との作業履歴をまとめる依頼に使う。通常のコードレビューや実装計画は対象外。
---

# Nippo

Use the requested audience, period, project, and source to select a mode in
[the shared workflow](docs/report-workflow.md). A bare `$nippo` creates today's daily report.
Resolve references relative to this skill's directory and save the result under the caller's `reports/`.

Examples: `$nippo daily`, `$nippo daily yesterday all`, `$nippo insight 30 nippo`,
`$nippo review 90 codex`, `$nippo plan`, `$nippo ledger`.

## Read only the selected references

| Mode | Template |
| --- | --- |
| default / daily | [Daily report](docs/templates/nippo-template.md) |
| reflection | [Reflection](docs/templates/reflection-template.md) |
| guide | [Learning guide](docs/templates/guide-template.md) |
| report | [Progress report](docs/templates/report-template.md) |
| review | [Self-evaluation](docs/templates/review-template.md) |
| insight | [Work patterns](docs/templates/insight-template.md) |
| trend | [Changes over time](docs/templates/trend-template.md) |
| plan | [Next experiment](docs/templates/plan-template.md) |

For reflection, guide, insight, or plan, also read [reflection theory](docs/reflection-theory.md).
For missing data or source questions, read [data sources](docs/data-sources.md).
For narrative reports, use [the evidence and saved-report checks](docs/report-quality.md)
to support each choice, its reason, and any recorded trade-off. For brief, save the CLI
summary verbatim. For ledger, report the CLI result. Include the path to the saved artifact;
after a daily report, mention `$nippo ledger` without running it automatically.
