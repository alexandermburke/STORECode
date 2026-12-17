//! Account limits for the app's own usage display. Claude reports them to its
//! status line command, which saves them here. Codex answers a local
//! app-server request. Neither path reads credentials or uses any quota.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(20);
/// Reset times for one window can differ by a moment between reports.
const SAME_WINDOW: u64 = 120;
/// How long a higher reading outranks a lower one from another session.
const TRUSTED: u64 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Percent used, 0 to 100.
    pub used: f64,
    /// Unix seconds.
    pub resets_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub five_hour: Option<Window>,
    pub weekly: Option<Window>,
    /// Unix seconds when the provider reported this.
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
    /// Drop windows that have reset since the report. Their use is unknown.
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

    /// Plans differ in which windows they have and in which order, so go by
    /// each window's length.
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

    /// Several sessions report the same account. An idle one can repeat an old
    /// reading, so keep the higher recent value within one window.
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

/// Save the limits in a Claude status record. Nothing else in it is kept.
pub fn record_claude(status: &[u8], path: &Path, now: u64) -> Result<()> {
    let status = serde_json::from_slice(status)?;
    let Some(limits) = Limits::from_claude(&status, now) else {
        return Ok(());
    };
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

/// Ask the installed Codex CLI. Blocks for up to 20 seconds. `path` lets an
/// npm install find Node.
pub fn codex(program: &Path, path: &OsStr) -> Result<Limits> {
    let mut command = Command::new(program);
    command
        .arg("app-server")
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
    let mut child = command.spawn().context("Could not start Codex")?;
    let answer = (|| {
        let mut stdin = child.stdin.take().context("Missing Codex input")?;
        let stdout = child.stdout.take().context("Missing Codex output")?;
        for message in [
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"store_code","version":"0.1.0"}}}),
            json!({"method":"initialized"}),
            json!({"id":2,"method":"account/rateLimits/read"}),
        ] {
            writeln!(stdin, "{message}")?;
        }
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let answer = BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
                .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
                .find(|message| message["id"] == 2);
            let _ = send.send(answer);
        });
        // Keep stdin open until the answer arrives. Closing it ends the server.
        let answer = receive.recv_timeout(TIMEOUT);
        drop(stdin);
        answer
            .context("Codex did not answer in time")?
            .context("Codex closed without an answer")
    })();
    let _ = child.kill();
    let _ = child.wait();
    let answer = answer?;
    anyhow::ensure!(answer["result"].is_object(), "Codex limits unavailable");
    Ok(Limits::from_codex(&answer["result"], now()))
}

/// Time left, such as `2h 14m`.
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
        // An idle session repeats an older reading.
        record_claude(&status(12., 5_001), &path, 1_010)?;
        assert_eq!(used(), 30.);
        record_claude(&status(34.5, 5_000), &path, 1_020)?;
        assert_eq!(used(), 34.5);
        // Records without limits change nothing.
        record_claude(b"{}", &path, 1_030)?;
        assert_eq!(used(), 34.5);
        // The next window starts low.
        record_claude(&status(2., 23_000), &path, 5_100)?;
        assert_eq!(used(), 2.);
        // A reading from the window before it arrives late.
        record_claude(&status(90., 5_000), &path, 5_110)?;
        assert_eq!(used(), 2.);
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

    /// Needs a signed-in Codex CLI.
    #[test]
    #[ignore]
    fn live_codex_reports_limits() -> Result<()> {
        let limits = codex(Path::new("codex"), &std::env::var_os("PATH").unwrap())?;
        println!("{limits:?}");
        assert!(limits.five_hour.is_some() || limits.weekly.is_some());
        Ok(())
    }
}
