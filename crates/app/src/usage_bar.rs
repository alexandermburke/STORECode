//! Account limits in the status bar, for both providers.
use super::*;
use crate::motion::hover;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use std::time::Instant;
use store_code_agents::limits::{self, Limits};

/// How often to read what Claude sessions reported.
const CHECK: Duration = Duration::from_secs(5);
/// How often to ask Codex. Each request starts a short local process.
const ASK_CODEX: Duration = Duration::from_secs(180);
/// A connected iPhone asks for updates far more often than this.
const PHONE_GONE: Duration = Duration::from_secs(15);
const CLAUDE_WAITING: &str = "appears after Claude replies in a STORE Code tab";
const CODEX_WAITING: &str = "waiting for Codex";

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Usage {
    claude: Limits,
    codex: Limits,
}

/// Where Claude's status line command saves the account limits.
pub fn claude_path() -> anyhow::Result<PathBuf> {
    Ok(store_code_git::session::default_path()?.with_file_name("claude-usage-v1.json"))
}

fn ask_codex() -> Option<Limits> {
    let tool = store_code_terminal::program::tool("codex")?;
    limits::codex(&tool.program, &tool.path).ok()
}

/// Load both providers while someone can see them, here or on the iPhone.
pub fn follow(cx: &mut Context<Workspace>) {
    cx.spawn(async move |this, cx| {
        let mut asked: Option<Instant> = None;
        loop {
            let Ok(active) = this.update(cx, |this, _| {
                let phone = this.phone_seen.is_some_and(|at| at.elapsed() < PHONE_GONE);
                (this.window_active || phone) && this.probe.is_none()
            }) else {
                break;
            };
            if active {
                let ask = asked.is_none_or(|at| at.elapsed() >= ASK_CODEX);
                if ask {
                    asked = Some(Instant::now());
                }
                let (claude, codex) = cx
                    .background_spawn(async move {
                        let claude = claude_path().ok().and_then(|path| limits::load(&path));
                        (claude, ask.then(ask_codex).flatten())
                    })
                    .await;
                let updated = this.update(cx, |this, cx| {
                    let now = limits::now();
                    let next = Usage {
                        claude: claude.unwrap_or(this.usage.claude).current(now),
                        codex: codex.unwrap_or(this.usage.codex).current(now),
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
            cx.background_executor().timer(CHECK).await;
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

/// Reset times and the age of the reading.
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

/// The same readings for the iPhone. Times are text, so the phone's clock
/// does not matter.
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
            Some(format!("Usage {waiting}"))
        } else {
            (age >= 600).then(|| format!("Reported {} ago", limits::remaining(age)))
        };
        serde_json::json!({"name":name,"windows":windows,"note":note})
    };
    serde_json::json!([
        provider("Claude", usage.claude, CLAUDE_WAITING),
        provider("Codex", usage.codex, "is waiting for Codex"),
    ])
}

impl Workspace {
    pub fn usage_bar(&self) -> impl IntoElement {
        let providers = [
            ("Claude", self.usage.claude, CLAUDE_WAITING),
            ("Codex", self.usage.codex, CODEX_WAITING),
        ];
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .children(providers.map(|(name, limits, waiting)| {
                let windows = [("5h", limits.five_hour), ("Week", limits.weekly)];
                let empty = windows.iter().all(|(_, w)| w.is_none());
                hover(name)
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .rounded_md()
                    .tooltip(move |window, cx| {
                        Tooltip::new(detail(name, limits, waiting, limits::now())).build(window, cx)
                    })
                    .child(name)
                    .when(empty, |d| d.child("-"))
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
        assert!(sent[0]["note"].as_str().unwrap().contains("Claude replies"));
        assert_eq!(
            sent[1],
            serde_json::json!({"name":"Codex","note":null,
                "windows":[{"label":"Weekly","used":20.0,"resets":"2h 0m"}]})
        );
    }
}
