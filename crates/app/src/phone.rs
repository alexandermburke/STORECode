//! One paired phone controls the existing window. Keep all file I/O and JSON
//! encoding on the transport thread. Only the UI thread may mutate GPUI entities.
mod transport;
use super::*;
use anyhow::{bail, ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{mpsc::SyncSender, Arc};
use store_code_core::{document::untracked, review::ReviewStatus};
use store_code_git::{
    changeset::Changeset,
    diff::DiffLine,
    plan::{file_level, shortlist},
    source_text::{SaveOutcome, SourceText},
    Repo,
};
pub use transport::Host;

actions!(store_code, [PairPhone, StopPhone]);

type Work = Box<dyn FnOnce() -> Result<Value> + Send>;
struct Call {
    request: Request,
    reply: SyncSender<Result<Work>>,
}

#[derive(Deserialize)]
pub struct Request {
    project: Option<u64>,
    #[serde(flatten)]
    action: Action,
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
    Launch {
        programs: Vec<String>,
        goal: Option<String>,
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
}

fn ready(value: Value) -> Work {
    Box::new(move || Ok(value))
}

impl Workspace {
    pub fn stop_phone(&mut self, _: &StopPhone, _: &mut Window, cx: &mut Context<Self>) {
        self.phone = None;
        cx.notify();
    }

    pub fn pair_phone(&mut self, _: &PairPhone, window: &mut Window, cx: &mut Context<Self>) {
        let confirm = window.prompt(PromptLevel::Warning, "Allow iPhone control?",
            Some("The paired phone can read and edit open projects and run commands as you. Pair only on a trusted network. Copy the single-use code to your iPhone within 3 minutes. This phone can reconnect until you stop control, quit STORE Code or pair a new phone."),
            &["Cancel", "Enable and copy code"],cx);
        cx.spawn_in(window, async move |this, cx| {
            if confirm.await != Ok(1) {
                return;
            }
            let (tx, rx) = async_channel::bounded(1);
            let result = cx
                .background_spawn(async move { transport::start(transport::local_address()?, tx) })
                .await;
            let Ok(Some(session)) = this.update_in(cx, |this, window, cx| match result {
                Ok((host, code)) => {
                    let session = host.paired.clone();
                    this.phone = Some(host);
                    cx.write_to_clipboard(ClipboardItem::new_string(code));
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

    fn phone_call(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Work> {
        let index = self.active;
        if let Action::Snapshot { known } = request.action {
            let current = self.current();
            let projects:Vec<_>=self.projects.iter().filter(|p|!p.closed).map(|p|{
                json!({"id":p.phone_id, "name":p.path.file_name().unwrap_or_default().to_string_lossy(),
                    "branch":p.changes.branch,"pending":p.layout.markable})
            }).collect();
            let mut state = json!({"projects":projects,"active":current.phone_id,"revision":current.mark_generation,
                "base":current.changes.base,"loading":current.loading(),
                "warning":current.error.as_ref().or(current.save_error.as_ref()).or(current.changes.storage_error.as_ref()),
                "dock":current.dock.phone_snapshot(cx)});
            let changed =
                request.project != Some(current.phone_id) || known != Some(current.mark_generation);
            // Terminal polls are frequent. Only copy the checkout when its revision changes.
            if !changed {
                return Ok(ready(state));
            }
            let changes = current.changes.clone();
            return Ok(Box::new(move || {
                state["review"] = review(&changes);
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
                "The review changed on the Mac. Refresh before continuing."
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
                    "Resolve unsaved edits on the Mac first"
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
            Action::Launch { programs, goal } => {
                ensure!(
                    current.error.is_none() && !current.loading(),
                    "Wait for the project to load"
                );
                self.phone_launch(programs, goal, window, cx)?;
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

fn review(changes: &Changeset) -> Value {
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
    let focus: Vec<_> = shortlist(changes, true)
        .into_iter()
        .map(|p| {
            let step = &changes.diff(&p.path, true).blocks[p.block];
            json!({"path":p.path,"block":p.block,"question":step.question,"label":step.label})
        })
        .collect();
    json!({"files":files,"focus":focus,"unchanged":changes.unchanged})
}

fn diff(changes: &Changeset, path: &str, since: bool, revision: u64) -> Result<Value> {
    let diff = changes.diff(path, since);
    ensure!(diff.lines.len() <= 50000, "Open this large diff on the Mac");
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
        json!({"first":indices.iter().min(),"last":indices.iter().max(),"question":b.question,"notes":b.notes.iter().map(|(_,n)|n).collect::<Vec<_>>()})
    }).collect();
    Ok(json!({"revision":revision,"lines":lines,"blocks":blocks,"note":diff.note}))
}

fn checkout(root: &std::path::Path) -> Result<Repo> {
    let repo = Repo::discover(root)?;
    ensure!(repo.root() == root, "Checkout changed");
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
    ensure!(file.editable(), "Mixed line endings. Edit on the Mac.");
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
    use super::{digest, ready, review, save, source, transport, Action, Changeset};
    use anyhow::{bail, ensure, Context, Result};
    use serde_json::json;
    use std::{
        io::Write,
        net::Ipv4Addr,
        process::{Command, Stdio},
        time::Duration,
    };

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
        let (_host, code) = transport::start(Ipv4Addr::LOCALHOST, tx)?;
        let mut client = Command::new(exe).stdin(Stdio::piped()).spawn()?;
        writeln!(client.stdin.take().unwrap(), "{code}")?;
        let receive = || -> Result<super::Call> {
            let start = std::time::Instant::now();
            loop {
                if let Ok(call) = rx.try_recv() {
                    return Ok(call);
                }
                if start.elapsed() > Duration::from_secs(45) {
                    bail!("Timed out waiting for client");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let respond = |revision: u64| -> Result<()> {
            let call = receive()?;
            ensure!(
                matches!(call.request.action, Action::Snapshot { .. }),
                "Unexpected command after reconnect"
            );
            let data = json!({
                "projects":[{"id":1,"name":"Test","branch":"main","pending":0}],
                "revision":revision,"active":1,"base":"test","loading":false,
                "dock":{"tabs":[],"statuses":{},"messages":[],"starting":false},
                "review":review(&Changeset::default())
            });
            call.reply.send(Ok(ready(data))).ok().context("Client quit")
        };
        respond(1)?;
        let next = receive()?;
        assert_eq!(next.request.project, Some(1));
        assert!(matches!(next.request.action, Action::Diff{path,since:true} if path=="test.rs"));
        next.reply
            .send(Ok(ready(
                json!({"revision":1,"lines":[{"kind":"added","new":1,"text":"✓"}],"blocks":[]}),
            )))
            .ok()
            .context("Client quit")?;
        for revision in 2..=4 {
            respond(revision)?;
        }
        // Simulate losing Wi-Fi during a foreground poll without revoking access.
        let lost = receive()?;
        ensure!(
            matches!(lost.request.action, Action::Snapshot { .. }),
            "Unexpected write"
        );
        drop(lost);
        respond(5)?;
        ensure!(client.wait()?.success(), "Swift client failed");
        for _ in 0..30 {
            if rx.is_closed() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        bail!("Listener stayed open after disconnect")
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
