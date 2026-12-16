//! Exercise committed text and the separate Enter key against a local PTY.
//! The fixture reads literal lines, so the response never runs as shell code.
#![cfg(any(windows, target_os = "macos"))]

use anyhow::Result;
use std::time::{Duration, Instant};
use store_code_terminal::{GridSize, InteractiveTerminal, SpawnOptions, TerminalKey};

fn wait_for(terminal: &InteractiveTerminal, marker: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut screen = String::new();
    loop {
        if let Some(frame) = terminal.try_frame() {
            assert_eq!(frame.error, None);
            screen = frame.screen.text();
            if screen.lines().any(|line| line.trim() == marker) {
                return screen;
            }
            assert!(!frame.exited, "Prompt exited before {marker}: {screen:?}");
        }
        assert!(
            Instant::now() < deadline,
            "Waiting for {marker}: {screen:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn typed_reply_replaces_suggestion_and_is_submitted_once() -> Result<()> {
    let cwd = std::env::current_dir()?;
    let terminal = InteractiveTerminal::spawn(SpawnOptions {
        cwd: &cwd,
        #[cfg(target_os = "macos")]
        command: [
            "/bin/sh",
            "-c",
            r#"echo 'Suggested reply: Accept'
               IFS= read -r reply
               echo "Reply<${reply:-Accept}>"
               IFS= read -r next
               echo "Next<$next>"
               echo Complete"#,
        ]
        .map(String::from)
        .into(),
        #[cfg(windows)]
        command: [
            "powershell.exe",
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"[Console]::WriteLine('Suggested reply: Accept')
               $reply = [Console]::ReadLine()
               if (!$reply) { $reply = 'Accept' }
               [Console]::WriteLine('Reply<' + $reply + '>')
               $next = [Console]::ReadLine()
               [Console]::WriteLine('Next<' + $next + '>')
               [Console]::WriteLine('Complete')"#,
        ]
        .map(String::from)
        .into(),
        size: GridSize { cols: 96, rows: 14 },
    })?;
    wait_for(&terminal, "Suggested reply: Accept");

    // Combine single-character commits with a multi-character text commit.
    // A second line detects a second submission or an extra Enter.
    for chunks in [
        &["N", "o", ", ", "Review PR #42", " first!", "  OK?"][..],
        &["END"],
    ] {
        for text in chunks {
            terminal.key(TerminalKey {
                text: Some((*text).to_owned()),
                ..Default::default()
            })?;
        }
        terminal.key(TerminalKey {
            key: "enter".into(),
            ..Default::default()
        })?;
    }
    let screen = wait_for(&terminal, "Complete");
    let replies: Vec<_> = screen
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("Reply<") || line.starts_with("Next<"))
        .collect();
    assert_eq!(
        replies,
        ["Reply<No, Review PR #42 first!  OK?>", "Next<END>"]
    );
    Ok(())
}
