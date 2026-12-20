<div align="center">

<img src="crates/app/assets/store-code.png" width="112" alt="STORE Code lotus icon">

# STORE Code

**A free, open source editor for reviewing code as Claude Code and Codex write it.**

Orchestrate agents through the official CLIs. Keep your subscriptions and MCP
servers. **STORE Code adds no fees.**

Built in Rust by STORE Management LLC. No telemetry.

![Built in Rust](https://img.shields.io/badge/built%20in-Rust-dea584?style=flat-square&logo=rust&logoColor=white)
![Windows 11](https://img.shields.io/badge/platform-Windows%2011-3b8eea?style=flat-square)
![macOS](https://img.shields.io/badge/platform-macOS-333333?style=flat-square&logo=apple)
![No telemetry](https://img.shields.io/badge/telemetry-none-58c98b?style=flat-square)

[**Download for Windows**](https://github.com/alexandermburke/STORECode/releases/download/latest/STORE-Code-windows-x64.zip) · [**Download macOS preview**](https://github.com/alexandermburke/STORECode/releases/tag/macos-latest)

[Features](#features) · [Get started](#get-started) · [CLI setup](#set-up-claude-code-and-codex) · [iPhone](#iphone-control-for-windows-and-macos) · [Performance](#performance) · [Compare](#how-it-compares) · [FAQ](#faq) · [Shortcuts](#shortcuts) · [Privacy](#privacy)

</div>

<picture>
  <source media="(prefers-reduced-motion: no-preference)" type="image/avif" srcset=".github/images/orchestrate.avif">
  <img src=".github/images/stills/orchestrate.webp" alt="Starting a team of four agents, then watching their progress in Orchestrate until one has a question" width="100%">
</picture>

**Already use Claude Code or Codex in your terminal?** Open a Git project in
STORE Code on Windows or macOS and choose **New → Claude** or **New → Codex**.
If the CLI already works in that project, skip setup. STORE Code uses your
existing sign-in, preferences, project instructions and MCP servers.
When you [sign in with your Claude or ChatGPT subscription](#do-i-need-an-api-key),
agent sessions count toward that plan’s usage limits.

**Every agent gets an interactive terminal tab.** STORE Code runs your
installed CLIs directly, so you can use their built-in features while the
team works.

- **Claude Code** can use [Code Mode](https://code.claude.com/docs/en/code-mode)
  to run several tool calls in one step, like finding a function, editing it
  and running its tests. This experimental feature is opt-in and requires a
  supported model and CLI version.
- **Codex** lets you adjust reasoning effort with `/model`. Run
  [`/review`](https://developers.openai.com/codex/cli/slash-commands/) to check
  the team’s uncommitted changes for bugs, then `/diff` to inspect the edits.

**Review changes from any app.** Keep coding in Claude Code, Codex, VS Code
or another editor. Open the same project folder in STORE Code and saved
edits automatically appear in **Review**. **Focus** highlights the design
decisions it finds, even if you started the agent elsewhere.

---

## Features

### Reviewing changes

STORE Code watches files on disk. If you use Git worktrees, open the worktree
the agent is editing. When a reviewed file changes again, it returns to the
queue.

Import-only changes stay in **Continuous**, even with every Focus topic
selected. If an agent explains a change with `review_note`, Focus shows the
note above that change. Editing the file invalidates the note.

**Focus** looks for design decisions in changed lines, such as a database
migration, an access rule, a service contract or deployment configuration.
It selects up to three files from the full diff, one decision per file. Marking
a file reviewed shrinks that list. Routine edits can leave Focus empty.
**Continuous** shows the full diff. On iPhone, use **Pending** for the rest
of the queue and **All changes** to revisit reviewed files.

<picture>
  <source media="(prefers-reduced-motion: no-preference)" type="image/avif" srcset=".github/images/focus.avif">
  <img src=".github/images/stills/focus.webp" alt="Reviewing a checkout transaction in Focus, marking the file reviewed and scrolling through the remaining changes in Continuous" width="100%">
</picture>

---

### Running several agents

Open **Models** in the terminal toolbar to choose a model, effort and speed
separately for Codex and Claude. On iPhone, tap the sliders in **Terminal** or
**Agents**. Your choices apply across projects on that computer to new tabs,
restarted tabs and new teams. Running sessions keep their settings.

Choose **CLI default** to inherit a setting. The installed CLIs supply the
choices for each model. Faster modes can use more of your plan or cost extra.

Give a lead agent a goal and up to four workers. They can be Codex, Claude or a
mix. Teams work in parallel by default. While the lead assigns files, each
worker can start a separate read-only check. The lead handles shared files,
coordinates follow-ups and integrates the results. It can read reports from
its own workers and is asked to explain assignments, progress and blockers
in plain language.

The **Orchestrate** page shows who is stuck, who is done and which checks
failed. It also flags files that two agents are both editing. If an agent has a
question, you can answer it there.

<picture>
  <source media="(prefers-reduced-motion: no-preference)" type="image/avif" srcset=".github/images/question.avif">
  <img src=".github/images/stills/question.webp" alt="Answering an agent that asks how two discounts should combine, then the team finishing" width="100%">
</picture>

---

### Editing

You can fix things yourself without switching apps. Files save automatically. If
an agent changes a file while you are typing in it, you choose which version to
keep.

<picture>
  <source media="(prefers-reduced-motion: no-preference)" type="image/avif" srcset=".github/images/editor.avif">
  <img src=".github/images/stills/editor.webp" alt="Capping a discount at 25% in the editor and requesting a regression test in a line comment" width="100%">
</picture>

---

### Markdown

`AGENTS.md`, `CLAUDE.md`, plans and other Markdown files open as formatted pages
instead of source. Click **Edit** to change them. They stay out of the review
queue, and **All changes** still shows their diffs.

<picture>
  <source media="(prefers-reduced-motion: no-preference)" type="image/avif" srcset=".github/images/markdown.avif">
  <img src=".github/images/stills/markdown.webp" alt="Opening AGENTS.md from the folder tree and switching a pricing plan between its formatted page and Markdown source" width="100%">
</picture>

---

### Also included

- Shell, Codex and Claude terminals, with separate tabs per project.
- Live updates for staged, unstaged and untracked files.
- Syntax colors for Rust, TypeScript, JavaScript, Python, Java, Kotlin, Go, C, C++, C#, SQL, HTML, CSS and more.
- Comments on changed lines that you send to an agent in one go.
- Several projects open at once.

The Mac walkthroughs use a demo project and scripted agents.

---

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
running. To repeat the test, build the release app and run
[Compare-Editors.ps1](scripts/Compare-Editors.ps1).

---

## Get started

### Set up Claude Code and Codex

Install either CLI or both on the computer that runs STORE Code. Skip any
tool you already use. Run the command for your operating system.

| CLI | macOS Terminal with [Homebrew](https://brew.sh/) | Windows PowerShell with [WinGet](https://learn.microsoft.com/windows/package-manager/winget/) |
|---|---|---|
| [Claude Code](https://code.claude.com/docs/en/quickstart) | `brew install --cask claude-code` | `winget install --id Anthropic.ClaudeCode -e` |
| [Codex](https://github.com/openai/codex#installing-and-running-codex-cli) | `brew install --cask codex` | `winget install --id OpenAI.Codex -e` |

Open a fresh terminal and sign in with the account that holds your plan.

- For **Claude Code**, run `claude auth login` and complete the
  [Claude sign-in](https://code.claude.com/docs/en/cli-reference) in your browser.
- For **Codex**, run `codex login` and
  [sign in with ChatGPT](https://developers.openai.com/codex/auth/) in your browser.

Restart STORE Code, open your Git project, then choose **New → Claude** or
**New → Codex** in the terminal panel. The paired iPhone uses those same
desktop sessions.

To enable **Code Mode** for new Claude Code sessions, add
`"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE": "1"` to the `env` object in your user
settings (`~/.claude/settings.json`). This also affects sessions outside
STORE Code. Open a new Claude tab, follow the confirmation prompt and look
for **Code Mode (experimental) is on**.

---

### iPhone control for Windows and macOS

Review a diff, browse project files and check an agent’s terminal from
your iPhone. Git, terminals and agent CLIs run on the paired computer.

<picture>
  <source media="(prefers-reduced-motion: no-preference)" type="image/avif" srcset=".github/images/iphone-walkthrough.avif">
  <img src=".github/images/stills/iphone-walkthrough.webp" alt="Review a checkout diff, open the pricing plan in Files, then follow an agent’s progress and check its terminal on iPhone" width="100%">
</picture>

The native SwiftUI app requires iOS 17 or later. Use the same revision for
the desktop and iPhone apps. You can also open and edit UTF-8 text and
Markdown directly from Files on your phone.

1. Build the desktop from this checkout. On Windows use
   `cargo build --locked --release -p store_code` and open
   `target/release/store-code.exe`. On Mac use `./scripts/Build-macOS.sh`
   and open `target/macos/STORE Code.app`. The `ios` workflow also produces
   a Windows x64 companion ZIP with a SHA-256 checksum.
2. Open [ios/STORECode.xcodeproj](ios/STORECode.xcodeproj) in Xcode with
   iOS support. Select your Apple account and signing team, give the app a
   unique bundle ID if needed, and choose your paired iPhone. Enable Developer
   Mode on the phone if prompted. Click Run. See
   [Apple’s device setup guide](https://developer.apple.com/documentation/xcode/running-your-app-on-simulated-or-physical-devices).
   Alternatively, after Xcode pairing and account setup, run
   `TEAM_ID=yourTeam DEVICE_ID=yourUDID ./scripts/Install-iPhone.sh`.
   Set `BUNDLE_ID` to override the default. The script requests development
   provisioning and installs directly on that device.
3. Connect your computer and phone to the same trusted private network.
   Ethernet works too. In desktop **Settings → Pair iPhone**, approve access
   and select the network shared with the phone if prompted. Allow local
   network traffic on that private network only.
4. On the phone, tap **Scan QR code**, grant camera access, and scan the
   desktop code. Confirm the displayed address. You can also select **Copy
   code** on the desktop and **Enter code manually** on the iPhone. Each
   code works once and expires after three minutes.

**Keep the QR code private.** A paired phone can edit open projects and run
commands with your desktop account’s privileges. The phone pins the desktop
certificate for TLS 1.3 and stores a separate reconnect key per computer in
its device-only Keychain. The desktop stores the pairing encrypted under the
current user via Windows DPAPI or a macOS Keychain-backed key. No cloud
relay is involved.

---

#### Remember and switch computers

- On the **Projects** tab, choose **Switch or add computer**. Select a saved
  computer or pair a new one. Use the menu next to a computer to rename or
  forget it. Switching keeps the other computer’s agents and terminals
  running. One phone controls one computer at a time.
- The phone reconnects to the selected computer after sleep or a Wi-Fi
  interruption. Edits, terminal input and messages are never replayed.
  Choose another computer from the reconnect screen if the first is offline.
- Quitting the desktop app closes its listener. After reopening, choose
  **Settings → Resume** to allow the remembered phone to reconnect. Access
  stays off until approved. A changed network address or unavailable port
  requires a fresh pairing. Choose **Stop and forget iPhone** on the desktop
  to revoke access, or **Forget** while sharing is off. A new pairing
  replaces the previous phone on that desktop.
- Pairings from earlier desktop versions used temporary certificates. Pair
  each updated desktop once to enable Resume across restarts.

On Windows and Mac, open **New** to start a shell, Codex or Claude. Drag an
image into a terminal, team goal, team message or agent reply. You can also
paste it or use the paperclip. Terminals insert quoted paths without pressing Enter. Team and agent
drafts show removable previews. STORE Code keeps temporary JPEGs outside
your project until you close the terminal or project.

On iPhone, terminal text wraps to the screen. The session menu offers three
text sizes. Drag images onto a message, goal or terminal input, or tap **+**
to attach up to three images from Photos, Files or the clipboard. The phone
sends resized JPEGs over the paired connection. The desktop adds quoted
temporary file paths to the prompt. The receiving tool needs access to
those files and image support. Shells insert paths first. Press Enter to
run the command. Use the keyboard button for special keys and the session
menu for **Paste without Enter**. Desktop sharing retains up to 64 images
across reconnects and releases the files when sharing stops.

---

#### Talk to the lead or the whole team

With a team running, open **Agents → Team chat** on iPhone. **Lead** is
selected by default. Tap **Ask for update** for a briefing or send a question
or change of plan. Choose **Team** to send the same message to every active
member, including the lead. The names below the picker show who will receive
it. You can attach images to either kind of message.

Replies appear in the conversation as the agents respond. The lead can
check worker reports, explain what’s done and flag decisions for you.
These are agent responses, so your normal provider usage limits apply.
Team chat opens at the newest reply. Scroll up to read earlier messages and
the original goal. On iPhone, tap **Latest** to follow replies again.

Tap an agent in **Agents** to read your conversation in order. The assignment
stays above the conversation. Tap the info button for the full report, checks,
files and team activity. When an agent shares an image from the computer,
tap its thumbnail to zoom or share it.

On iPhone, **Agents** shows the desktop’s progress, current work, goal and
latest update. The progress bar appears when agents report plan steps.
**End team** asks the team to save. Choose **Keep team** to resume work or
**Are you sure? End team** to close the team’s terminals once agents confirm.
**End without saving** can lose unfinished work. **Detach team** leaves
independently started terminals running.

On Windows and Mac, the status bar shows the five-hour and weekly account
limits that Claude and Codex report. On iPhone they appear in **Projects** and
**Agents**. The permissions button beside **Models** sets how much new agent
sessions may do before they ask.

The phone follows the selected computer’s active project. Switch between
open projects, review focused steps or full file diffs, send line comments,
mark versions, browse files, compare images, save text, start shells or teams,
read terminal screens and reply to agents. Changes use explicit Save with
a disk version check. A stale file requires reload. The computer retains
scrollback, complex terminal interactions, full syntax highlighting and
project folder selection.

The **iPhone simulator** GitHub workflow builds and launches a locally signed
simulator app and uploads it with a launch screenshot. Physical devices use
the local signing steps above. The checked-in Xcode project can be regenerated
with XcodeGen 2.46 using `xcodegen generate --spec ios/project.yml`.

---

### Windows download

1. Download [STORE-Code-windows-x64.zip](https://github.com/alexandermburke/STORECode/releases/download/latest/STORE-Code-windows-x64.zip).
2. Unzip it and run `store-code.exe`.

You need Windows 11 and [Git](https://git-scm.com/download/win). To run agents,
follow [CLI setup](#set-up-claude-code-and-codex). The app is not code signed
yet, so Windows may ask you to confirm the first launch. Each download has a
SHA-256 file on the [release page](https://github.com/alexandermburke/STORECode/releases/tag/latest).

Press `Ctrl+O` to open a project.

---

### macOS

Download the [macOS preview](https://github.com/alexandermburke/STORECode/releases/tag/macos-latest)
and extract the ZIP. The arm64 build runs on Apple Silicon. Each ZIP has a
SHA-256 checksum on the release page. The app uses an ad hoc signature and
has no Apple notarization, so macOS may block it. You can also build locally.

---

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
window controls and a login shell (zsh by default). For agent tabs, follow
[CLI setup](#set-up-claude-code-and-codex). The app searches the inherited
PATH plus `~/.local/bin`, `~/.cargo/bin` and the standard Homebrew locations.
For a custom CLI location, launch the executable from a shell with that PATH.

---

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

---

## Shortcuts

| Windows | macOS | Action |
|---|---|---|
| `/` | `/` | Focus the open team message or agent reply box |
| `F7` / `Shift+F7` | `F7` / `Shift+F7` | Next or previous change |
| `Ctrl+S` | `⌘S` | Save the open file |
| `Ctrl+O` | `⌘O` | Add a project |
| `Ctrl+B` | `⌘B` | Show or hide the sidebar |
| `Ctrl+J` | `⌘J` | Show or hide the terminal panel |
| Ctrl+Shift+grave | `⌘T` | New shell |

On Mac keyboards with media keys, hold Fn to send F7. In a Mac terminal,
`⌘C` copies a selection, `⇧⌘C` copies the screen, `⌘V` pastes and `Ctrl+C`
interrupts a command.

---

## How it compares

Each tool has its own focus, and STORE Code runs alongside any of them.

| Tool | What it is | Choose it when you want |
|---|---|---|
| **STORE Code** | A code editor built around review | To keep track of which agent changes you have read |
| [VS Code](https://code.visualstudio.com) | A general code editor with a large extension library | Extensions, debugging and support for almost any language |
| [Zed](https://github.com/zed-industries/zed) | "A high-performance, multiplayer code editor" | Fast everyday editing and live collaboration |
| [T3 Code](https://github.com/pingdotgg/t3code) | "The open-source control plane for coding agents" | To run many kinds of agents from a computer or phone |

The quotes are from each project's own page, as of December 2026.

---

## FAQ

### Can it replace VS Code?

For reading agent changes and making edits, yes. You can also run both side by
side and keep your VS Code extensions and debugger.

---

### Do I need an API key?

**STORE Code is free.** Sign in with an eligible
[Claude](https://code.claude.com/docs/en/costs) or
[ChatGPT](https://help.openai.com/en/articles/11369540-using-codex-with-your-chatgpt-plan)
plan to run agents without an API key. Each agent uses part of your plan’s
allowance. Providers can charge separately for API usage or extra credits.

---

### Do I need to reconnect my MCP servers?

If your Model Context Protocol (MCP) servers already work in the
[Claude Code](https://code.claude.com/docs/en/mcp) or
[Codex](https://developers.openai.com/codex/mcp/) CLI for this project,
you can keep using them without reinstalling them. STORE Code adds its own
`store_code` server for agent coordination at launch. Tools
configured only in another app may need CLI setup, and a server can still
ask you to sign in again.

---

### Does it run on Linux?

The desktop targets are Windows 11 and macOS.

---

## Privacy

- STORE Code sends no telemetry, analytics or crash reports. It needs no account.
- Agents talk to each other through a relay on your own computer.
- Windows protects reviewed versions with DPAPI. On macOS the app encrypts
  them with AES-256-GCM using a key stored in your default Keychain. The
  encrypted snapshots and a separate plain JSON file for project paths and
  settings live in `~/Library/Application Support/STORECode/`.
- Codex and Claude are separate programs. When you start one, it contacts its
  own provider under that provider's terms.

---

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

<a href="https://storestoragemanagement.com/">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/images/store-white.png">
  <img src=".github/images/store-black.png" width="160" alt="STORE Management website">
</picture>
</a>

© 2026 STORE Management LLC. STORE Code is licensed under the
[GNU General Public License, version 3 or later](LICENSE) (`GPL-3.0-or-later`).
Code in `vendor` keeps its own license. The license excludes the STORE name and logo.

Codex is a product of OpenAI and Claude is a product of Anthropic. VS Code, Zed
and T3 Code belong to their owners. STORE Code is not affiliated with any of them.

</div>
