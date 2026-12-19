# データソース仕様

Claude Code / Codex / opencode のセッションデータの保存場所と形式。

## 保存場所

```
~/.claude/projects/{project-dir}/{session-uuid}.jsonl
~/.claude/projects/{project-dir}/{session-uuid}/subagents/agent-{id}.jsonl
```

- `{project-dir}`: 作業ディレクトリの絶対パスを `-` 区切りに変換したもの
  - 例: `/Users/nwiizo/ghq/github.com/nwiizo/nippo` → `-Users-nwiizo-ghq-github-com-nwiizo-nippo`
- `{session-uuid}`: セッション固有の UUID（例: `12141d3c-d109-4410-a6af-bbcd1e1f0755`）
- `subagents/`: サブエージェント（Agent ツール）の個別セッション

`--claude-dir` を省略すると `CLAUDE_CONFIG_DIR`、未設定なら `~/.claude` を使う。
project のディレクトリ名は通常、cwd の英数字以外を `-` に変換したもの。
長いパスでは切り詰めとハッシュ、`CLAUDE_CODE_PROJECT_DIR_NAME` 設定時は指定名になる。
collector は `projects/**/*.jsonl` を探索し、プロジェクト名には記録内の `cwd` を使う。

## JSONL 形式

1行1JSON オブジェクト。各行は独立した完全な JSON。

## エントリ型（トップレベル `type` フィールド）

| type | 用途 | nippo での扱い |
|------|------|---------------|
| `user` | ユーザーメッセージ | **収集対象** |
| `assistant` | アシスタント応答 | **収集対象** |
| `queue-operation` | セッション管理 | スキップ |
| `progress` | 進捗通知 | スキップ |
| `file-history-snapshot` | ファイル状態記録 | スキップ |
| `system` | システムメッセージ | スキップ |
| `last-prompt` | 最終プロンプト記録 | スキップ |

## user エントリ

```json
{
  "type": "user",
  "userType": "external",
  "cwd": "/path/to/working/directory",
  "sessionId": "{uuid}",
  "gitBranch": "main",
  "version": "2.1.51",
  "timestamp": "2026-03-21T03:31:05.087Z",
  "uuid": "{message-uuid}",
  "parentUuid": "{parent-uuid}",
  "isSidechain": false,
  "message": {
    "role": "user",
    "content": "string or array of content blocks"
  }
}
```

## assistant エントリ

```json
{
  "type": "assistant",
  "cwd": "/path/to/working/directory",
  "sessionId": "{uuid}",
  "gitBranch": "main",
  "timestamp": "2026-03-21T03:31:11.083Z",
  "message": {
    "role": "assistant",
    "id": "msg_example",
    "model": "claude-opus-4-6",
    "content": [/* content blocks */],
    "usage": {
      "input_tokens": 9411,
      "output_tokens": 200
    }
  }
}
```

同じ応答の思考・本文・ツール呼び出しが別々の行に保存されることがある。
collector は同じセッションの `message.id` ごとに応答を1件と数える。各行に繰り返し記録された
`usage.input_tokens` と `usage.output_tokens` も一度だけ加算し、後続行で値が増えた場合は差分を使う。
ツール呼び出しと操作時刻は各行から取る。行の `uuid` が異なれば、同時刻の同名ツールも別々に数える。
期間を指定した場合は、同じ応答の期間開始前の使用量を分割ファイルからも確認し、期間内の増分を計上する。
応答 ID がない旧形式は従来どおり行単位で集計する。表示するトークン数は保存された値の集計で、
請求額やキャッシュ込みの入力総量を表すものではない。[Anthropic の使用量集計](https://code.claude.com/docs/en/agent-sdk/cost-tracking#track-per-step-usage)

## content ブロック型

| type | 内容 |
|------|------|
| `text` | テキスト応答（`{type: "text", text: "..."}`) |
| `tool_use` | ツール呼び出し（`{type: "tool_use", name: "Read", input: {...}}`) |
| `tool_result` | ツール実行結果 |
| `thinking` | 思考ブロック（内部推論） |

user メッセージの content は `string`（単純テキスト）または `array`（content ブロック配列）のどちらか。

`isMeta: true`、`isSynthetic: true`、`isCompactSummary: true`、または `origin.kind` が `peer` /
`task-notification` / `coordinator` / `auto-continuation` / `unclassified` の発言は、
自動挿入されたものとして保持する。通常出力と `decisions` からは除外し、
`--include-prompt-noise` を指定すると `user_prompts` に `is_meta: true` を付けて出力する。
印がない旧形式、`human` / `channel` / 未知の origin は、本文の定型ノイズ判定を適用する。
`isSidechain: true` の user 行は従来どおり読み飛ばし、このオプションの対象にはしない。

