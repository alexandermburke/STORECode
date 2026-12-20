//! Read limits from the local Claude and Codex CLIs and Claude's status line.
//! Checking limits here doesn't read credentials or use quota.
use crate::models::{self, Model, Provider};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(20);
/// Allow for small differences in reset times.
const SAME_WINDOW: u64 = 120;
/// How long to trust a higher reading from another session.
const TRUSTED: u64 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Usage from 0 to 100%.
    pub used: f64,
    /// Reset time in Unix seconds.
    pub resets_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub five_hour: Option<Window>,
    pub weekly: Option<Window>,
    /// Report time in Unix seconds.
    pub seen: u64,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn window(value: &Value, used: &str, resets: &str) -> Option<Window> {
    Some(Window {
        used: value[used].as_f64().filter(|v| *v >= 0.)?.min(100.),
        resets_at: value[resets].as_u64(),
    })
}

impl Limits {
    /// After a reset, usage is unknown until the next report.
    pub fn current(mut self, now: u64) -> Self {
        for window in [&mut self.five_hour, &mut self.weekly] {
            if window.is_some_and(|w| w.resets_at.is_some_and(|at| at <= now)) {
                *window = None;
            }
        }
        self
    }

    fn from_claude(status: &Value, now: u64) -> Option<Self> {
        let read =
            |name: &str| window(&status["rate_limits"][name], "used_percentage", "resets_at");
        let limits = Self {
            five_hour: read("five_hour"),
            weekly: read("seven_day"),
            seen: now,
        };
        (limits.five_hour.is_some() || limits.weekly.is_some()).then_some(limits)
    }

    /// The CLI uses different field names and date strings.
    fn from_claude_cli(usage: &Value, now: u64) -> Option<Self> {
        let read = |name: &str| {
            let value = &usage["rate_limits"][name];
            let exact = window(value, "utilization_precise", "");
            let mut found = exact.or_else(|| window(value, "utilization", ""))?;
            found.resets_at = value["resets_at"]
                .as_str()
                .and_then(|at| at.parse::<jiff::Timestamp>().ok())
                .and_then(|at| at.as_second().try_into().ok());
            Some(found)
        };
        let limits = Self {
            five_hour: read("five_hour"),
            weekly: read("seven_day"),
            seen: now,
        };
        (limits.five_hour.is_some() || limits.weekly.is_some()).then_some(limits)
    }

    /// Match by duration. Window order varies by plan.
    fn from_codex(result: &Value, now: u64) -> Self {
        let mut limits = Self {
            seen: now,
            ..Default::default()
        };
        for name in ["primary", "secondary"] {
            let value = &result["rateLimits"][name];
            let found = window(value, "usedPercent", "resetsAt");
            match value["windowDurationMins"].as_u64() {
                Some(240..=360) => limits.five_hour = found,
                Some(9_000..=11_000) => limits.weekly = found,
                _ => {}
            }
        }
        limits
    }

    /// Idle sessions can send stale usage. Keep the higher recent reading per window.
    fn after(self, old: Self) -> Self {
        let recent = self.seen.saturating_sub(old.seen) < TRUSTED;
        let pick = |new: Option<Window>, old: Option<Window>| match (new, old) {
            (Some(n), Some(o)) => {
                let (new_reset, old_reset) = (n.resets_at.unwrap_or(0), o.resets_at.unwrap_or(0));
                let same = new_reset.abs_diff(old_reset) <= SAME_WINDOW;
                let stale = old_reset > new_reset + SAME_WINDOW;
                Some(if stale || (same && recent && o.used > n.used) {
                    o
                } else {
                    n
                })
            }
            (new, old) => new.or(old),
        };
        Self {
            five_hour: pick(self.five_hour, old.five_hour),
            weekly: pick(self.weekly, old.weekly),
            seen: self.seen,
        }
    }
}

/// Save only the limits from Claude's status record.
pub fn record_claude(status: &[u8], path: &Path, now: u64) -> Result<()> {
    let status = serde_json::from_slice(status)?;
    match Limits::from_claude(&status, now) {
        Some(limits) => save(limits, path, now),
        None => Ok(()),
    }
}

