//! One line for Claude Code's statusLine command. Never echo the input JSON.
//! Field definitions: https://code.claude.com/docs/en/statusline
use anyhow::Result;
use serde_json::Value;
use std::io::Read;

/// Longest status record to read.
pub const LIMIT: u64 = 1024 * 1024;
const WAITING: &str = "Waiting for usage";

fn percentage(value: &Value) -> Option<String> {
    let used = value.as_f64().filter(|v| (0.0..=100.0).contains(v))?;
    let rounded = (used * 10.0).round() / 10.0;
    Some(format!("{rounded}% used"))
}

/// The context counter and each account limit can arrive independently.
pub fn claude_status(input: impl Read) -> Result<String> {
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Ok(WAITING.into());
    }
    let Ok(status) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(WAITING.into());
    };
    let mut fields = Vec::new();
    let context = &status["context_window"];
    if let Some(used) = percentage(&context["used_percentage"]) {
        fields.push(format!("Context {used}"));
    } else {
        for (field, label) in [("total_input_tokens", "in"), ("total_output_tokens", "out")] {
            if let Some(count) = context[field].as_u64() {
                fields.push(format!("{count} tokens {label}"));
            }
        }
    }
    for (window, label) in [("five_hour", "5h"), ("seven_day", "7d")] {
        if let Some(used) = percentage(&status["rate_limits"][window]["used_percentage"]) {
            fields.push(format!("{label} {used}"));
        }
    }
    Ok(if fields.is_empty() {
        WAITING.into()
    } else {
        fields.join(" | ")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_only_reported_counters() -> Result<()> {
        let data = br#"{
            "context_window":{"used_percentage":8,"total_input_tokens":15500},
            "rate_limits":{"five_hour":{"used_percentage":23.5},"seven_day":{"used_percentage":0}},
            "prompt":"private text"
        }"#;
        assert_eq!(
            claude_status(data.as_slice())?,
            "Context 8% used | 5h 23.5% used | 7d 0% used"
        );
        Ok(())
    }

    #[test]
    fn partial_status_keeps_counts_and_omits_unknown_limits() -> Result<()> {
        let data = br#"{
            "context_window":{"used_percentage":null,"total_input_tokens":0,"total_output_tokens":1200},
            "rate_limits":{"seven_day":{"used_percentage":100}}
        }"#;
        assert_eq!(
            claude_status(data.as_slice())?,
            "0 tokens in | 1200 tokens out | 7d 100% used"
        );
        Ok(())
    }

    #[test]
    fn rejects_invalid_values_and_overlong_records_without_echoing_input() -> Result<()> {
        for raw in [
            "",
            "secret invalid JSON",
            r#"{"context_window":{"used_percentage":"private","total_output_tokens":-1}}"#,
            r#"{"rate_limits":{"five_hour":{"used_percentage":101},"seven_day":{"used_percentage":-1}}}"#,
        ] {
            assert_eq!(claude_status(raw.as_bytes())?, WAITING);
        }
        let excess = br#"{"context_window":{"used_percentage":30}}"#
            .as_slice()
            .chain(std::io::repeat(b' '));
        assert_eq!(claude_status(excess)?, WAITING);
        Ok(())
    }
}
