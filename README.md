# STORE Code

A fast, VS Code-style desktop app for reviewing code written by AI agents (Claude Code,
Codex), with real integrated terminals. Built in Rust on GPUI (Zed's UI framework).
Internal STORE Management tool.

## Run it

```powershell
cargo run -- C:\path\to\some\repo
```

With no path it opens the current folder. F5 refreshes the changed-file list.

## Requirements (Windows 11)

- Rust stable (`winget install Rustlang.Rustup`)
- Visual Studio 2022 Build Tools with the C++ workload and Windows 11 SDK
- Git

## Layout

See `docs/ARCHITECTURE.md`. Work plan in `docs/ROADMAP.md`. Agent rules in `CLAUDE.md` / `AGENTS.md`.

## Status

Phase 0 shell: layout, changed-files list, unified diff vs HEAD, read-only terminal.
