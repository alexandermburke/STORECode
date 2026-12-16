//! Finder starts apps with a short system PATH. Supplement it for PTY children
//! only, keeping the caller's search order and passing agent arguments literally.
use std::{
    env,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

pub fn child_path(inherited: &OsStr, home: Option<&Path>) -> Result<OsString, env::JoinPathsError> {
    let mut paths: Vec<_> = env::split_paths(inherited)
        .filter(|p| p.is_absolute())
        .collect();
    let user = home
        .into_iter()
        .flat_map(|h| [h.join(".local/bin"), h.join(".cargo/bin")]);
    let system = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from);
    for dir in user.chain(system) {
        if !paths.contains(&dir) {
            paths.push(dir);
        }
    }
    env::join_paths(paths)
}

#[test]
fn finder_path_includes_cli_locations_without_searching_the_checkout() {
    let path = child_path(
        OsStr::new("/custom/bin:/usr/bin::.:/bin"),
        Some(Path::new("/Users/A B")),
    )
    .unwrap();
    let dirs: Vec<_> = env::split_paths(&path).collect();
    assert_eq!(dirs[0], Path::new("/custom/bin"));
    assert!(dirs.iter().all(|dir| dir.is_absolute()));
    for expected in [
        "/Users/A B/.local/bin",
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/bin",
    ] {
        assert_eq!(
            dirs.iter()
                .filter(|dir| dir.as_path() == Path::new(expected))
                .count(),
            1
        );
    }
}
