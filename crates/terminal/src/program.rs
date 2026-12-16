//! Find the program to start on Windows. npm puts three files per command on
//! PATH: a Unix script with no extension, a `.cmd` shim and a `.ps1` shim.
//! The PTY library picks the script, which Windows cannot run. Start the real
//! executable instead, so arguments never pass through `cmd.exe` quoting.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The executable for a bare command name, or `None` to keep the default
/// lookup. Folders earlier on `path` win.
pub fn find(name: &str, path: &OsStr) -> Option<PathBuf> {
    if name.contains(['/', '\\', ':', '.']) {
        return None;
    }
    std::env::split_paths(path).find_map(|folder| {
        let exe = folder.join(format!("{name}.exe"));
        if exe.is_file() {
            return Some(exe);
        }
        shim_target(&folder, &folder.join(format!("{name}.cmd")))
    })
}

/// The executable an npm `.cmd` shim starts. Shims that run a script through
/// Node return `None`.
fn shim_target(folder: &Path, shim: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(shim).ok()?;
    let command = text.lines().rev().find(|line| line.contains("%*"))?;
    let quoted = command.trim().strip_prefix('"')?.split('"').next()?;
    let relative = quoted.strip_prefix("%dp0%")?.trim_start_matches('\\');
    let exe = folder.join(relative);
    let runs = exe
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    (runs && exe.is_file()).then_some(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn npm_shims_resolve_to_the_executable_they_start() {
        let root = std::env::temp_dir().join(format!("store-code-shim-{}", std::process::id()));
        let (npm, native) = (root.join("npm"), root.join("native"));
        let package = npm.join("node_modules").join("tool");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::create_dir_all(&native).unwrap();
        std::fs::write(package.join("tool.exe"), "").unwrap();
        std::fs::write(npm.join("tool"), "#!/bin/sh\n").unwrap();
        let shim = "@ECHO off\r\n\"%dp0%\\node_modules\\tool\\tool.exe\"   %*\r\n";
        std::fs::write(npm.join("tool.cmd"), shim).unwrap();
        std::fs::write(npm.join("script"), "#!/bin/sh\n").unwrap();
        let node = "\"%_prog%\"  \"%dp0%\\node_modules\\script\\cli.js\" %*\r\n";
        std::fs::write(npm.join("script.cmd"), node).unwrap();

        let path = std::env::join_paths([&npm, &native]).unwrap();
        let target = find("tool", &path).unwrap();
        assert!(
            target.is_file() && target.ends_with("tool.exe"),
            "{target:?}"
        );
        assert_eq!(find("script", &path), None);
        assert_eq!(find("missing", &path), None);
        assert_eq!(find("tool.exe", &path), None);

        // A native install earlier on PATH wins over the npm one.
        std::fs::write(native.join("tool.exe"), "").unwrap();
        let path = std::env::join_paths([&native, &npm]).unwrap();
        assert_eq!(find("tool", &path), Some(native.join("tool.exe")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
