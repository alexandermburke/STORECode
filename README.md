# STORE Code

STORE Code is STORE Management's Windows desktop app for reviewing local Git
changes as agents save them. It runs on Rust and GPUI. No agent login is required.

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
- **Review queue** lists priorities in Focus and files in Continuous. **All files** also lists
  reviewed files and unchanged tracked files. Select an unchanged file to
  preview its current text.
- File labels describe changes from the base. A **Modified** file stays
  **Modified** when you click **Mark file reviewed**. The symbol tracks review
  status separately (• pending, ✓ reviewed, ↻ changed again, ! unavailable).
  A reviewed edit that gets reverted stays visible as **Back to base** until
  you mark it reviewed again.

Review marks belong to each project and last only for this session. They never
edit, stage or commit files. `Ctrl+B` toggles the sidebar. `Ctrl+J` toggles the
project's read-only terminal panel.

[Architecture](docs/ARCHITECTURE.md) · [Roadmap](docs/ROADMAP.md) · [Agent instructions](AGENTS.md)
