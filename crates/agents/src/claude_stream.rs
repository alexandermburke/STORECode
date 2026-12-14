//! Tolerant parser for Claude Code `--output-format stream-json` lines.
//!
//! Each stdout line is one JSON object with a `type` field. The schema evolves,
//! so we keep the raw value and only pull out what the UI needs.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum ClaudeEvent {
    /// Session start: model, tools, cwd.
    System { session_id: Option<String> },
    /// Assistant text, plus any tool calls in the same message.
    Assistant {
        text: String,
        tool_uses: Vec<ToolUse>,
    },
    /// Tool results fed back to the model.
    User,
    /// Final result of the run.
    Result { is_error: bool, summary: String },
    /// Anything we do not model yet.
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolUse {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// Parse one line. Returns `None` for blank or non-JSON lines.
pub fn parse_line(line: &str) -> Option<ClaudeEvent> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let kind = v.get("type")?.as_str()?.to_string();
    Some(match kind.as_str() {
        "system" => ClaudeEvent::System {
            session_id: v
                .get("session_id")
                .and_then(Value::as_str)
                .map(String::from),
        },
        "assistant" => {
            let mut text = String::new();
            let mut tool_uses = Vec::new();
            if let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) {
                for b in blocks {
                    match b.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(t) = b.get("text").and_then(Value::as_str) {
                                text.push_str(t);
                            }
                        }
                        Some("tool_use") => tool_uses.push(ToolUse {
                            id: b
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .into(),
                            name: b
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .into(),
                            input: b.get("input").cloned().unwrap_or(Value::Null),
                        }),
                        _ => {}
                    }
                }
            }
            ClaudeEvent::Assistant { text, tool_uses }
        }
        "user" => ClaudeEvent::User,
        "result" => ClaudeEvent::Result {
            is_error: v.get("is_error").and_then(Value::as_bool).unwrap_or(false),
            summary: v
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
        },
        other => ClaudeEvent::Other(other.into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tool_use() {
        let line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Editing"},{"type":"tool_use","id":"tu_1","name":"Edit","input":{"file_path":"a.rs"}}]}}"#;
        match parse_line(line) {
            Some(ClaudeEvent::Assistant { text, tool_uses }) => {
                assert_eq!(text, "Editing");
                assert_eq!(tool_uses[0].name, "Edit");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn ignores_garbage() {
        assert_eq!(parse_line("not json"), None);
    }
}
