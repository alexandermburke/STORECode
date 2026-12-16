<div align="center">

<img src="crates/app/assets/store-code.png" width="112" alt="STORE Code lotus icon">

# STORE Code

**A free, open source code editor for reviewing what Claude Code and Codex wrote.**

Built in Rust by STORE Management LLC. No telemetry.

![Built in Rust](https://img.shields.io/badge/built%20in-Rust-dea584?style=flat-square&logo=rust&logoColor=white)
![Windows 11](https://img.shields.io/badge/platform-Windows%2011-3b8eea?style=flat-square)
![macOS](https://img.shields.io/badge/platform-macOS-333333?style=flat-square&logo=apple)
![No telemetry](https://img.shields.io/badge/telemetry-none-58c98b?style=flat-square)

[**Download for Windows**](https://github.com/alexandermburke/STORECode/releases/download/latest/STORE-Code-windows-x64.zip) · [**Download macOS preview**](https://github.com/alexandermburke/STORECode/releases/tag/macos-latest)

[Features](#features) · [Performance](#performance) · [Get started](#get-started) · [Compare](#how-it-compares) · [FAQ](#faq) · [Shortcuts](#shortcuts) · [Privacy](#privacy)

</div>

![Starting a team of four agents, then watching their progress in Orchestrate until one has a question](.github/images/orchestrate.gif)

STORE Code is a code editor for Windows and macOS built around code review.
Claude Code and Codex run in its terminals. Their edits show up as diffs while
they work. STORE Code remembers which files you have already read. When an
agent touches one of those files again, it goes back in the queue.

It works as an alternative to VS Code, Zed or T3 Code if most of your day is
reading agent changes. It also runs fine next to any of them.

## Features

### Reviewing changes

**Focus** picks out the changes most worth checking and shows them one at a time,
side by side. **Continuous** is the whole diff in one scroll. Use whichever
suits the change.

![Stepping through the highest priority changes, marking files reviewed and switching to Continuous](.github/images/focus.gif)

### Running several agents

Give a lead agent a goal and up to four workers. They can be Codex, Claude or a
mix. The **Orchestrate** page shows who is stuck, who is done and which checks
failed. It also flags files that two agents are both editing. If an agent has a
question, you can answer it there.

![Answering an agent that asks how two discounts should combine, then the team finishing](.github/images/question.gif)

### Editing

You can fix things yourself without switching apps. Files save automatically. If
an agent changes a file while you are typing in it, you choose which version to
keep.

![Adding a line in the editor, then leaving a comment on the diff](.github/images/editor.gif)

### Markdown

`AGENTS.md`, `CLAUDE.md`, plans and other Markdown files open as formatted pages
instead of source. Click **Edit** to change them. They stay out of the review
queue, and **All changes** still shows their diffs.

![Reading AGENTS.md and a plan as formatted pages](.github/images/markdown.gif)

### Also included

- Shell, Codex and Claude terminals, with separate tabs per project.
- Live updates for staged, unstaged and untracked files.
- Syntax colors for Rust, TypeScript, JavaScript, Python, Java, Kotlin, Go, C, C++, C#, SQL, HTML, CSS and more.
- Comments on changed lines that you send to an agent in one go.
- Several projects open at once.

The recordings use a demo project with scripted agents.

## Performance

STORE Code is a native Rust app drawn on the GPU with GPUI, the UI framework the
Zed team wrote. There is no bundled browser, so it leaves more memory for your
agents, builds and dev servers.

Both apps had Microsoft's TypeScript repository open, with about 70,000 files and
3,140 of them changed. Each number is the median of five runs:

| | STORE Code | VS Code 1.150 | |
|---|---:|---:|---|
| Private memory | **169 MiB** | 1,107 MiB | 6.6x less |
| Size on disk | **64 MiB** | 943 MiB | 15x less |
| Processes | **1** | 11 | |
| Window appears | 310 ms | 249 ms | Inconsequential |
| Idle CPU, share of one core | 0.46% | 0.52% | Inconsequential |

**Test PC:** Intel Core Ultra 9 285K (24 cores), 32 GB DDR5-5600, NVIDIA GeForce
RTX 5080, 2 TB Micron 3500 NVMe SSD, 3440 x 1440 at 143 Hz, Windows 11 Home.

These runs are from one PC on December 15, 2026, so expect your numbers to
differ. Idle CPU covers two minutes, starting 30 seconds after launch. VS Code
had a new profile with extensions off. Neither app had a terminal or agent
running. VS Code also includes many features STORE Code does not. To repeat the
test, build the release app and run
[Compare-Editors.ps1](scripts/Compare-Editors.ps1).

## Get started

### iPhone development build

Use the `ios` branch for **both** the iPhone client and its paired Mac host.
The standalone macOS preview uses a separate branch and lacks the iPhone menu.
This branch has a native SwiftUI client for iOS 17 and later. You can open
and edit UTF-8 text and Markdown from Files on the phone. The paired Mac runs
Git, review storage, terminal processes and agent CLIs.

1. On the Mac, build this checkout with `./scripts/Build-macOS.sh`. Quit any
   earlier STORE Code instance, then open `target/macos/STORE Code.app`.
2. Open [ios/STORECode.xcodeproj](ios/STORECode.xcodeproj) in Xcode with
   iOS support. Select your Apple account and signing team, give the app a
   unique bundle ID if needed, and choose your paired iPhone. Enable Developer
   Mode on the phone if prompted. Click Run. See
   [Apple’s device setup guide](https://developer.apple.com/documentation/xcode/running-your-app-on-simulated-or-physical-devices).
   Alternatively, after Xcode pairing and account setup, run
   `TEAM_ID=yourTeam DEVICE_ID=yourUDID ./scripts/Install-iPhone.sh`.
   Set `BUNDLE_ID` to override the default. The script requests development
   provisioning and installs directly on that device.
3. Join the same trusted private Wi-Fi network. On the Mac select
   **iPhone → Pair iPhone** and approve copying a code. Paste it into the
   phone app within three minutes using Universal Clipboard. Allow local
   network access when prompted.

**Treat the code like a password.** Its first successful use grants full
terminal control with your Mac account's privileges. Keep it private. The
phone verifies the Mac certificate from the code on every TLS 1.3 connection.
The Mac replaces the single-use code with a separate reconnect key. Only
that phone can reconnect, using its device-only Keychain entry. The local
agent relay stays on loopback.

After sleep, app switching or a temporary Wi-Fi interruption, the phone
reconnects to the same running Mac app and refreshes the workspace. The Mac
keeps listening on its private network address. Terminal commands, edits
and agent messages are never sent again automatically. Check their result
on the Mac if a connection drops while sending.

**Stop iPhone Control** on the Mac, pairing another phone or quitting the Mac
app revokes access. Choose **Forget Mac** on a disconnected phone to return
to pairing. If the Mac's network address changes, start a new pairing.
The splash runs once on launch. The ASCII lotus on the pairing, Projects
and Agents screens stays still with Reduce Motion enabled.

The phone follows the Mac's active project. Switch between open projects,
review focused steps or full file diffs, send line comments, mark versions,
browse files, compare images, save text, start shells or teams, read terminal
screens and reply to agents. Changes to tracked text use explicit Save with
a disk version check. A stale file requires reload. Terminal views show the
current grid with text and control keys. The Mac retains scrollback, complex
terminal interactions, full syntax highlighting and project folder selection.

The **iPhone simulator** GitHub workflow builds and launches a locally signed
simulator app and uploads it with a launch screenshot. Physical devices use
the local signing steps above. The checked-in Xcode project can be regenerated
with XcodeGen 2.46 using `xcodegen generate --spec ios/project.yml`.

### Windows download

1. Download [STORE-Code-windows-x64.zip](https://github.com/alexandermburke/STORECode/releases/download/latest/STORE-Code-windows-x64.zip).
2. Unzip it and run `store-code.exe`.

You need Windows 11 and [Git](https://git-scm.com/download/win). To run agents,
install the Codex or Claude Code CLI and sign in. The app is not code signed
yet, so Windows may ask you to confirm the first launch. Each download has a
SHA-256 file on the [release page](https://github.com/alexandermburke/STORECode/releases/tag/latest).

Press `Ctrl+O` to open a project.

### macOS

Download the [macOS preview](https://github.com/alexandermburke/STORECode/releases/tag/macos-latest)
and extract the ZIP. The arm64 build runs on Apple Silicon. Each ZIP has a
SHA-256 checksum on the release page. The app uses an ad hoc signature and
has no Apple notarization, so macOS may block it. You can also build locally.

#### Build from source on macOS

Install the Xcode Command Line Tools with `xcode-select --install` and install
[stable Rust with rustup](https://rustup.rs/). From the repository root, run

```sh
./scripts/Build-macOS.sh
open "target/macos/STORE Code.app"
```

Choose one or more Git projects on first launch. STORE Code reopens them next
time. The script builds for the current Mac and writes an app, a ZIP and its
SHA-256 checksum in `target/macos/`.

For development, run `cargo run` or `cargo run -- --base HEAD~1 ~/work/api`.
The Mac build uses the same Rust workspace and GPUI views with Metal, native
window controls and a login shell (zsh by default). Install and sign in to the
Codex or Claude Code CLI to use agent tabs. The app searches the inherited
PATH plus `~/.local/bin`, `~/.cargo/bin` and the standard Homebrew locations.
For a custom CLI location, launch the executable from a shell with that PATH.

### Build from source on Windows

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

| Windows | macOS | Action |
|---|---|---|
| `F7` / `Shift+F7` | `F7` / `Shift+F7` | Next or previous change |
| `Ctrl+S` | `⌘S` | Save the open file |
| `Ctrl+O` | `⌘O` | Add a project |
| `Ctrl+B` | `⌘B` | Show or hide the sidebar |
| `Ctrl+J` | `⌘J` | Show or hide the terminal panel |
| Ctrl+Shift+grave | `⌘T` | New shell |

On Mac keyboards with media keys, hold Fn to send F7. In a Mac terminal,
`⌘C` copies a selection, `⇧⌘C` copies the screen, `⌘V` pastes and `Ctrl+C`
interrupts a command.

## How it compares

All three of these do more than STORE Code does, and on more platforms.

| Tool | What it is | Choose it when you want |
|---|---|---|
| **STORE Code** | A code editor built around review | To keep track of which agent changes you have read |
| [VS Code](https://code.visualstudio.com) | A general code editor with a large extension library | Extensions, debugging and support for almost any language |
| [Zed](https://github.com/zed-industries/zed) | "A high-performance, multiplayer code editor" | Fast everyday editing and live collaboration |
| [T3 Code](https://github.com/pingdotgg/t3code) | "The open-source control plane for coding agents" | To run many kinds of agents from a computer or phone |

STORE Code has no extensions, debugger or language server. The quotes are from
each project's own page, as of December 2026.

## FAQ

### Can it replace VS Code?

For reading agent changes and making small edits, yes. If you rely on extensions
or a debugger, keep VS Code open too.

### Do I need an API key?

STORE Code does not ask for one. It starts the Claude Code and Codex CLIs you
already have, with whatever sign-in they use.

### Does it run on Linux?

The desktop targets are Windows 11 and macOS.

## Privacy

- STORE Code sends no telemetry, analytics or crash reports. It needs no account.
- Agents talk to each other through a relay on your own computer.
- Windows protects reviewed versions with DPAPI. On macOS the app encrypts
  them with AES-256-GCM using a key stored in your default Keychain. The
  encrypted snapshots and a separate plain JSON file for project paths and
  settings live in `~/Library/Application Support/STORECode/`.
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
