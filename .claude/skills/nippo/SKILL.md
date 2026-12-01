---
name: nippo
description: Claude Code・Codex・opencode の作業履歴から、日本語の日報、進捗報告、自己評価、振り返りを作る。nippo の指定や、AI との作業履歴をまとめる依頼に使う。通常のコードレビューや実装計画は対象外。
argument-hint: "[mode] [days|period] [project] [source]"
allowed-tools: Read, Write, Glob, Bash(nippo *), Bash(cargo run -q -p nippo *), Bash(mkdir -p reports), Bash(mkdir -p tmp), Bash(mktemp -d tmp/nippo.XXXXXX), Bash(rm -f tmp/nippo.*/raw.json), Bash(rmdir tmp/nippo.*), Bash(gh issue list *)
context: fork
model: inherit
---

# Nippo

`$ARGUMENTS` から目的・期間・プロジェクト・source を読み取り、[共通の実行手順](docs/report-workflow.md) に従う。
引数なしの `/nippo` は今日の日報を作る。参照先は `${CLAUDE_SKILL_DIR}` を基準に解決し、
成果物は呼び出し元の `reports/` に保存する。

例: `/nippo daily`、`/nippo daily yesterday all`、`/nippo insight 30 nippo`、
`/nippo review 90 codex`、`/nippo plan`、`/nippo ledger`。

## 選んだモードの資料だけを読む

| モード | テンプレート |
| --- | --- |
| default / daily | [日報](docs/templates/nippo-template.md) |
| reflection | [振り返り](docs/templates/reflection-template.md) |
| guide | [学習ガイド](docs/templates/guide-template.md) |
| report | [進捗報告](docs/templates/report-template.md) |
| review | [自己評価](docs/templates/review-template.md) |
| insight | [仕事の傾向](docs/templates/insight-template.md) |
| trend | [期間の変化](docs/templates/trend-template.md) |
| plan | [次の実験](docs/templates/plan-template.md) |

reflection / guide / insight / plan は [リフレクション理論](docs/reflection-theory.md) も読む。
欠測や source の質問では [データソース](docs/data-sources.md) を読む。
本文を書くモードでは、[根拠と保存結果の確認](docs/report-quality.md) に従い、選択・理由・記録にある代償を読者に伝える。
brief は CLI の要約をそのまま保存し、ledger は CLI の結果を伝える。保存した成果物のパスを添える。
日報の後は `/nippo ledger` を案内するが、自動実行しない。