claude.ai のプロジェクト連携で動くリモートセッションでは、本人の発言が `<relay>` / `<wake>` の
封筒に包まれて記録される。`<relay>` は `author="user"` の `<cited>`、`<wake>` は `from="human"` の
`<message>` の本文だけを本人の発言として扱い、行の由来の印より優先する。コーディネータの
`<note>` や `author="coordinator"` の引用は除く。本人の発言を含まない封筒は自動挿入分として
扱い、閉じタグがないなど想定外の形の場合は原文と元の判定をそのまま使う。

## Codex の保存場所

```
~/.codex/history.jsonl
~/.codex/state_5.sqlite
~/.codex/logs_2.sqlite
```

- `history.jsonl`: user prompt 履歴。ファイルがない場合や、一部のセッションの記録がない場合も収集可能
- `state_5.sqlite`: thread の一覧と `cwd` / `git_branch` / `rollout_path` などのメタデータ
- `rollout_path` が指す rollout JSONL: user / assistant メッセージ、ツール呼び出し、トークン使用量、変更ファイル
- `logs_2.sqlite`: 内部診断ログ。`nippo` では**日報の主データソースに使わない**

`history.jsonl` または `state_5.sqlite` があれば Codex のデータありと判定する。
`--codex-dir` を省略すると `CODEX_HOME`、未設定なら `~/.codex` を使う。
空の環境変数も未設定として扱う。両 source とも CLI の明示的なディレクトリ指定を優先する。
history と SQLite の両方からセッション ID を集め、対応する rollout を読み取る。
rollout が存在しない、または読めない場合も、history に残っている発言は収集する。

Codex の `history.persistence` や `history.max_bytes` により history が欠けても、
SQLite に登録された rollout のユーザー発言は収集できる。
`config.toml` の `sqlite_home` は自動解決しないため、DB を別の場所へ移した構成では
現在の収集範囲が history に限られることがある。SQLite は読み取り専用で開く。
Codex や opencode が終了した後の WAL モードの DB は、読み取り専用の接続では開けない。
`-wal` ファイルがない場合は全データが本体にあるため、変更されない DB として開き直す。

## Codex history.jsonl エントリ

```json
{
  "session_id": "019d8a74-1bc5-7f70-ae36-35d80a42681f",
  "ts": 1776144399,
  "text": "https://github.com/nwiizo/nippo/issues/6 を参考に修正してほしいです。"
}
```

- `session_id`: thread ID
- `ts`: Unix timestamp（秒）
- `text`: user prompt

## Codex threads テーブル（使用列）

```sql
SELECT id, cwd, git_branch, rollout_path FROM threads;
```

- `id`: history の `session_id` と対応
- `cwd`: プロジェクトパス
- `git_branch`: ブランチ名
- `rollout_path`: user / assistant の会話を含む rollout JSONL へのパス

## Codex rollout のユーザー発言

`type: "response_item"` のうち、payload が `type: "message"`、`role: "user"` の
記録を収集する。`content` 配列の `input_text` を改行で連結し、空の本文を除外する。
同じ発言の通知である `event_msg` の `user_message` は加算しない。

Codex のメッセージでは、`internal_chat_message_metadata_passthrough.content_item_metadata` が content と同じ長さで、
対応する `provenance.type` が `harness` / `agents_md` / `skills` / `developer_instructions` / `tool`
のブロックは自動挿入分として分離する。
同じ message に本人の本文が混在していても、本人の本文は残す。
調査用出力では分離した本文に `is_meta: true` を付ける。その他の prompt は従来の
`text` / `timestamp` のみ。metadata がない・配列長が不一致・未知の由来の場合は従来の本文判定を使う。
この metadata は内部形式の観測結果であり、公開された固定形式とは扱わない。

日付条件は記録の `timestamp` に適用し、プロンプトノイズは他の収集元と同じ処理で
除外する。対象期間にユーザー発言がなく、assistant 側の記録だけがあるセッションは
収集しない。

ユーザー発言の時刻は history と同じ秒単位の UTC 表記へ揃える。
それぞれの保存先で時刻と本文が一致する重複を除いた後、history の
発言ごとに同じ本文で時刻が最も近い rollout の発言を 1 件ずつ照合し、history 側を残す。
照合されなかった発言は両方の保存先から残す。
両方に共通するメッセージ ID がないため、同一発言かどうかの判断は本文と時刻に基づく。
照合には省略前の本文を使い、照合後に従来と同じ長さへ制限する。

## Codex の子エージェントとファイル操作

