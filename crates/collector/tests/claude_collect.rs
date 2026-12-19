use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

fn collect(dir: &Path, extra_args: &[&str]) -> Result<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_nippo"))
        .args(["collect", "--source", "claude", "--days", "0"])
        .arg("--claude-dir")
        .arg(dir)
        .args(extra_args)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env("TZ", "UTC")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).context("parse collect JSON")
}

fn write_session(dir: &Path, name: &str, entries: &[Value]) -> Result<()> {
    fs::create_dir_all(dir.join("projects/demo"))?;
    let lines = entries
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(dir.join("projects/demo").join(name), lines)?;
    Ok(())
}

fn user(text: Value, is_meta: Option<bool>) -> Value {
    let mut entry = json!({
        "type": "user", "sessionId": "s1", "cwd": "/tmp/demo",
        "timestamp": "2026-10-07T03:00:00Z", "message": {}
    });
    entry["message"]["content"] = text;
    if let Some(is_meta) = is_meta {
        entry["isMeta"] = json!(is_meta);
    }
    entry
}

fn assistant() -> Value {
    json!({
        "type": "assistant", "sessionId": "s1", "cwd": "/tmp/demo",
        "timestamp": "2026-10-07T03:01:00Z",
        "message": {
            "content": [{"type": "tool_use", "name": "Edit", "input": {"file_path": "/tmp/demo/main.rs"}}],
            "usage": {"input_tokens": 100, "output_tokens": 10}
        }
    })
}

#[test]
fn split_response_counts_usage_once_and_preserves_each_tool_block() -> Result<()> {
    let dir = tempdir()?;
    let mut first = assistant();
    first["uuid"] = json!("row-1");
    first["message"]["id"] = json!("response-1");
    let mut second = first.clone();
    second["uuid"] = json!("row-2");
    let mut third = first.clone();
    third["uuid"] = json!("row-3");
    third["timestamp"] = json!("2026-10-07T03:02:00Z");
    let mut summary = user(json!("Rust にする"), None);
    summary["isCompactSummary"] = json!(true);
    write_session(
        dir.path(),
        "a.jsonl",
        &[
            user(json!("作業を始めてください"), None),
            summary,
            first.clone(),
        ],
    )?;
    write_session(dir.path(), "b.jsonl", &[first, second, third])?;
    let output = collect(dir.path(), &[])?;
    let session = &output["sessions"][0];
    assert_eq!(session["message_counts"]["assistant"], 1);
    assert_eq!(session["tool_usage"]["Edit"], 3);
    assert_eq!(session["total_input_tokens"], 100);
    assert_eq!(session["total_output_tokens"], 10);
    assert_eq!(output["stats"]["total_user_messages"], 1);
    assert_eq!(output["decisions"], json!([]));
    Ok(())
}

#[test]
fn repeated_usage_across_midnight_keeps_only_the_new_increment() -> Result<()> {
    let dir = tempdir()?;
    let mut before = assistant();
    before["message"]["id"] = json!("one-response");
    before["timestamp"] = json!("2026-10-07T08:59:59.999+09:00");
    let mut after = before.clone();
    after["timestamp"] = json!("2026-10-07T00:00:00.001Z");
    after["message"]["usage"]["output_tokens"] = json!(13);
    write_session(dir.path(), "before.jsonl", &[before])?;
    fs::File::options()
        .write(true)
        .open(dir.path().join("projects/demo/before.jsonl"))?
        .set_modified(std::time::SystemTime::UNIX_EPOCH)?;
    write_session(
        dir.path(),
        "after.jsonl",
        &[user(json!("作業を確認してください"), None), after],
    )?;
    let output = collect(dir.path(), &["--from", "2026-10-07", "--to", "2026-10-07"])?;
    let session = &output["sessions"][0];
    assert_eq!(session["message_counts"]["assistant"], 0);
    assert_eq!(session["total_input_tokens"], 0);
    assert_eq!(session["total_output_tokens"], 3);
    assert_eq!(session["tool_usage"]["Edit"], 1);
    assert_eq!(session["time_range"]["start"], "2026-10-07T00:00:00.001Z");
    Ok(())
}