/// Merge with the last report so tabs and checks share one file.
fn save(limits: Limits, path: &Path, now: u64) -> Result<()> {
    let limits = limits.after(load(path).unwrap_or_default().current(now));
    let dir = path.parent().context("Invalid usage path")?;
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut file, &limits)?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn load(path: &Path) -> Option<Limits> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Ask the Claude CLI for usage and save it. This sends no prompt.
/// Skip settings, hooks and MCP servers so the check stays small.
pub fn check_claude(program: &Path, path: &OsStr, file: &Path) -> Result<Vec<Model>> {
    let mut command = Command::new(program);
    command
        .args(["-p", "--input-format", "stream-json"])
        .args(["--output-format", "stream-json", "--verbose"])
        .args(["--no-session-persistence", "--strict-mcp-config"])
        .args([OsString::from("--setting-sources"), OsString::new()])
        .current_dir(std::env::temp_dir());
    let request = |id: &str, kind: &str| json!({"type":"control_request","request_id":id,"request":{"subtype":kind}});
    let messages = [request("1", "initialize"), request("2", "get_usage")];
    let [usage, init] = ask(command, path, &messages, |message| {
        if message["type"] != "control_response" {
            return None;
        }
        match message["response"]["request_id"].as_str()? {
            "2" => Some(0),
            "1" => Some(1),
            _ => None,
        }
    })?;
    let now = now();
    if let Some(limits) = Limits::from_claude_cli(&usage["response"]["response"], now) {
        save(limits, file, now)?;
    }
    Ok(models::parse(
        Provider::Claude,
        &init["response"]["response"]["models"],
    ))
}

/// Read both responses from one CLI process, even when usage is unavailable.
pub fn codex(program: &Path, path: &OsStr) -> Result<(Option<Limits>, Vec<Model>)> {
    let mut command = Command::new(program);
    command.arg("app-server");
    let messages = [
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"store_code","version":env!("CARGO_PKG_VERSION")}}}),
        json!({"method":"initialized"}),
        json!({"id":2,"method":"account/rateLimits/read"}),
        json!({"id":3,"method":"model/list","params":{}}),
    ];
    let [usage, catalog] = ask(command, path, &messages, |message| {
        match message["id"].as_u64()? {
            2 => Some(0),
            3 => Some(1),
            _ => None,
        }
    })?;
    let limits = usage["result"]
        .is_object()
        .then(|| Limits::from_codex(&usage["result"], now()));
    Ok((
        limits,
        models::parse(Provider::Codex, &catalog["result"]["data"]),
    ))
}

/// Send JSON lines and wait up to 20 seconds. npm installs use `path` to find Node.
fn ask(
    mut command: Command,
    path: &OsStr,
    messages: &[Value],
    slot: fn(&Value) -> Option<usize>,
) -> Result<[Value; 2]> {
    command
        .env("PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().context("Could not start the CLI")?;
    let answer = (|| {
        let mut stdin = child.stdin.take().context("Missing CLI input")?;
        let stdout = child.stdout.take().context("Missing CLI output")?;
        for message in messages {
            writeln!(stdin, "{message}")?;
        }
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(index) = slot(&message) {
                    if send.send((index, message)).is_err() {
                        break;
                    }
                }
            }
        });
        // Keep either answer if a CLI lacks one of the two methods.
        let start = std::time::Instant::now();
        let mut replies = [Value::Null, Value::Null];
        while let Ok((index, message)) =
            receive.recv_timeout(TIMEOUT.saturating_sub(start.elapsed()))
        {
            replies[index] = message;
            if replies.iter().all(|r| !r.is_null()) {
                break;
            }
        }
        drop(stdin);
        anyhow::ensure!(
            replies.iter().any(|r| !r.is_null()),
            "The CLI did not answer in time"
        );
        Ok(replies)
    })();
    let _ = child.kill();
    let _ = child.wait();
    answer
}

