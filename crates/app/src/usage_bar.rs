//! Show Claude and Codex limits in the status bar.
use super::*;
use crate::motion::hover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use store_code_agents::limits::{self, Limits};
use store_code_agents::models::Model;

/// How often to read Claude usage saved by tabs and checks.
const CHECK: Duration = Duration::from_secs(5);
/// Space out CLI checks. Each one starts local processes.
const ASK: Duration = Duration::from_secs(180);
/// Treat the phone as inactive after this long without a request.
const PHONE_GONE: Duration = Duration::from_secs(15);
const CLAUDE_WAITING: &str = "waiting for Claude";
const CODEX_WAITING: &str = "waiting for Codex";
const NOT_INSTALLED: &str = "not installed";
/// How often the loop checks for a click while it waits.
const TICK: Duration = Duration::from_millis(250);

/// Set by a click on the bar. The loop asks both CLIs at its next tick.
static REFRESH: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Usage {
    claude: Limits,
    codex: Limits,
    /// CLI not found on PATH at the last check.
    claude_missing: bool,
    codex_missing: bool,
}

/// What to show for a provider without usage windows.
fn waiting(missing: bool, waiting: &'static str) -> &'static str {
    if missing {
        NOT_INSTALLED
    } else {
        waiting
    }
}

/// Usage file shared by Claude tabs and CLI checks.
pub fn claude_path() -> anyhow::Result<PathBuf> {
    Ok(store_code_git::session::default_path()?.with_file_name("claude-usage-v1.json"))
}

/// A failed refresh keeps the last good catalog for that provider.
fn ask_claude() -> Option<Vec<Model>> {
    let tool = store_code_terminal::program::tool("claude")?;
    Some(
        claude_path()
            .and_then(|file| limits::check_claude(&tool.program, &tool.path, &file))
            .unwrap_or_default(),
    )
}

fn ask_codex() -> Option<(Option<Limits>, Vec<Model>)> {
    let tool = store_code_terminal::program::tool("codex")?;
    Some(limits::codex(&tool.program, &tool.path).unwrap_or_default())
}

/// Wait for the next check. A click on the bar ends the wait early.
async fn pause(cx: &mut AsyncApp) -> bool {
    let mut waited = Duration::ZERO;
    while waited < CHECK {
        if REFRESH.load(Ordering::Acquire) {
            return true;
        }
        cx.background_executor().timer(TICK).await;
        waited += TICK;
    }
    REFRESH.load(Ordering::Acquire)
}

/// Refresh limits while the desktop or iPhone is active.
pub fn follow(cx: &mut Context<Workspace>) {
    cx.spawn(async move |this, cx| {
        let mut asked: Option<Instant> = None;
        let mut missing: Option<(bool, bool)> = None;
        loop {
            let Ok(active) = this.update(cx, |this, _| {
                let phone = this.phone_seen.is_some_and(|at| at.elapsed() < PHONE_GONE);
                (this.window_active || phone) && this.probe.is_none()
            }) else {
                break;
            };
            if active {
                let clicked = REFRESH.swap(false, Ordering::AcqRel);
                let ask = clicked || asked.is_none_or(|at| at.elapsed() >= ASK);
                if ask {
                    asked = Some(Instant::now());
                }
                let (claude, checks) = cx
                    .background_spawn(async move {
                        let checks = ask.then(|| {
                            std::thread::scope(|s| {
                                let claude = s.spawn(ask_claude);
                                let codex = ask_codex();
                                (claude.join().unwrap_or_default(), codex)
                            })
                        });
                        let claude = claude_path().ok().and_then(|path| limits::load(&path));
                        (claude, checks)
                    })
                    .await;
                let updated = this.update(cx, |this, cx| {
                    let mut codex = None;
                    if let Some((claude_models, codex_check)) = checks {
                        missing = Some((claude_models.is_none(), codex_check.is_none()));
                        let (usage, codex_models) = codex_check.unwrap_or_default();
                        codex = usage;
                        for (catalog, fresh) in [
                            (&mut this.models.claude, claude_models.unwrap_or_default()),
                            (&mut this.models.codex, codex_models),
                        ] {
                            if !fresh.is_empty() && *catalog != fresh {
                                *catalog = fresh;
                                cx.notify();
                            }
                        }
                    }
                    let now = limits::now();
                    let (claude_missing, codex_missing) = missing.unwrap_or_default();
                    let next = Usage {
                        claude: claude.unwrap_or(this.usage.claude).current(now),
                        codex: codex.unwrap_or(this.usage.codex).current(now),
                        claude_missing,
                        codex_missing,
                    };
                    if next != this.usage {
                        this.usage = next;
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
            pause(cx).await;
        }
    })
    .detach();
}

fn color(used: f64) -> u32 {
    match used {
        u if u >= 90. => theme::DANGER,
        u if u >= 70. => theme::WARNING,
        _ => theme::ACCENT,
    }
}

/// Reset times and time since the last check.
fn detail(name: &str, limits: Limits, waiting: &str, now: u64) -> String {
    let mut parts = Vec::new();
    for (label, window) in [("5-hour", limits.five_hour), ("Weekly", limits.weekly)] {
        let Some(window) = window else { continue };
        let mut part = format!("{label}: {:.0}% used", window.used);
        if let Some(at) = window.resets_at {
            let left = limits::remaining(at.saturating_sub(now));
            part.push_str(&format!(", resets in {left}"));
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return format!("{name} usage: {waiting}");
    }
    let age = now.saturating_sub(limits.seen);
    if age >= 600 {
        parts.push(format!("Reported {} ago", limits::remaining(age)));
    }
    format!("{name} - {}", parts.join(" · "))
}

/// Format times here so the iPhone clock can't skew them.
#[cfg(any(windows, target_os = "macos"))]
pub fn phone_usage(usage: Usage, now: u64) -> serde_json::Value {
    let provider = |name: &str, limits: Limits, waiting: &str| {
        let windows: Vec<_> = [("5-hour", limits.five_hour), ("Weekly", limits.weekly)]
            .into_iter()
            .filter_map(|(label, window)| {
                let window = window?;
                let resets = window
                    .resets_at
                    .map(|at| limits::remaining(at.saturating_sub(now)));
                Some(serde_json::json!({"label":label,"used":window.used.round(),"resets":resets}))
            })
            .collect();
        let age = now.saturating_sub(limits.seen);
        let note = if windows.is_empty() {
            Some(format!("Usage is {waiting}"))
        } else {
            (age >= 600).then(|| format!("Reported {} ago", limits::remaining(age)))
        };
        serde_json::json!({"name":name,"windows":windows,"note":note})
    };
    serde_json::json!([
        provider(
            "Claude",
            usage.claude,
            waiting(usage.claude_missing, CLAUDE_WAITING)
        ),
        provider(
            "Codex",
            usage.codex,
            waiting(usage.codex_missing, CODEX_WAITING)
        ),
    ])
}

impl Workspace {
    pub fn usage_bar(&self) -> impl IntoElement {
        let usage = self.usage;
        let providers = [
            ("Claude", usage.claude, usage.claude_missing, CLAUDE_WAITING),
            ("Codex", usage.codex, usage.codex_missing, CODEX_WAITING),
        ];
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .children(providers.map(|(name, limits, missing, wait)| {
                let windows = [("5h", limits.five_hour), ("Week", limits.weekly)];
                let empty = windows.iter().all(|(_, w)| w.is_none());
                let wait = waiting(missing, wait);
                hover(name)
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .rounded_md()
                    .cursor_pointer()
                    .tooltip(move |window, cx| {
                        let text = detail(name, limits, wait, limits::now());
                        Tooltip::new(format!("{text}\nClick to refresh")).build(window, cx)
                    })
                    .on_click(|_, _, _| REFRESH.store(true, Ordering::Release))
                    .child(name)
                    .when(empty && missing, |d| {
                        d.child(
                            div()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(NOT_INSTALLED),
                        )
                    })
                    .when(empty && !missing, |d| d.child("-"))
                    .children(windows.into_iter().filter_map(|(label, window)| {
                        let used = window?.used;
                        let tint = color(used);
                        Some(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(label)
                                .child(
                                    div()
                                        .w(px(36.))
                                        .h(px(4.))
                                        .rounded_full()
                                        .overflow_hidden()
                                        .bg(rgb(theme::SELECTION))
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(used as f32 / 100.))
                                                .bg(rgb(tint)),
                                        ),
                                )
                                .child(
                                    div()
                                        .when(used >= 70., |d| d.text_color(rgb(tint)))
                                        .child(format!("{used:.0}%")),
                                ),
                        )
                    }))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::detail;
    #[cfg(any(windows, target_os = "macos"))]
    use super::{phone_usage, Usage};
    use store_code_agents::limits::{Limits, Window};

    #[test]
    fn missing_clis_say_not_installed() {
        assert_eq!(super::waiting(true, "waiting"), "not installed");
        assert_eq!(super::waiting(false, "waiting"), "waiting");
        assert_eq!(
            detail("Codex", Limits::default(), super::waiting(true, "x"), 0),
            "Codex usage: not installed"
        );
    }

    #[test]
    fn detail_names_only_reported_windows() {
        let limits = Limits {
            five_hour: None,
            weekly: Some(Window {
                used: 20.,
                resets_at: Some(8_200),
            }),
            seen: 1_000,
        };
        assert_eq!(
            detail("Codex", limits, "waiting", 1_000),
            "Codex - Weekly: 20% used, resets in 2h 0m"
        );
        assert!(detail("Codex", limits, "waiting", 1_900).ends_with("Reported 15m ago"));
        assert_eq!(
            detail("Claude", Limits::default(), "waiting", 0),
            "Claude usage: waiting"
        );
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_phone_gets_both_providers_and_only_reported_windows() {
        let codex = Limits {
            five_hour: None,
            weekly: Some(Window {
                used: 20.4,
                resets_at: Some(8_200),
            }),
            seen: 1_000,
        };
        let usage = Usage {
            codex,
            ..Default::default()
        };
        let sent = phone_usage(usage, 1_000);
        assert_eq!(sent[0]["name"], "Claude");
        assert_eq!(sent[0]["windows"], serde_json::json!([]));
        assert!(sent[0]["note"]
            .as_str()
            .unwrap()
            .contains("waiting for Claude"));
        assert_eq!(
            sent[1],
            serde_json::json!({"name":"Codex","note":null,
                "windows":[{"label":"Weekly","used":20.0,"resets":"2h 0m"}]})
        );
    }
}
