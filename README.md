# STORE Code

STORE Code is a Windows workspace for running CLI agents and reviewing their
changes live. It runs on Rust and GPUI. Local review needs no provider account.

## Run commands and coordinate agents

Use **Shell** or Ctrl+Backtick to open PowerShell in the project.
**+ Codex** and **+ Claude** start the installed CLIs in their own tabs.
Tell an agent to list its peers and send a message. Ask the recipient to read
its inbox. The inbox icon opens the conversation. Each project has its own
relay. Messages never execute as terminal commands. See the
[command center](docs/COMMAND_CENTER.md) for tools and shortcuts.

Choose **Team** to give one goal to a lead and up to four workers. Start new
Codex or Claude sessions, or send roles to open agent tabs. The lead assigns
work, collects replies and checks the result. Each agent terminal requests
usage and context indicators from its provider when available.

## Open projects

On Windows 11, install Git, stable Rust (`winget install Rustlang.Rustup`) and
Visual Studio 2022 Build Tools with the C++ workload and Windows 11 SDK.
Run from the STORE Code repository.

```powershell
cargo run
cargo run -- C:\work\api "C:\work\web app"
cargo run -- --base HEAD~1 C:\work\api
```

With no paths, the app opens the current folder. Each project pins its starting
commit at launch. The default is `HEAD`. Use `--base <revision>` to choose a
revision for all command-line paths. Later commits leave that base in place.

Click **+ Add project** or press `Ctrl+O` to open the native folder picker.
Choose one or more existing Git checkouts with at least one commit. New projects
start at `HEAD`. Selecting an open checkout switches to it.

## Review changes

Saved edits refresh automatically across open projects. The review includes
pre-existing edits, staged and unstaged changes, and nonignored untracked files.

- **Focus** opens a shortlist of decisions, with replacements side by side.
  Agents can [nominate lines](docs/AGENT_REVIEW.md) with a question. Local
  rules also flag sensitive edits. Use **Show all steps** to see the rest.
  Markdown stays out of Focus unless an agent nominates a specific line.
  **Agent picks** and **Local checks** have separate counts and navigation.
  [Structured session import](docs/STRUCTURED_REVIEW.md) is optional.
  **Continuous** shows a unified diff across files. Use `F7` for the next
  change and `Shift+F7` for the previous one.
- **Since review** hides reviewed versions and compares later edits with the
  version you marked. **All changes** compares against the pinned commit.
- **Review queue** lists priorities in Focus and files in Continuous. **Folder** shows
  every tracked file in collapsible folders, like the VS Code explorer. Select an unchanged file to
  preview its current text.
- File labels describe changes from the base. A **Modified** file stays
  **Modified** when you click **Mark file reviewed**. The symbol tracks review
  status separately (• pending, ✓ reviewed, ↻ changed again, ! unavailable).
  A reviewed edit that gets reverted stays visible as **Back to base** until
  you mark it reviewed again.

Use **Review notes** to edit the goal and walkthrough and inspect [check results and
recorded edit events](docs/EVIDENCE.md). In Focus, choose **Context** or
**Source** to read surrounding code. Use **+** on working-copy lines to
collect feedback, then send the batch to a specific terminal.

Windows saves reviewed text locally with user-scoped encryption. Opening
`HEAD` again can resume the original base through later commits. Use an explicit
commit with `--base` for a separate comparison. Marks never edit, stage or commit
files. `Ctrl+B` toggles the sidebar. `Ctrl+J` toggles the terminal panel.

[Architecture](docs/ARCHITECTURE.md) · [Roadmap](docs/ROADMAP.md) · [Agent instructions](AGENTS.md)