#[test]
fn meta_prompts_are_optional_but_never_decisions() -> Result<()> {
    let dir = tempdir()?;
    write_session(
        dir.path(),
        "session.jsonl",
        &[
            user(json!("Rust にする"), None),
            user(json!("テストを追加する"), Some(false)),
            user(json!("Go にする"), Some(true)),
            user(
                json!([{"type": "text", "text": "Python にする"}]),
                Some(true),
            ),
            user(
                json!("Another Claude session sent a message: Java にする"),
                None,
            ),
            user(json!("[Cross-session idle notice] Go にする"), None),
            assistant(),
        ],
    )?;
    let normal = collect(dir.path(), &[])?;
    assert_eq!(normal["stats"]["total_user_messages"], 2);
    assert_eq!(normal["stats"]["total_assistant_messages"], 1);
    assert_eq!(normal["decisions"].as_array().map(Vec::len), Some(1));
    assert_eq!(normal["decisions"][0]["user_prompt"], "Rust にする");
    for prompt in normal["sessions"][0]["user_prompts"]
        .as_array()
        .context("prompts")?
    {
        assert!(prompt.get("is_meta").is_none());
    }

    let diagnostic = collect(dir.path(), &["--include-prompt-noise"])?;
    assert_eq!(diagnostic["stats"]["total_user_messages"], 6);
    assert_eq!(diagnostic["stats"]["total_assistant_messages"], 1);
    assert_eq!(diagnostic["decisions"], normal["decisions"]);
    let prompts = diagnostic["sessions"][0]["user_prompts"]
        .as_array()
        .context("prompts")?;
    assert_eq!(
        prompts
            .iter()
            .filter(|prompt| prompt["is_meta"] == true)
            .count(),
        2
    );
    assert_eq!(
        diagnostic["sessions"][0]["files_touched"],
        json!(["main.rs"])
    );
    Ok(())
}

#[test]
fn meta_only_sessions_are_available_for_diagnostics() -> Result<()> {
    let dir = tempdir()?;
    write_session(
        dir.path(),
        "session.jsonl",
        &[user(json!("Rust にする"), Some(true)), assistant()],
    )?;
    assert_eq!(collect(dir.path(), &[])?["meta"]["total_sessions"], 0);
    let diagnostic = collect(dir.path(), &["--include-prompt-noise"])?;
    assert_eq!(diagnostic["meta"]["total_sessions"], 1);
    assert_eq!(diagnostic["stats"]["total_user_messages"], 1);
    assert_eq!(diagnostic["stats"]["total_assistant_messages"], 1);
    assert_eq!(
        diagnostic["sessions"][0]["user_prompts"][0]["text"],
        "Rust にする"
    );
    assert_eq!(diagnostic["decisions"], json!([]));
    Ok(())
}

#[test]
fn merging_keeps_identical_human_and_meta_prompts_distinct() -> Result<()> {
    let dir = tempdir()?;
    write_session(
        dir.path(),
        "meta.jsonl",
        &[user(json!("Rust にする"), Some(true))],
    )?;
    write_session(
        dir.path(),
        "human.jsonl",
        &[user(json!("Rust にする"), None)],
    )?;
    let normal = collect(dir.path(), &[])?;
    assert_eq!(normal["stats"]["total_user_messages"], 1);
    assert_eq!(normal["decisions"].as_array().map(Vec::len), Some(1));
    let diagnostic = collect(dir.path(), &["--include-prompt-noise"])?;
    assert_eq!(diagnostic["stats"]["total_user_messages"], 2);
    assert_eq!(diagnostic["decisions"], normal["decisions"]);
    Ok(())
}

#[test]
fn recognizes_explicit_synthetic_origins_without_dropping_legacy_input() -> Result<()> {
    let dir = tempdir()?;
    let mut entries = Vec::new();
    for kind in [
        "human",
        "channel",
        "future-origin",
        "peer",
        "task-notification",
        "coordinator",
        "auto-continuation",
        "unclassified",
    ] {
        let mut entry = user(json!(format!("{kind} にする")), None);
        entry["origin"] = json!({"kind": kind});
        entries.push(entry);
    }
    let mut synthetic = user(json!("synthetic にする"), None);
    synthetic["isSynthetic"] = json!(true);
    entries.push(synthetic);
    entries.push(user(json!("legacy にする"), None));
    write_session(dir.path(), "session.jsonl", &entries)?;
    let normal = collect(dir.path(), &[])?;
    assert_eq!(normal["stats"]["total_user_messages"], 4);
    assert_eq!(normal["decisions"].as_array().map(Vec::len), Some(4));
    let diagnostic = collect(dir.path(), &["--include-prompt-noise"])?;
    assert_eq!(diagnostic["stats"]["total_user_messages"], 10);
    assert_eq!(diagnostic["decisions"], normal["decisions"]);
    Ok(())
}

#[test]
fn truncates_only_prompts_exceeding_five_hundred_characters() -> Result<()> {
    for character in ["a", "あ", "🦀"] {
        for length in [0, 499, 500, 501] {
            let dir = tempdir()?;
            let prompt = character.repeat(length);
            write_session(dir.path(), "session.jsonl", &[user(json!(prompt), None)])?;
            let output = collect(dir.path(), &[])?;
            if length == 0 {
                assert_eq!(output["meta"]["total_sessions"], 0);
            } else {
                let expected = if length > 500 {
                    format!("{}...", character.repeat(500))
                } else {
                    prompt
                };
                assert_eq!(output["sessions"][0]["user_prompts"][0]["text"], expected);
            }
        }
    }
    Ok(())
}

