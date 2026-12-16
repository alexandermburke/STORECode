//! Exercise separate live terminals without launching the desktop UI.
#![cfg(any(windows, target_os = "macos"))]

use anyhow::{ensure, Result};
use std::time::{Duration, Instant};
use store_code_terminal::{Frame, GridSize, InteractiveTerminal, SpawnOptions, TerminalKey};

fn send_line(shell: &InteractiveTerminal, text: &str) -> Result<()> {
    shell.paste(text.to_owned())?;
    shell.key(TerminalKey {
        key: "enter".into(),
        ..Default::default()
    })
}

fn wait_for(shell: &InteractiveTerminal, expected: &str) -> Result<Frame> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut last = String::new();
    loop {
        if let Some(frame) = shell.try_frame() {
            ensure!(frame.error.is_none(), "Terminal error: {:?}", frame.error);
            last = frame.screen.text();
            ensure!(!frame.exited, "Shell exited before {expected}: {last:?}");
            if last.lines().any(|line| line.trim() == expected) {
                return Ok(frame);
            }
        }
        ensure!(Instant::now() < deadline, "Missing {expected} in {last:?}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn simultaneous_shells_keep_their_own_inputs_environment_and_grid() -> Result<()> {
    let cwd = std::env::current_dir()?;
    let spawn = |id: &str| {
        InteractiveTerminal::spawn_with_env(
            SpawnOptions {
                #[cfg(target_os = "macos")]
                command: vec!["/bin/sh".into()],
                #[cfg(windows)]
                command: vec!["cmd.exe".into(), "/D".into(), "/Q".into()],
                cwd: &cwd,
                size: GridSize { cols: 90, rows: 15 },
            },
            &[("STORE_CODE_SESSION_TEST".into(), id.into())],
        )
    };
    let first = spawn("first")?;
    let second = spawn("second")?;
    first.resize(GridSize { cols: 80, rows: 12 })?;
    let echo = if cfg!(windows) {
        "echo %STORE_CODE_SESSION_TEST%"
    } else {
        "echo $STORE_CODE_SESSION_TEST"
    };
    send_line(&first, &format!("{echo}-one"))?;
    send_line(&second, &format!("{echo}-two"))?;
    let a = wait_for(&first, "first-one")?;
    let b = wait_for(&second, "second-two")?;
    assert_eq!(a.screen.rows.len(), 12);
    assert_eq!(b.screen.rows.len(), 15);
    assert!(!a.screen.text().contains("second-two"));
    assert!(!b.screen.text().contains("first-one"));
    drop(first);
    send_line(&second, &format!("{echo}-alive"))?;
    wait_for(&second, "second-alive")?;
    Ok(())
}

#[test]
fn ctrl_c_interrupts_the_foreground_command_and_keeps_the_shell_usable() -> Result<()> {
    let cwd = std::env::current_dir()?;
    let shell = InteractiveTerminal::spawn(SpawnOptions {
        #[cfg(target_os = "macos")]
        command: vec![
            "/bin/sh".into(),
            "-c".into(),
            "PS1='ready> ' exec /bin/sh -i".into(),
        ],
        #[cfg(windows)]
        command: [
            "powershell.exe",
            "-NoLogo",
            "-NoProfile",
            "-NoExit",
            "-Command",
            "function prompt { 'ready> ' }",
        ]
        .map(str::to_owned)
        .into(),
        cwd: &cwd,
        size: GridSize {
            cols: 120,
            rows: 14,
        },
    })?;
    wait_for(&shell, "ready>")?;
    send_line(
        &shell,
        if cfg!(windows) {
            "Write-Output ('run' + 'ning'); Start-Sleep -Seconds 45; Write-Output ('fin' + 'ished')"
        } else {
            "/bin/sh -c 'echo running; sleep 45 && echo finished'"
        },
    )?;
    wait_for(&shell, "running")?;
    shell.key(TerminalKey {
        key: "c".into(),
        control: true,
        ..Default::default()
    })?;
    wait_for(&shell, "ready>")?;
    send_line(
        &shell,
        if cfg!(windows) {
            "Write-Output ('re' + 'covered')"
        } else {
            "echo recovered"
        },
    )?;
    let frame = wait_for(&shell, "recovered")?;
    assert!(!frame
        .screen
        .text()
        .lines()
        .any(|line| line.trim() == "finished"));
    Ok(())
}

#[test]
fn exited_frame_keeps_final_output_without_more_input() -> Result<()> {
    let cwd = std::env::current_dir()?;
    let shell = InteractiveTerminal::spawn(SpawnOptions {
        #[cfg(target_os = "macos")]
        command: vec![
            "/bin/sh".into(),
            "-c".into(),
            "echo terminal-complete".into(),
        ],
        #[cfg(windows)]
        command: ["cmd.exe", "/D", "/C", "echo terminal-complete"]
            .map(str::to_owned)
            .into(),
        cwd: &cwd,
        size: GridSize { cols: 80, rows: 10 },
    })?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(frame) = shell.try_frame() {
            assert_eq!(frame.error, None);
            if frame.exited {
                assert!(frame.screen.text().contains("terminal-complete"));
                return Ok(());
            }
        }
        ensure!(
            Instant::now() < deadline,
            "No exit notification after command finished"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}
