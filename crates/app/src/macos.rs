//! Reuse workspace and text actions in native menus.
use super::*;
use gpui_kit::component::input;

actions!(store_code, [Hide, HideOthers, ShowAll, CopyScreen]);

pub fn init(cx: &mut App) {
    // Closing the only window should run the usual save and quit checks.
    cx.set_quit_mode(QuitMode::LastWindowClosed);
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-q", Quit, None),
        // Cmd+W closes the open file preview. Quit stays on Cmd+Q.
        KeyBinding::new("cmd-w", CloseSource, Some("!Terminal && !Input")),
        KeyBinding::new("cmd-o", AddProject, None),
        KeyBinding::new("cmd-s", SaveFile, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("cmd-j", ToggleTerminal, None),
        KeyBinding::new("cmd-t", NewShell, None),
        KeyBinding::new("cmd-c", input::Copy, Some("Terminal")),
        KeyBinding::new("cmd-shift-c", CopyScreen, Some("Terminal")),
        KeyBinding::new("cmd-v", input::Paste, Some("Terminal")),
        KeyBinding::new("cmd-enter", MarkReviewed, Some("!Terminal && !Input")),
        KeyBinding::new("ctrl-cmd-m", ToggleFocusMode, Some("!Terminal && !Input")),
        KeyBinding::new("cmd-[", CloseSource, Some("!Terminal && !Input")),
        KeyBinding::new("cmd-1", ActivateProject1, Some("!Terminal")),
        KeyBinding::new("cmd-2", ActivateProject2, Some("!Terminal")),
        KeyBinding::new("cmd-3", ActivateProject3, Some("!Terminal")),
        KeyBinding::new("cmd-4", ActivateProject4, Some("!Terminal")),
        KeyBinding::new("cmd-5", ActivateProject5, Some("!Terminal")),
        KeyBinding::new("cmd-6", ActivateProject6, Some("!Terminal")),
        KeyBinding::new("cmd-7", ActivateProject7, Some("!Terminal")),
        KeyBinding::new("cmd-8", ActivateProject8, Some("!Terminal")),
        KeyBinding::new("cmd-9", ActivateProject9, Some("!Terminal")),
    ]);
    cx.set_menus([
        Menu::new("STORE Code").items([
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide STORE Code", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit STORE Code", Quit),
        ]),
        Menu::new("iPhone").items([
            MenuItem::action("Pair iPhone…", phone::PairPhone),
            MenuItem::action("Resume iPhone Control", phone::ResumePhone),
            MenuItem::action("Stop and Forget iPhone", phone::StopPhone),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Project…", NewProject),
            MenuItem::action("Add Project…", AddProject),
            MenuItem::action("Save", SaveFile),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Sidebar", ToggleSidebar),
            MenuItem::action("Toggle Terminal", ToggleTerminal),
            MenuItem::action("New Shell", NewShell),
            MenuItem::separator(),
            MenuItem::action("Next Change", NextChange),
            MenuItem::action("Previous Change", PreviousChange),
            MenuItem::separator(),
            MenuItem::action("Toggle Focus and Continuous", ToggleFocusMode),
            MenuItem::action("Back to Review", CloseSource),
            MenuItem::action("Mark File Reviewed", MarkReviewed),
        ]),
    ]);
}

/// Handle the first Finder launch. Restore the session after that.
pub fn choose_projects(cx: &mut App, launch: impl FnOnce(Vec<PathBuf>, &mut App) + 'static) {
    cx.activate(true);
    let picker = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: true,
        prompt: Some("Open Project".into()),
    });
    cx.spawn(async move |cx| {
        let selection = picker.await;
        cx.update(move |cx| match selection {
            Ok(Ok(Some(paths))) if !paths.is_empty() => launch(paths, cx),
            Ok(Ok(_)) => cx.quit(),
            error => {
                eprintln!("Could not open the folder picker: {error:?}");
                cx.quit();
            }
        })
    })
    .detach();
}
