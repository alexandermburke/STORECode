<div align="center">

<img src="crates/app/assets/store-code.png" width="112" alt="STORE Code lotus icon">

# STORE Code: AI code review editor for Claude Code and Codex

**A free, open source, review-first code editor designed around LLM workflows.**

Built in Rust. No telemetry. By STORE Management LLC.

![Built in Rust](https://img.shields.io/badge/built%20in-Rust-dea584?style=flat-square&logo=rust&logoColor=white)
![Windows 11](https://img.shields.io/badge/platform-Windows%2011-3b8eea?style=flat-square)
![No telemetry](https://img.shields.io/badge/telemetry-none-58c98b?style=flat-square)

[**Download for Windows**](https://github.com/alexandermburke/STORECode/releases/download/latest/STORE-Code-windows-x64.zip)

[Features](#features) · [Get started](#get-started) · [Compare](#how-it-compares) · [FAQ](#faq) · [Shortcuts](#shortcuts) · [Privacy](#privacy)

</div>

![A team of four agents in Orchestrate. One has a question, one is ready for review and one has a failing test.](.github/images/orchestrate.png)

STORE Code is a free desktop code editor for Windows that helps you review code
written by AI coding agents such as Claude Code and OpenAI Codex. If you want an
alternative to VS Code, Zed or T3 Code that starts from the review, this is it.

Agents write code faster than anyone can read it. STORE Code puts the reading
first. Run your agents in real terminals, see every change as it lands, and
keep track of what you have and have not reviewed.

## Features

### Review what matters first

**Focus** turns a large change into a short list of decisions, side by side,
with a question for each. **Continuous** shows every change in one scroll. Mark
a file reviewed and it comes back only if it changes again.

![A side by side diff of a pricing change with syntax colors and changed words highlighted](.github/images/focus.png)

### Direct a team of agents

Give one goal to a lead and up to four workers, using Codex, Claude or both.
**Orchestrate** shows who needs you, who is ready for review, which checks fail,
which files two agents both claim and which changes nobody claims. Answer a
question without leaving the page.

![An agent asks how two discounts should combine and the reply is being typed](.github/images/question.png)

### Edit in place

Fix a line yourself with syntax colors, undo, redo and auto save. If an agent
changes the same file while you type, STORE Code keeps both versions and asks
which one to use.

![The editor with a saved comment and the auto save indicator](.github/images/editor.png)

### Read plans like documents

`AGENTS.md`, `CLAUDE.md`, roadmaps and other Markdown files open as a formatted
page. Switch to **Edit** for the source.

![A planning document with a table, a task list and a code sample](.github/images/markdown.png)

### And more

- Real terminals for PowerShell, Codex and Claude, with separate tabs for each project.
- Live updates for staged, unstaged and untracked files.
- Syntax colors for Rust, TypeScript, JavaScript, Python, Java, Kotlin, Go, C, C++, C#, SQL, HTML, CSS and more.
- Comments on changed lines, sent to an agent as one batch.
- Several projects open at once, each with its own review, agents and messages.

Screenshots show a demo project with scripted agents.

## Get started

### Download

1. Download [STORE-Code-windows-x64.zip](https://github.com/alexandermburke/STORECode/releases/download/latest/STORE-Code-windows-x64.zip).
2. Unzip it and run `store-code.exe`.

You need Windows 11 and [Git](https://git-scm.com/download/win). To run agents,
install the Codex or Claude Code CLI and sign in. The app is not code signed
yet, so Windows may ask you to confirm the first launch. Each download has a
SHA-256 file on the [release page](https://github.com/alexandermburke/STORECode/releases/tag/latest).

Press `Ctrl+O` to open a project.

### Build from source

You need Windows 11, Git and:

- Rust: `winget install Rustlang.Rustup`
- Visual Studio 2022 Build Tools with the C++ workload and the Windows 11 SDK

```powershell
git clone https://github.com/alexandermburke/STORECode.git
cd STORECode
cargo run
```

The first build takes several minutes. Later builds are much faster.

Name projects at launch to open them:

```powershell
cargo run -- C:\work\api "C:\work\web app"
cargo run -- --base HEAD~1 C:\work\api
```

Each project is compared with the commit it had when you opened it. Use
`--base` to pick another one. If a project already has many edits, choose
**Mark all files reviewed** to start from a clean list.

## Shortcuts

| Keys | Action |
|---|---|
| `F7` / `Shift+F7` | Next or previous change |
| `Ctrl+S` | Save the open file |
| `Ctrl+O` | Add a project |
| `Ctrl+B` | Show or hide the sidebar |
| `Ctrl+J` | Show or hide the terminal panel |

## How it compares

VS Code, Zed and T3 Code are good tools with more features and more platforms.
STORE Code does one job: it helps you understand and approve what agents changed.

| Tool | What it is | Choose it when you want |
|---|---|---|
| **STORE Code** | A review-first editor for agent changes | To track which agent changes you have read, on Windows |
| [VS Code](https://code.visualstudio.com) | A general code editor with a large extension library | Extensions, debugging and support for almost any language |
| [Zed](https://github.com/zed-industries/zed) | "A high-performance, multiplayer code editor" | Fast everyday editing and live collaboration |
| [T3 Code](https://github.com/pingdotgg/t3code) | "The open-source control plane for coding agents" | To run many kinds of agents from a computer or phone |

STORE Code has no extensions, debugger or language server. You can keep your
current editor and use STORE Code beside it on the same project. Quotes come
from each project's own page, read in December 2026.

## FAQ

### What is STORE Code?

A free, open source code editor for reviewing changes made by AI coding agents.
It is written in Rust with GPUI, the UI framework from Zed, and runs on Windows 11.

### Is STORE Code a VS Code alternative?

Yes, for reviewing agent changes and making quick edits. For extensions or
debugging, keep VS Code and run both.

### How is it different from Zed?

Zed is a full editor for writing code. STORE Code is built around review: it
remembers the version of each file you reviewed and shows only what changed since.

### How is it different from T3 Code?

T3 Code focuses on controlling agents across many providers and devices. STORE
Code focuses on reading their changes, and runs Codex and Claude in real terminals.

### Does it work with Claude Code and Codex?

Yes. It starts the Claude Code and Codex CLIs you already have, with your own
sign-in. One agent can lead a team of up to four workers.

### Does STORE Code collect telemetry?

No. See [Privacy](#privacy).

### Does it run on macOS or Linux?

Not yet. Windows 11 is the only supported platform today.

## Privacy

- STORE Code sends no telemetry, analytics or crash reports. It needs no account.
- Agents talk to each other through a relay on your own computer.
- Reviewed versions stay on your computer, encrypted for your Windows user.
- Codex and Claude are separate programs. When you start one, it contacts its
  own provider under that provider's terms.

## Development

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

| Crate | Purpose |
|---|---|
| `app` | Window, views and input, built on GPUI |
| `core` | Review state, file tree and document rules |
| `git` | Changes, diffs, saved sessions and safe file writes |
| `terminal` | Terminal sessions |
| `agents` | Agent launching, messages and status |

---

<div align="center">

© STORE Management LLC

Codex is a product of OpenAI and Claude is a product of Anthropic. VS Code, Zed
and T3 Code belong to their owners. STORE Code is not affiliated with any of them.

</div>