/// Time left, like `2h 14m`.
pub fn remaining(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    let (days, hours) = (minutes / 1440, minutes / 60 % 24);
    match (days, hours) {
        (0, 0) => format!("{minutes}m"),
        (0, _) => format!("{hours}h {}m", minutes % 60),
        _ => format!("{days}d {hours}h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(five: f64, reset: u64) -> Vec<u8> {
        json!({"prompt":"private","rate_limits":{
            "five_hour":{"used_percentage":five,"resets_at":reset},
            "seven_day":{"used_percentage":41,"resets_at":900_000}}})
        .to_string()
        .into_bytes()
    }

    #[test]
    fn claude_limits_are_shared_and_survive_idle_sessions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("new").join("usage.json");
        let used = || load(&path).unwrap().five_hour.unwrap().used;
        record_claude(&status(30., 5_000), &path, 1_000)?;
        assert_eq!(used(), 30.);
        assert!(!std::fs::read_to_string(&path)?.contains("private"));
        // An idle session resends stale usage.
        record_claude(&status(12., 5_001), &path, 1_010)?;
        assert_eq!(used(), 30.);
        record_claude(&status(34.5, 5_000), &path, 1_020)?;
        assert_eq!(used(), 34.5);
        // Ignore reports without limits.
        record_claude(b"{}", &path, 1_030)?;
        assert_eq!(used(), 34.5);
        // Usage drops after a reset.
        record_claude(&status(2., 23_000), &path, 5_100)?;
        assert_eq!(used(), 2.);
        // The previous window reports late.
        record_claude(&status(90., 5_000), &path, 5_110)?;
        assert_eq!(used(), 2.);
        Ok(())
    }

    #[test]
    fn claude_cli_limits_merge_with_reports_from_tabs() -> Result<()> {
        let reset = "2026-12-18T17:00:00+00:00";
        let at = 1_797_613_200;
        let usage = json!({"rate_limits":{
            "five_hour":{"utilization":null,"resets_at":null},
            "seven_day":{"utilization":62,"utilization_precise":61.8,"resets_at":reset}}});
        let limits = Limits::from_claude_cli(&usage, at - 500).unwrap();
        assert_eq!(limits.five_hour, None);
        let weekly = limits.weekly.unwrap();
        assert_eq!((weekly.used, weekly.resets_at), (61.8, Some(at)));
        let rounded = json!({"rate_limits":{"seven_day":{"utilization":62}}});
        let weekly = Limits::from_claude_cli(&rounded, 1).unwrap().weekly;
        assert_eq!(weekly.unwrap().used, 62.);
        assert_eq!(
            Limits::from_claude_cli(&json!({"rate_limits":null}), 1),
            None
        );

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("usage.json");
        save(limits, &path, at - 500)?;
        // A tab that has been idle reports less.
        let idle = json!({"rate_limits":{"seven_day":{"used_percentage":40,"resets_at":at}}});
        record_claude(idle.to_string().as_bytes(), &path, at - 490)?;
        assert_eq!(load(&path).unwrap().weekly.unwrap().used, 61.8);
        Ok(())
    }

    #[test]
    fn codex_windows_go_by_length_not_position() {
        let weekly = json!({"usedPercent":20,"windowDurationMins":10080,"resetsAt":900});
        let short = json!({"usedPercent":7,"windowDurationMins":300,"resetsAt":500});
        let only = json!({"rateLimits":{"primary":weekly,"secondary":null}});
        let limits = Limits::from_codex(&only, 1);
        assert_eq!(limits.five_hour, None);
        assert_eq!(limits.weekly.unwrap().used, 20.);
        let both = json!({"rateLimits":{"primary":short,"secondary":weekly}});
        let limits = Limits::from_codex(&both, 1);
        assert_eq!(limits.five_hour.unwrap().used, 7.);
        assert_eq!(limits.current(600).five_hour, None);
        assert!(limits.current(600).weekly.is_some());
    }

    #[test]
    fn remaining_time_uses_two_units() {
        assert_eq!(remaining(30), "1m");
        assert_eq!(remaining(2 * 3600 + 14 * 60), "2h 14m");
        assert_eq!(remaining(3 * 86400 + 4 * 3600), "3d 4h");
    }

    /// Sign in to Claude first.
    #[test]
    #[ignore]
    fn live_claude_reports_limits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("usage.json");
        let models = check_claude(
            Path::new("claude"),
            &std::env::var_os("PATH").unwrap(),
            &file,
        )?;
        assert!(!models.is_empty());
        let limits = load(&file).unwrap();
        println!("{limits:?}");
        assert!(limits.weekly.is_some());
        Ok(())
    }

    /// Sign in to Codex first.
    #[test]
    #[ignore]
    fn live_codex_reports_limits() -> Result<()> {
        let (limits, models) = codex(Path::new("codex"), &std::env::var_os("PATH").unwrap())?;
        assert!(!models.is_empty());
        let limits = limits.unwrap();
        println!("{limits:?}");
        assert!(limits.five_hour.is_some() || limits.weekly.is_some());
        Ok(())
    }
}
