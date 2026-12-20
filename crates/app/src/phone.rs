//! One phone controls the window. Keep I/O and JSON on the transport thread.
//! Only the UI thread can change GPUI entities.
mod attachments;
mod qr;
mod shared;
mod transport;
use super::*;
use anyhow::{bail, ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{mpsc::SyncSender, Arc};
use store_code_agents::models::{Field, Provider};
use store_code_core::{document::untracked, review::ReviewStatus};
use store_code_git::{
    changeset::Changeset,
    diff::DiffLine,
    plan::{file_level, shortlist, topic_picks},
    source_text::{SaveOutcome, SourceText},
    Repo,
};
pub use transport::Host;

actions!(store_code, [PairPhone, ResumePhone, StopPhone]);

pub(super) struct Invitation {
    code: String,
    image: Arc<Image>,
}

impl Invitation {
    fn new(code: String) -> Result<Self> {
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, qr::png(&code)?));
        Ok(Self { code, image })
    }
}

type Work = Box<dyn FnOnce() -> Result<Value> + Send>;
struct Call {
    request: Request,
    reply: SyncSender<Result<Work>>,
}

#[derive(Deserialize)]
pub struct Request {
    #[serde(default)]
    images: Vec<String>,
    project: Option<u64>,
    #[serde(flatten)]
    action: Action,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub(crate) enum TeamIntent {
    Ask,
    Keep,
    Confirm,
    Force,
    Detach,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Audience {
    Lead,
    Team,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    Snapshot {
        known: Option<u64>,
    },
    Select,
    Unpair,
    Diff {
        path: String,
        since: bool,
    },
    Source {
        path: String,
    },
    Save {
        path: String,
        expected: String,
        text: String,
    },
    Mark {
        path: String,
        revision: u64,
    },
    MarkAll {
        revision: u64,
    },
    Open {
        path: String,
    },
    SetAgentOption {
        provider: Provider,
        field: Field,
        value: String,
    },
    Launch {
        programs: Vec<String>,
        goal: Option<String>,
    },
    Team {
        control: u64,
        intent: TeamIntent,
    },
    TeamMessage {
        control: u64,
        audience: Audience,
        body: String,
    },
    Terminal {
        name: String,
        text: Option<String>,
        key: Option<String>,
    },
    Close {
        name: String,
    },
    Message {
        name: String,
        body: String,
        revision: Option<u64>,
    },
    /// An image an agent named in a message, by its position in the message.
    MessageImage {
        id: u64,
        index: usize,
    },
    /// Part of a video an agent named, read from `offset`.
    MessageVideo {
        id: u64,
        index: usize,
        offset: u64,
    },
}

fn ready(value: Value) -> Work {
    Box::new(move || Ok(value))
}

impl Workspace {
    pub fn stop_phone(&mut self, _: &StopPhone, window: &mut Window, cx: &mut Context<Self>) {
        let result = if let Some(host) = self.phone.take() {
            host.revoke()
        } else {
            store_code_git::pairing::PairingStore::open().and_then(|store| store.forget())
        };
        if let Err(error) = result {
            let _answer = window.prompt(
                PromptLevel::Warning,
                "Couldn't remove the saved pairing",
                Some(&error.to_string()),
                &["OK"],
                cx,
            );
        }
        cx.notify();
    }

    pub fn pair_phone(&mut self, _: &PairPhone, window: &mut Window, cx: &mut Context<Self>) {
        self.start_phone(false, window, cx);
    }

    pub fn resume_phone(&mut self, _: &ResumePhone, window: &mut Window, cx: &mut Context<Self>) {
        self.start_phone(true, window, cx);
    }

    fn start_phone(&mut self, resume: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.phone.is_some() {
            let _answer = window.prompt(
                PromptLevel::Info,
                "iPhone control is already enabled",
                Some("Stop the current session before pairing a different phone."),
                &["OK"],
                cx,
            );
            return;
        }
        self.settings_open = false;
        cx.notify();
        let confirm=window.prompt(PromptLevel::Warning,
            if resume {"Resume iPhone control?"}else{"Pair an iPhone?"},
            Some("The paired phone can read and edit open projects and run commands as you. Only enable on a trusted private network. Pairing replaces the saved phone. After restarting this app, choose Resume to allow access again."),
            &["Cancel",if resume {"Resume"} else {"Show QR code"}],cx);
        cx.spawn_in(window, async move |this, cx| {
            if confirm.await != Ok(1) {
                return;
            }
            let (tx, rx) = async_channel::bounded(1);
            let result = if resume {
                cx.background_spawn(async move { transport::resume(tx) })
                    .await
            } else {
                match cx.background_spawn(async { transport::addresses() }).await {
                    Err(error) => Err(error),
                    Ok(choices) => {
                        let index = if choices.len() == 1 {
                            0
                        } else {
                            let mut answers = vec![PromptButton::cancel("Cancel")];
                            answers.extend(
                                choices
                                    .iter()
                                    .map(|(name, ip)| PromptButton::new(format!("{name} · {ip}"))),
                            );
                            let Ok(selected) = cx
                                .prompt(
                                    PromptLevel::Info,
                                    "Choose the network shared with your iPhone",
                                    Some("Use Wi-Fi or Ethernet on the same private network."),
                                    &answers,
                                )
                                .await
                            else {
                                return;
                            };
                            let Some(i) = selected.checked_sub(1) else {
                                return;
                            };
                            i
                        };
                        let Some(&(_, ip)) = choices.get(index) else {
                            return;
                        };
                        cx.background_spawn(async move { transport::pair(ip, tx) })
                            .await
                    }
                }
            };
            let Ok(Some(session)) = this.update_in(cx, |this, window, cx| match result {
                Ok(host) => {
                    let session = host.paired.clone();
                    this.phone = Some(host);
                    cx.notify();
                    Some(session)
                }
                Err(err) => {
                    let _answer = window.prompt(
                        PromptLevel::Warning,
                        "Couldn't start pairing",
                        Some(&err.to_string()),
                        &["OK"],
                        cx,
                    );
                    None
                }
            }) else {
                return;
            };
            let mut first = true;
            while let Ok(call) = rx.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    if !this
                        .phone
                        .as_ref()
                        .is_some_and(|h| Arc::ptr_eq(&h.paired, &session))
                    {
                        return false;
                    }
                    if first {
                        first = false;
                        if let Some(host) = this.phone.as_mut() {
                            host.invitation = None;
                        }
                        cx.notify();
                    }
                    let result = this.phone_call(call.request, window, cx);
                    let _ = call.reply.send(result);
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                if this
                    .phone
                    .as_ref()
                    .is_some_and(|h| Arc::ptr_eq(&h.paired, &session))
                {
                    this.phone = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn phone_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::view::button;
        let header = div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child("iPhone control");
        let actions = div().flex().flex_wrap().items_center().gap_1().text_xs();
        let controls = if self.phone.is_some() {
            actions.child(
                button("Stop and forget iPhone", false)
                    .text_color(rgb(theme::WARNING))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.stop_phone(&StopPhone, window, cx)),
                    ),
            )
        } else {
            actions
                .child(button("Pair iPhone", true).on_click(
                    cx.listener(|this, _, window, cx| this.pair_phone(&PairPhone, window, cx)),
                ))
                .child(button("Resume", false).on_click(
                    cx.listener(|this, _, window, cx| this.resume_phone(&ResumePhone, window, cx)),
                ))
                .child(button("Forget", false).on_click(
                    cx.listener(|this, _, window, cx| this.stop_phone(&StopPhone, window, cx)),
                ))
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .pt_2()
            .child(header)
            .child(controls)
            .into_any_element()
    }

    pub fn phone_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::view::button;
        let host = self.phone.as_ref()?;
        if host.paired.load(Ordering::Acquire) {
            return None;
        }
        let offer = host.invitation.as_ref()?;
        let card = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .p_5()
            .w(px(328.))
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .shadow_lg()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Pair iPhone"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("In STORE Code on your iPhone, tap Scan QR code."),
            )
            .child(img(offer.image.clone()).size(px(252.)).flex_none())
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(format!(
                        "{}  ·  Single use  ·  Valid for 3 minutes",
                        host.ip
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        button("Copy code", true).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(offer) =
                                this.phone.as_ref().and_then(|h| h.invitation.as_ref())
                            {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    offer.code.clone(),
                                ));
                            }
                        })),
                    )
                    .child(
                        button("Cancel", false).on_click(cx.listener(|this, _, _, cx| {
                            this.phone = None;
                            cx.notify();
                        })),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000099))
                .child(card)
                .into_any_element(),
        )
    }

    fn phone_call(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Work> {
        let index = self.active;
        if let Action::Snapshot { known } = request.action {
            self.phone_seen = Some(std::time::Instant::now());
            let current = self.current();
            let projects:Vec<_>=self.projects.iter().filter(|p|!p.closed).map(|p|{
                json!({"id":p.phone_id, "name":p.path.file_name().unwrap_or_default().to_string_lossy(),
                    "branch":p.changes.branch,"pending":p.layout.markable})
            }).collect();
            let mut state = json!({"projects":projects,"active":current.phone_id,"revision":current.mark_generation,
                "base":current.changes.base,"loading":current.loading(),
                "warning":current.error.as_ref().or(current.save_error.as_ref()).or(current.changes.storage_error.as_ref()),
                "usage":usage_bar::phone_usage(self.usage, store_code_agents::limits::now()),
                "agentOptions":self.models.menus(&self.settings.agents),
                "dock":self.phone_snapshot(cx)});
            let changed =
                request.project != Some(current.phone_id) || known != Some(current.mark_generation);
            // Copy the checkout only when its revision changes.
            if !changed {
                return Ok(ready(state));
            }
            let changes = current.changes.clone();
            let topics = current.focus_topics.clone();
            return Ok(Box::new(move || {
                state["review"] = review(&changes, topics.as_ref());
                Ok(state)
            }));
        }
        let id = request.project.context("Choose a project")?;
        if let Action::Select = request.action {
            self.active = self
                .projects
                .iter()
                .position(|p| p.phone_id == id && !p.closed)
                .context("Project closed")?;
            self.save_session(cx);
            cx.notify();
            return Ok(ready(Value::Null));
        }
        let current = self.current();
        ensure!(
            current.phone_id == id && !current.closed,
            "The active project changed. Refresh and try again."
        );
        let changes = &current.changes;
        let revision = current.mark_generation;
        let check = |expected| -> Result<()> {
            ensure!(
                current.error.is_none() && !current.loading() && revision == expected,
                "The review changed on the computer. Refresh before continuing."
            );
            Ok(())
        };
        let allowed = |path: &String| -> Result<()> {
            ensure!(
                changes.has_change(path) || changes.unchanged.binary_search(path).is_ok(),
                "File is outside the visible project"
            );
            Ok(())
        };
        match request.action {
            Action::MessageImage { id, index } => {
                let path = current
                    .dock
                    .shared_image(id, index)
                    .context("This image is no longer in the messages")?;
                return Ok(Box::new(move || shared::load(std::path::Path::new(&path))));
            }
            Action::MessageVideo { id, index, offset } => {
                let path = current
                    .dock
                    .shared_video(id, index)
                    .context("This video is no longer in the messages")?;
                return Ok(Box::new(move || {
                    shared::video_part(std::path::Path::new(&path), offset)
                }));
            }
            Action::Diff { path, since } => {
                ensure!(changes.has_change(&path), "This diff is gone");
                let changes = changes.clone();
                return Ok(Box::new(move || diff(&changes, &path, since, revision)));
            }
            Action::Source { path } => {
                allowed(&path)?;
                let root = changes.root.clone();
                let base = changes.base.clone();
                return Ok(Box::new(move || source(&root, &base, &path)));
            }
            Action::Save {
                path,
                text,
                expected,
            } => {
                allowed(&path)?;
                ensure!(
                    current.error.is_none()
                        && !current.buffers.get(&path).is_some_and(|b| b.keep()),
                    "Resolve unsaved edits on the computer first"
                );
                let root = changes.root.clone();
                let pending = current.pending.clone();
                return Ok(Box::new(move || {
                    let result = save(&root, &path, &expected, &text)?;
                    pending.store(true, Ordering::Release);
                    Ok(result)
                }));
            }
            Action::Open { path } => {
                ensure!(changes.has_change(&path), "This diff is gone");
                self.projects[index].open_change(&path);
            }
            Action::Mark { path, revision } => {
                check(revision)?;
                ensure!(
                    changes.has_change(&path)
                        && !untracked(&path)
                        && changes.status(&path) != ReviewStatus::Unavailable,
                    "File cannot be marked"
                );
                self.projects[index].mark(&path);
                self.save_marks(index, cx);
            }
            Action::MarkAll { revision } => {
                check(revision)?;
                self.projects[index].mark_all();
                self.save_marks(index, cx);
            }
            Action::Message {
                name,
                body,
                revision,
            } => {
                if let Some(version) = revision {
                    check(version)?;
                }
                current.dock.phone_message(name, body)?;
            }
            Action::SetAgentOption {
                provider,
                field,
                value,
            } => {
                self.models
                    .select(&mut self.settings.agents, provider, field, &value)?;
                self.save_session(cx);
            }
            Action::Launch { programs, goal } => {
                ensure!(
                    current.error.is_none() && !current.loading(),
                    "Wait for the project to load"
                );
                self.phone_launch(programs, goal, window, cx)?;
            }
            Action::Team { control, intent } => self.phone_team(control, intent, window, cx)?,
            Action::TeamMessage {
                control,
                audience,
                body,
            } => {
                self.phone_team_message(control, audience, body)?;
            }
            Action::Terminal { name, text, key } => {
                current.dock.phone_input(&name, text, key, cx)?
            }
            Action::Close { name } => self.phone_close(&name, window, cx)?,
            Action::Snapshot { .. } | Action::Select | Action::Unpair => unreachable!(),
        }
        cx.notify();
        Ok(ready(Value::Null))
    }
}

