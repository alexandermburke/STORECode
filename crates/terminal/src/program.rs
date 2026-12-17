//! Use the same lookup for tabs and background requests.
//! On Windows, npm adds a Unix script and `.cmd` and `.ps1` shims.
//! Launch the executable directly to avoid the Unix script and `cmd.exe` quoting.
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Add common CLI folders to Finder's short PATH on macOS.
pub fn search_path(inherited: &OsStr) -> OsString {
    #[cfg(target_os = "macos")]
    if let Ok(path) = crate::macos::child_path(inherited, std::env::home_dir().as_deref()) {
        return path;
    }
    inherited.to_owned()
}

/// Installed tool and its launch PATH.
pub struct Tool {
    pub program: PathBuf,
    pub path: OsString,
}

/// Use the terminal's tool lookup.
pub fn tool(name: &str) -> Option<Tool> {
    let path = search_path(&std::env::var_os("PATH").unwrap_or_default());
    let program = if cfg!(windows) {
        find(name, &path)?
    } else {
        std::env::split_paths(&path)
            .map(|folder| folder.join(name))
            .find(|file| file.is_file())?
    };
    Some(Tool { program, path })
}

/// Use the first Windows executable on `path` for a bare command.
/// Return `None` for the default lookup.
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

/// Resolve the executable behind an npm `.cmd` shim. Skip Node scripts.
fn shim_target(folder: &Path, shim: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(shim).ok()?;
    let command = text.lines().rev().find(|line| line.contains("%*"))?;
    let quoted = command.trim().strip_prefix('"')?.split('"').next()?;
    let relative = quoted.strip_prefix("%dp0%")?.trim_start_matches('\\');
    // npm writes Windows separators even when the shim is read on macOS.
    let exe = folder.join(relative.replace('\\', std::path::MAIN_SEPARATOR_STR));
    let runs = exe
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    (runs && exe.is_file()).then_some(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_come_from_the_terminal_search_path() {
        let found = tool("git").unwrap();
        assert!(found.program.is_file());
        let folder = found.program.parent().unwrap();
        assert!(std::env::split_paths(&found.path).any(|dir| dir == folder));
        assert!(tool("store-code-missing-tool").is_none());
    }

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

        // Use the native install if it comes first on PATH.
        std::fs::write(native.join("tool.exe"), "").unwrap();
        let path = std::env::join_paths([&native, &npm]).unwrap();
        assert_eq!(find("tool", &path), Some(native.join("tool.exe")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