子の rollout の先頭（`ordinal: 0`）に `subagent_history_start_ordinal` があれば、
それより小さい `ordinal` の記録は親から引き継いだ文脈として読み飛ばす。
この境界に達した行から子の発言、操作、使用量を集計する。境界情報がない履歴は従来どおり読む。
[Codex 0.172.0 の履歴境界の定義](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/protocol/src/protocol.rs#L3612-L3617)

`files_touched` は、従来の `exec_command_end` / `patch_apply_end` に加え、
rollout の `event_msg.item_completed` からも取得する。`CommandExecution` は成功時の解析済みパス、
`FileChange` は成功時の変更元・移動先、`ImageView` は表示した画像、画像生成は保存に成功したパスを使う。
ツール回数は引き続きモデルの呼び出し記録から数える。公開 App Server API と保存済み rollout では
イベント名と項目の表記が異なる。[App Server の完了通知](https://learn.chatgpt.com/docs/app-server#file-change-approvals)・[0.172.0 の内部項目型](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/protocol/src/items.rs)

## Codex のトークン使用量

ローカル rollout の `token_usage_record`（`usage` / `thread_token_usage`）と、
旧来の `event_msg.token_count`（`info.last_token_usage` / `info.total_token_usage`）を読む。
累計値がある場合は前の記録との差分を加算し、同じ使用量の再通知や新旧形式の併記を二重計上しない。
`response_id` が同じ `token_usage_record` も重複を除く。
期間より前の累計値を読んでから期間内の増分を集計するため、前日の再通知を今日に加算しない。
累計値がない旧記録や累計値がリセットされた場合は、その記録の単回使用量を使う。
欠けた記録の復元や、ログ外の課金額の推定は行わない。

## opencode の保存場所

```
~/.local/share/opencode/opencode.db
~/.local/share/opencode/opencode-dev.db
```

- `opencode.db`: prod ビルドのメイン SQLite。セッション本体・メッセージ・パート・プロジェクトを保持
- `opencode-dev.db`: dev ビルドの SQLite。存在すれば同じスキーマとして併読する
- session_diff/ など `storage/` 配下の JSON は差分キャッシュで、`nippo` では読まない

## opencode のスキーマ（使用列）

```sql
-- 各セッションのメタデータ
SELECT id, project_id, directory, time_created, time_updated FROM session;

-- session に対応するプロジェクト（`global` はホーム作業）
SELECT id, worktree FROM project;

-- 会話ログ。data は JSON 文字列
SELECT id, session_id, time_created, data FROM message
ORDER BY session_id, time_created, id;

-- message に紐づくパート（テキスト・tool 呼び出し・reasoning など）
SELECT id, message_id, session_id, time_created, data FROM part
ORDER BY session_id, time_created, id;
```

- `session.directory`: 実行時の cwd。project.worktree より優先し、空か `/` なら worktree にフォールバック
- `time_created` / `time_updated`: Unix ミリ秒（他ソースと違うので秒換算に注意）
- `message.data`: `{"role":"user"|"assistant","tokens":{"input","output"},"time":{...}}` の JSON
- `part.data`: `type` によって形が変わる
  - `text` → `{"type":"text","text":"..."}`（user / assistant 双方の本文）
  - `tool` → `{"type":"tool","tool":"read","state":{"input":{"filePath":"..."}}}`（tool_uses と file_paths を抽出）
  - `step-start` / `step-finish` / `reasoning` → 集計しない

user message に複数の text part がある場合は改行で連結して 1 件として数える。
`synthetic: true` または `ignored: true` の text part は利用者自身の指示ではないため除外する。

`nippo` は message を先に読んで `user` / `assistant` のロールを確定し、その message_id に
属する part を走査して text と tool を紐づける。tool 名は `data.tool`、ファイルパスは
`read` / `edit` / `write` の `input.filePath` のみを対象にする（bash などの
コマンドラインからのパス推定は行わない）。

## コレクター CLI オプション

```bash
nippo collect [OPTIONS]
```

| オプション | 説明 | デフォルト |
|-----------|------|----------|
| `--days N` | 今日を含む過去N日分を収集（ローカル日付基準、0 = 全期間） | `1` |
| `--from YYYY-MM-DD` | 開始日（`--days` より優先） | なし |
| `--to YYYY-MM-DD` | 終了日 | なし（今日） |
| `--period PERIOD` | 名前付き期間（`--days` より優先） | なし |
| `--project NAME` | プロジェクト名でフィルタ（部分一致） | なし |
| `--stats-only` | セッション詳細を省略し統計のみ出力 | `false` |
| `--include-prompt-noise` | 定型通知・画像プレースホルダ・短い肯定応答なども含める | `false` |
| `--include-self` | コマンドを実行している Claude Code / Codex セッションも含める | `false` |
| `--max-sessions N` | 出力するセッション数の上限（0 = 無制限） | `0` |
| `--format json\|summary` | 出力形式 | `json` |
| `--source auto\|claude\|codex\|opencode\|all` | データソース選択 | `auto` |
| `--claude-dir PATH` | Claude データディレクトリ | `CLAUDE_CONFIG_DIR` または `~/.claude` |
| `--codex-dir PATH` | Codex データディレクトリ | `CODEX_HOME` または `~/.codex` |
| `--opencode-dir PATH` | opencode データディレクトリ | `~/.local/share/opencode` |

`--period` の値: `today`, `yesterday`, `this-week`, `last-week`, `week-before-last`, `this-month`, `last-month`, `month-before-last`

優先順位: `--period` > `--from`/`--to` > `--days`

日付境界は実行環境のローカルタイムゾーン基準。`--days 1` は「今日」、`--days 7` は「今日を含む過去7日」を意味する。

`meta.nippo_version` は出力を生成した nippo の版を返す。
JSON の `meta.period.from` と `meta.period.to` は指定した日付範囲の両端を含む。
`meta.period.timezone` は境界の基準になった IANA タイムゾーン名を返し、OS から名前を
取得できない場合は UTC オフセットを返す。`--days 0` では両端が `null` になる。
`--from` だけを指定した場合の終了日は今日、`--to` だけを指定した場合の開始日は `null` になる。
プロジェクト総数は `stats.projects_worked_on` の要素数から求める。
`stats.prompt_stats` の長さは Unicode のスカラー値で数え、20 文字未満を短いプロンプトとする。

既定では、AGENTS.md の指示・環境情報、スラッシュコマンド展開、ハーネス通知、
画像プレースホルダ、中断通知、compact の導入文、短い肯定応答を user エントリから除外する。
対応する assistant エントリは
同じ ID の通常プロンプトと統合されている場合だけ、ツール使用や変更ファイルの集計に残る。
統合後に意味のある user prompt がないセッションは、定期実行やコマンド展開だけの記録として
セッション全体を除外する。除外前の記録が必要な場合は `--include-prompt-noise` を指定する。
このオプションは user メッセージ数にもノイズを含めるが、`decisions` は引き続き本人の
判断候補だけを対象にする。自動挿入分と本文・時刻が同一の本人の発言は別の記録として保持する。
通常出力は自動実行・委譲作業を網羅した成果台帳ではない。

収集後は同じ `session_id` の記録を 1 件に統合する。`time_range` は最初から最後まで、
プロンプトは timestamp・本文・自動挿入の区分の組み合わせで重複除去する。assistant エントリは全項目が
一致する重複を除外してから、メッセージ・ツール使用・トークンを合算する。
`--max-sessions` は統合後のセッションを最新順に並べてから適用する。

`CLAUDE_CODE_SESSION_ID` または `CODEX_THREAD_ID` が設定されている場合、その値と
完全一致するセッションは既定で除外する。時刻やメッセージ数を使った推測では除外しない。

JSON の `render_helpers` はローカル時刻のセッション範囲、30 分未満の間隔でつながる
最長作業ブロック、使用回数上位 5 ツールを返す。元データから毎回算出する表示補助で、
`sessions` と `stats` の既存項目は維持する。

`--source auto` の判定:

- `CODEX_THREAD_ID` があるときは `codex`
- それ以外は Claude Code のデータがあれば `claude`
- Claude がなく Codex があれば `codex`
- Claude も Codex もなく opencode のデータがあれば `opencode`
- 明示的に混ぜたいときだけ `--source all`（利用可能な全ソースをマージ）

## 形式と仕様の確認範囲（2026-11-30）

Claude Code 2.1.332 の保存済み履歴で、応答 ID と使用量が複数行に繰り返される例と
`isCompactSummary` を確認した。Codex CLI 0.172.0 の rollout では、スキル本文の由来、
子エージェントの履歴境界、ファイル操作の完了記録を同版の公式ソースと照合した。
`developer_instructions` と `tool` は公式の型定義で確認した。[Codex の由来情報の定義](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/protocol/src/models/item_metadata.rs#L55-L82)

以前の調査では Claude の `isMeta` を 2.1.273 / 2.1.281、Codex の provenance と
`token_usage_record` を 0.166.0 の保存済み履歴で確認した。
内部 JSONL と `state_5.sqlite` の列構成は将来変わり得る。クラウド専用・保存を無効にした
セッションや、参照できない rollout は復元しない。

- [Claude Code のセッション保存先](https://code.claude.com/docs/en/agent-sdk/sessions)
- [Claude Code の環境変数](https://code.claude.com/docs/en/env-vars)
- [Claude Agent SDK の MessageOrigin](https://code.claude.com/docs/en/agent-sdk/typescript#sdkmessageorigin)
- [Codex の設定と保存先](https://learn.chatgpt.com/docs/config-file/config-advanced)
- [Codex の設定一覧](https://learn.chatgpt.com/docs/config-file/config-reference)

プロンプトは全 source 共通で先頭500文字（Unicode scalar values）まで保持する。
実際に切り詰めた場合だけ `...` を付ける。APIへの入力全量や完全な原文の保管用途には使わない。