fn review(
    changes: &Changeset,
    topics: Option<&std::collections::BTreeSet<store_code_git::topics::Topic>>,
) -> Value {
    let files: Vec<_> = changes
        .files()
        .iter()
        .map(|file| {
            let path = &file.path;
            let diff = changes.diff(path, false);
            json!({"path":path,"kind":diff.kind,"added":diff.added,"removed":diff.removed,
          "status":format!("{:?}",changes.status(path)), "queued":changes.listed(path,true),
          "markable":!untracked(path)&&changes.status(path)!=ReviewStatus::Unavailable,
          "priority":file_level(path,&diff.blocks).label()})
        })
        .collect();
    let focus: Vec<_> = match topics {
        Some(selected) => topic_picks(changes, true, selected),
        None => shortlist(changes, true),
    }
    .into_iter()
    .map(|p| {
        let step = &changes.diff(&p.path, true).blocks[p.block];
        // Keep the legacy strings decodable for older phones.
        let note = step.agent_note();
        json!({"path":p.path,"block":p.block,"question":note.as_deref().unwrap_or_default(),
                   "label":"","agentNote":note,"priority":step.level().label()})
    })
    .collect();
    json!({"files":files,"focus":focus,"unchanged":changes.unchanged})
}

fn diff(changes: &Changeset, path: &str, since: bool, revision: u64) -> Result<Value> {
    let diff = changes.diff(path, since);
    ensure!(
        diff.lines.len() <= 50000,
        "Open this large diff on the computer"
    );
    let lines: Vec<_> = diff
        .lines
        .iter()
        .map(|line| match line {
            DiffLine::Header(text) => json!({"kind":"header","text":text}),
            DiffLine::Added { new, text } => json!({"kind":"added","new":new+1,"text":text}),
            DiffLine::Removed { old, text } => json!({"kind":"removed","old":old+1,"text":text}),
            DiffLine::Context { old, new, text } => {
                json!({"kind":"context","old":old+1,"new":new+1,"text":text})
            }
        })
        .collect();
    let blocks:Vec<_>=diff.blocks.iter().map(|b|{
        let indices:Vec<_>=b.rows.iter().flat_map(|r|[r.before,r.after]).flatten().map(|n|b.header+n).collect();
        json!({"first":indices.iter().min(),"last":indices.iter().max(),"question":"","notes":b.notes.iter().map(|(line,n)|format!("Line {line} — {n}")).collect::<Vec<_>>()})
    }).collect();
    Ok(json!({"revision":revision,"lines":lines,"blocks":blocks,"note":diff.note}))
}

