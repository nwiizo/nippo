//! claude.ai のプロジェクト連携で動くリモートセッションの封筒を開く。
//!
//! リモートセッションでは本人の発言が `<relay>` / `<wake>` に包まれて記録される。
//! 封筒にはコーディネータ（別の Claude セッション）が書いた注記も入るため、
//! 本人が書いた要素の本文だけを取り出す。XML として厳密には解釈せず、
//! 想定した形でなければ呼び出し側が原文をそのまま使う。

/// 封筒から読み取った発言の帰属。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Envelope {
    /// 本人の発言。複数あれば空行で連結する。
    Human(String),
    /// 本人の発言を含まない封筒。コーディネータなどが書いた内容だけを持つ。
    AgentOnly,
}

/// 封筒の種類ごとの、本人の発言を表す要素と属性。
struct Kind {
    root: &'static str,
    element: &'static str,
    attribute: &'static str,
    human: &'static str,
}

const KINDS: [Kind; 2] = [
    Kind {
        root: "relay",
        element: "cited",
        attribute: "author",
        human: "user",
    },
    Kind {
        root: "wake",
        element: "message",
        attribute: "from",
        human: "human",
    },
];

/// 封筒でない、または閉じタグがない場合は `None` を返す。
pub(super) fn unwrap(text: &str) -> Option<Envelope> {
    let text = text.trim_start();
    let kind = KINDS.iter().find(|kind| starts_with_tag(text, kind.root))?;
    if !text.contains(&format!("</{}>", kind.root)) {
        return None;
    }
    let parts: Vec<String> = elements(text, kind.element)
        .filter(|(attributes, _)| attribute(attributes, kind.attribute) == Some(kind.human))
        .map(|(_, body)| unescape(body.trim()))
        .filter(|body| !body.is_empty())
        .collect();
    Some(if parts.is_empty() {
        Envelope::AgentOnly
    } else {
        Envelope::Human(parts.join("\n\n"))
    })
}

/// `text` が `<name>` または `<name 属性...>` で始まるか。
fn starts_with_tag(text: &str, name: &str) -> bool {
    text.strip_prefix('<')
        .and_then(|rest| rest.strip_prefix(name))
        .is_some_and(|rest| rest.starts_with(|c: char| c == '>' || c.is_whitespace()))
}

/// `<name 属性...>本文</name>` の属性部分と本文を順に返す。入れ子は扱わない。
fn elements<'a>(text: &'a str, name: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut rest = text;
    std::iter::from_fn(move || {
        loop {
            let found = rest.find(&open)?;
            let after = &rest[found + open.len()..];
            if !after.starts_with(|c: char| c == '>' || c.is_whitespace()) {
                rest = after;
                continue;
            }
            let (attributes, after_open) = after.split_once('>')?;
            let (body, after_close) = after_open.split_once(close.as_str())?;
            rest = after_close;
            return Some((attributes, body));
        }
    })
}

/// 属性部分から `name="値"` の値を取り出す。
fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let mut rest = attributes;
    loop {
        let found = rest.find(&key)?;
        let value = &rest[found + key.len()..];
        if found == 0 || rest[..found].ends_with(char::is_whitespace) {
            return value.split_once('"').map(|(value, _)| value);
        }
        rest = value;
    }
}

/// XML の定義済み実体参照を戻す。`&amp;` は二重に戻さないよう最後に処理する。
fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_text_that_only_mentions_an_envelope() {
        assert_eq!(unwrap("<relay> を剥がす"), None);
        assert_eq!(unwrap("<relayed>x</relayed>"), None);
        assert_eq!(unwrap(r#"<relay from="c"><cited author="user">途中"#), None);
    }

    #[test]
    fn matches_whole_attribute_names_only() {
        let text = r#"<relay><cited coauthor="user" author="coordinator">x</cited></relay>"#;
        assert_eq!(unwrap(text), Some(Envelope::AgentOnly));
        let text = r#"<relay><cited coauthor="x" author="user">本人</cited></relay>"#;
        assert_eq!(unwrap(text), Some(Envelope::Human("本人".to_string())));
    }

    #[test]
    fn joins_several_human_messages() {
        let text = r#"<wake><message from="human">一</message><messages/><message from="human">二</message></wake>"#;
        assert_eq!(unwrap(text), Some(Envelope::Human("一\n\n二".to_string())));
    }
}