#[test]
fn remote_envelopes_keep_only_the_users_own_words() -> Result<()> {
    let dir = tempdir()?;
    let padding = "前置き".repeat(200);
    let relay = format!(
        r#"<relay from="coordinator" session="session_01" current-time="2026-12-15T10:00:00Z" reason="spawn">
  The note below was written by the coordinator session, a Claude session, not by your user.
  <note>{padding} Go にする</note>
  <cited id="cmsg_01" author="coordinator" at="2026-12-15T09:58:00Z" where="timeline">Python にする</cited>
  <cited id="cmsg_02" author="user" at="2026-12-15T09:59:00Z" where="timeline">
      Rust にする &amp; テストを足す
  </cited>
</relay>"#
    );
    let wake = r#"<wake reason="mention" current-time="2026-12-15T10:05:00Z">
  <project id="chan_01" type="project">
    <message trigger="false" from="claude" trust="peer">Java にする</message>
    <message trigger="true" from="human" trust="principal">CI は後回しにする</message>
  </project>
</wake>"#;
    let coordinator_only =
        r#"<relay from="coordinator" reason="spawn"><note>Kotlin にする</note></relay>"#;
    let mut relayed = user(json!(relay), None);
    relayed["origin"] = json!({"kind": "coordinator"});
    write_session(
        dir.path(),
        "session.jsonl",
        &[
            relayed,
            user(json!([{"type": "text", "text": wake}]), None),
            user(json!(coordinator_only), None),
            user(json!("<relay> を剥がす処理にする"), None),
            assistant(),
        ],
    )?;

    let normal = collect(dir.path(), &[])?;
    let prompts: Vec<&str> = normal["decisions"]
        .as_array()
        .context("decisions")?
        .iter()
        .filter_map(|decision| decision["user_prompt"].as_str())
        .collect();
    assert_eq!(
        prompts,
        [
            "<relay> を剥がす処理にする",
            "CI は後回しにする",
            "Rust にする & テストを足す",
        ]
    );

    let diagnostic = collect(dir.path(), &["--include-prompt-noise"])?;
    let meta: Vec<&str> = diagnostic["sessions"][0]["user_prompts"]
        .as_array()
        .context("prompts")?
        .iter()
        .filter(|prompt| prompt["is_meta"] == true)
        .filter_map(|prompt| prompt["text"].as_str())
        .collect();
    assert_eq!(meta, [coordinator_only]);
    Ok(())
}

#[test]
fn split_command_and_subagent_records_stay_one_session() -> Result<()> {
    let dir = tempdir()?;
    let mut command = user(
        json!("<command-message>nippo</command-message>\n<command-name>/nippo</command-name>"),
        None,
    );
    command["timestamp"] = json!("2026-10-07T03:00:08Z");
    let mut caveat = user(
        json!("<local-command-caveat>Caveat: generated by local commands</local-command-caveat>"),
        None,
    );
    caveat["timestamp"] = json!("2026-10-07T03:05:01Z");
    write_session(dir.path(), "s1.jsonl", &[command, caveat])?;
    fs::create_dir_all(dir.path().join("projects/demo/s1/subagents"))?;
    let mut sidechain_prompt = user(json!("集計して"), None);
    sidechain_prompt["isSidechain"] = json!(true);
    let mut subagent = assistant();
    subagent["isSidechain"] = json!(true);
    write_session(
        dir.path(),
        "s1/subagents/agent-a1.jsonl",
        &[sidechain_prompt, subagent],
    )?;

    let diagnostic = collect(dir.path(), &["--include-prompt-noise"])?;
    assert_eq!(diagnostic["meta"]["total_sessions"], 1);
    let session = &diagnostic["sessions"][0];
    assert_eq!(session["session_id"], "s1");
    assert_eq!(session["message_counts"]["user"], 2);
    assert_eq!(session["message_counts"]["assistant"], 1);
    assert_eq!(session["tool_usage"]["Edit"], 1);
    assert_eq!(session["time_range"]["start"], "2026-10-07T03:00:08Z");
    assert_eq!(session["time_range"]["end"], "2026-10-07T03:05:01Z");
    assert_eq!(
        diagnostic["stats"]["projects_worked_on"][0]["session_count"],
        1
    );
    Ok(())
}

#[test]
fn prompt_stats_count_characters_not_bytes() -> Result<()> {
    let dir = tempdir()?;
    let mut long = user(json!("a".repeat(30)), None);
    long["timestamp"] = json!("2026-10-07T03:02:00Z");
    write_session(
        dir.path(),
        "session.jsonl",
        &[user(json!("日本語のプロンプトを短く書く"), None), long],
    )?;
    let stats = &collect(dir.path(), &[])?["stats"]["prompt_stats"];
    assert_eq!(stats["total_prompts"], 2);
    assert_eq!(stats["short_prompts"], 1);
    assert_eq!(stats["avg_length"], 22);
    Ok(())
}