fn checkout(root: &std::path::Path) -> Result<Repo> {
    let repo = Repo::discover(root)?;
    ensure!(
        repo.root().canonicalize()? == root.canonicalize()?,
        "Checkout changed"
    );
    Ok(repo)
}

fn digest(raw: &str) -> String {
    STANDARD.encode(Sha256::digest(raw.as_bytes()))
}

fn source(root: &std::path::Path, base: &str, path: &str) -> Result<Value> {
    let repo = checkout(root)?;
    if pictures::raster(path) {
        let versions = repo.picture_versions(base, path)?;
        let image = |bytes: Vec<u8>| STANDARD.encode(bytes);
        return Ok(
            json!({"before":versions.before.map(image),"image":versions.now.map(image),"editable":false}),
        );
    }
    let file = SourceText::parse(repo.read_source(path)?);
    Ok(json!({"text":file.text,"version":digest(&file.raw),"editable":file.editable()}))
}

fn save(root: &std::path::Path, path: &str, expected: &str, text: &str) -> Result<Value> {
    let repo = checkout(root)?;
    let file = SourceText::parse(repo.read_source(path)?);
    ensure!(file.editable(), "Mixed line endings. Edit on the computer.");
    let encoded = file.encode(text);
    if digest(&file.raw) != expected
        || repo.write_source(path, Some(&file.raw), &encoded)? != SaveOutcome::Saved
    {
        bail!("File changed on disk. Keep your draft and reload to compare.")
    }
    Ok(json!({"version":digest(&encoded)}))
}

#[cfg(test)]
mod tests {
    use super::{digest, save, source};
    #[cfg(target_os = "macos")]
    use super::{ready, review, transport, Action, Changeset};
    #[cfg(target_os = "macos")]
    use anyhow::{bail, Context};
    use anyhow::{ensure, Result};
    #[cfg(target_os = "macos")]
    use serde_json::json;
    use std::process::Command;
    #[cfg(target_os = "macos")]
    use std::{io::Write, process::Stdio, time::Duration};

    #[cfg(target_os = "macos")]
    #[test]
    fn swift_client_pairs_with_rust_on_loopback() -> Result<()> {
        let ios = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ios");
        let temp = tempfile::tempdir()?;
        let exe = temp.path().join("link-smoke");
        ensure!(
            Command::new("swiftc")
                .current_dir(ios)
                .args([
                    "-swift-version",
                    "5",
                    "STORECode/PhoneLink.swift",
                    "STORECode/Protocol.swift",
                    "STORECode/Session.swift",
                    "Tests/LinkSmoke.swift",
                    "-o"
                ])
                .arg(&exe)
                .status()?
                .success(),
            "Swift compile failed"
        );
        let (tx, rx) = async_channel::bounded(1);
        let host = transport::loopback(tx)?;
        let (tx2, rx2) = async_channel::bounded(1);
        let second = transport::loopback(tx2)?;
        let mut client = Command::new(exe).stdin(Stdio::piped()).spawn()?;
        {
            use base64::Engine;
            let mut input = client.stdin.take().unwrap();
            for desktop in [&host, &second] {
                let offer = desktop.invitation.as_ref().unwrap();
                let png = super::qr::png(&offer.code)?;
                writeln!(input, "{}", super::STANDARD.encode(png))?;
            }
        }
        let receive = |channel: &async_channel::Receiver<super::Call>| -> Result<super::Call> {
            let start = std::time::Instant::now();
            loop {
                if let Ok(call) = channel.try_recv() {
                    return Ok(call);
                }
                if start.elapsed() > Duration::from_secs(45) {
                    bail!("Timed out waiting for client");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let respond = |channel: &async_channel::Receiver<super::Call>,
                       project: u64,
                       revision: u64|
         -> Result<()> {
            let call = receive(channel)?;
            ensure!(
                matches!(call.request.action, Action::Snapshot { .. }),
                "Unexpected command after reconnect"
            );
            let mut data = json!({
                "projects":[{"id":project,"name":"Test","branch":"main","pending":0}],
                "revision":revision,"active":project,"base":"test","loading":false,
                "dock":{"tabs":[],"statuses":{},"messages":[],"starting":false},
                "review":review(&Changeset::default(), None)
            });
            if revision == 1 {
                let catalog = store_code_agents::models::Catalog {
                    claude: store_code_agents::models::parse(
                        super::Provider::Claude,
                        &json!([{"value":"opus","displayName":"Opus"}]),
                    ),
                    ..Default::default()
                };
                data["agentOptions"] = json!(catalog.menus(&Default::default()));
            }
            // Older desktops omit usage. Test both formats.
            if matches!(revision, 7 | 71 | 74 | 75) {
                data["usage"] = json!([
                    {"name":"Claude","windows":[],"note":"Usage appears later"},
                    {"name":"Codex","windows":[{"label":"Weekly","used":21.0,"resets":"2h 0m"}],"note":null}
                ]);
                data["dock"]["goal"] = json!("Test release");
                data["dock"]["outlook"] = json!({
                    "result":{"notes":[{"name":"worker","text":"All tests pass"}],"failing":[]},
                    "headline":"1 agent working","eta":"Estimating","phase":"working",
                    "progress":{"done":1,"total":4},"goal":"Test release","updated":"Last update just now",
                    "now":[{"name":"worker","task":"Run tests"}],"more":0
                });
                data["dock"]["team"] = if revision != 71 {
                    json!({"id":41,"phase":"running","waiting":[],
                           "chat":{"id":41,"after":2,"lead":"lead","members":["lead","worker"],
                           "live":["lead","worker"]}})
                } else {
                    json!({"id":42,"phase":"ready","waiting":[]})
                };
                if revision == 75 {
                    data["dock"]["messages"] = json!([
                        {"id":2,"from":"reviewer","to":"lead","body":"Role prompt"},
                        {"id":3,"from":"lead","to":"worker","body":"Private assignment"},
                        {"id":4,"from":"other","to":"reviewer","body":"Separate tab"},
                        {"id":5,"from":"lead","to":"reviewer","body":"Worker is testing checkout."},
                        {"id":6,"from":"reviewer","to":"lead","body":"Check totals","batch":6},
                        {"id":7,"from":"reviewer","to":"worker","body":"Check totals","batch":6},
                        {"id":8,"from":"worker","to":"reviewer","body":"Totals match.","reply_to":7}
                    ]);
                }
            }
            if revision == 5 || revision == 7 {
                let status = if revision == 5 { "Pending" } else { "Changed" };
                data["review"] = json!({
                    "files":[{"path":"test.rs","kind":"Modified","priority":"High","added":2,
                        "removed":1,"status":status,"markable":true,"queued":true}],
                    "focus":[{"path":"test.rs","label":"Logic","question":"First","block":0,"priority":"Medium"},
                             {"path":"test.rs","label":"Logic","question":"Second","block":1}],
                    "unchanged":[]
                });
            }
            call.reply.send(Ok(ready(data))).ok().context("Client quit")
        };
        respond(&rx, 1, 1)?;
        let change = receive(&rx)?;
        assert_eq!(change.request.project, Some(1));
        assert!(
            matches!(change.request.action, Action::SetAgentOption {provider: super::Provider::Claude,field: super::Field::Model,value} if value=="opus")
        );
        change
            .reply
            .send(Ok(ready(serde_json::Value::Null)))
            .ok()
            .context("Client quit")?;
        respond(&rx, 1, 1)?;
        let next = receive(&rx)?;
        assert_eq!(next.request.project, Some(1));
        assert!(matches!(next.request.action, Action::Diff{path,since:true} if path=="test.rs"));
        next.reply
            .send(Ok(ready(
                json!({"revision":1,"lines":[{"kind":"added","new":1,"text":"✓"}],"blocks":[]}),
            )))
            .ok()
            .context("Client quit")?;
        for revision in 2..=4 {
            respond(&rx, 1, revision)?;
        }
        // Drop Wi-Fi mid-poll without revoking access.
        let lost = receive(&rx)?;
        ensure!(
            matches!(lost.request.action, Action::Snapshot { .. }),
            "Unexpected write"
        );
        drop(lost);
        respond(&rx, 1, 5)?;
        let mark = receive(&rx)?;
        ensure!(
            matches!(mark.request.action, Action::Mark{path,revision:5} if path=="test.rs"),
            "Missing mark"
        );
        mark.reply
            .send(Ok(ready(serde_json::Value::Null)))
            .ok()
            .context("Client quit")?;
        // The mark saved before the list could refresh.
        let refresh = receive(&rx)?;
        ensure!(
            matches!(refresh.request.action, Action::Snapshot { known: None }),
            "Expected a full refresh"
        );
        refresh
            .reply
            .send(Err(anyhow::anyhow!("Temporary read error")))
            .ok()
            .context("Client quit")?;
        respond(&rx2, 2, 6)?;
        respond(&rx, 1, 7)?;
        for (recipient, revision) in [(super::Audience::Lead, 74), (super::Audience::Team, 75)] {
            let call = receive(&rx)?;
            ensure!(call.request.project == Some(1), "Wrong chat project");
            let Action::TeamMessage {
                control: 41,
                audience,
                body,
            } = call.request.action
            else {
                bail!("Expected a team chat message");
            };
            assert_eq!(recipient, audience);
            if audience == super::Audience::Lead {
                assert!(body.contains("each agent"));
            } else {
                assert_eq!(body, "Check totals");
            }
            call.reply
                .send(Ok(ready(serde_json::Value::Null)))
                .ok()
                .context("Client quit")?;
            respond(&rx, 1, revision)?;
        }
        for (id, revision) in [(41, 71), (42, 72)] {
            let action = receive(&rx)?;
            ensure!(action.request.project == Some(1), "Wrong team project");
            ensure!(
                matches!(
                    (id, action.request.action),
                    (
                        41,
                        Action::Team {
                            control: 41,
                            intent: super::TeamIntent::Ask
                        }
                    ) | (
                        42,
                        Action::Team {
                            control: 42,
                            intent: super::TeamIntent::Confirm
                        }
                    )
                ),
                "Expected a separate team save and confirmation"
            );
            action
                .reply
                .send(Ok(ready(serde_json::Value::Null)))
                .ok()
                .context("Client quit")?;
            respond(&rx, 1, revision)?;
        }
        let image = receive(&rx)?;
        let Action::Terminal {
            name,
            text: Some(text),
            key: None,
        } = image.request.action
        else {
            bail!("Image paste must not press Enter");
        };
        ensure!(
            image.request.project == Some(1) && name == "shell-1",
            "Wrong image destination"
        );
        let path = text
            .strip_prefix("inspect \"")
            .and_then(|s| s.strip_suffix('"'))
            .context("Missing image path")?;
        ensure!(
            image::open(path)?.width() == 8,
            "Expected the uploaded image"
        );
        image
            .reply
            .send(Ok(ready(serde_json::Value::Null)))
            .ok()
            .context("Client quit")?;
        respond(&rx, 1, 73)?;
        respond(&rx2, 2, 8)?;
        ensure!(client.wait()?.success(), "Swift client failed");
        for _ in 0..30 {
            if rx.is_closed() && rx2.is_closed() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        bail!("Listener stayed open after disconnect")
    }

    #[test]
    fn phone_focus_only_sends_matching_agent_explanations() -> Result<()> {
        use store_code_git::{topics::Topic, Repo};
        let dir = tempfile::tempdir()?;
        let repo = Repo::init_empty(dir.path())?;
        let mut changes = super::Changeset::default();
        let topics = std::collections::BTreeSet::from(Topic::ALL);
        let path = "page.tsx";
        let source = dir.path().join(path);
        std::fs::write(&source, "import { Pause } from 'lucide-react';\n")?;
        changes.refresh(dir.path(), "HEAD")?;
        let snapshot = super::review(&changes, Some(&topics));
        assert!(snapshot["focus"].as_array().unwrap().is_empty());
        assert_eq!(snapshot["files"][0]["added"], 1);
        std::fs::write(&source, "if (paused) return;\n")?;
        changes.refresh(dir.path(), "HEAD")?;
        let snapshot = super::review(&changes, Some(&topics));
        assert!(snapshot["focus"][0]["agentNote"].is_null());
        assert_eq!(snapshot["focus"][0]["question"], "");
        assert_eq!(
            super::diff(&changes, path, true, 1)?["blocks"][0]["question"],
            ""
        );
        repo.review_note(&changes.base, path, 1, "Stop advancing when paused.")?;
        changes.refresh(dir.path(), "HEAD")?;
        let snapshot = super::review(&changes, Some(&topics));
        assert_eq!(
            snapshot["focus"][0]["agentNote"],
            "Agent note · Line 1 — Stop advancing when paused."
        );
        assert_eq!(
            super::diff(&changes, path, true, 2)?["blocks"][0]["notes"][0],
            "Line 1 — Stop advancing when paused."
        );
        Ok(())
    }

    #[test]
    fn phone_edits_preserve_the_original_format_and_reject_stale_writes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        ensure!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(&root)
                .status()?
                .success(),
            "git init failed"
        );
        let path = root.join("data.rs");
        let raw = "\u{feff}one\r\n";
        std::fs::write(&path, raw)?;
        let version = digest(raw);
        save(&root, "data.rs", &version, "two\n")?;
        assert_eq!(std::fs::read_to_string(&path)?, "\u{feff}two\r\n");
        assert!(save(&root, "data.rs", &version, "three\n").is_err());
        assert!(source(&root, "HEAD", "../outside").is_err());
        Ok(())
    }
}
