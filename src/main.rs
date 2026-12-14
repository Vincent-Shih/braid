// Release builds on Windows are GUI apps: no console window behind the main window.
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

/// Builds a "primary-modifier + key" binding string at compile time: cmd on macOS, ctrl elsewhere.
#[cfg(target_os = "macos")]
macro_rules! modk {
    ($k:literal) => {
        concat!("cmd-", $k)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! modk {
    ($k:literal) => {
        concat!("ctrl-", $k)
    };
}

mod accounts;
mod app;
mod net;
mod updater;
mod conflict;
mod find;
mod git;
mod graph;
mod input;
mod theme;
mod picker;
mod remote;
mod scrollbar;
mod ui;
mod workspace;

use gpui::{App, KeyBinding, Menu, MenuItem};
use gpui_platform::application;

fn main() {
    // ssh re-runs this executable as its askpass helper when a password was entered in the app.
    if remote::run_as_askpass() {
        return;
    }
    // Every command-line argument is a repository to open in its own tab.
    let args: Vec<git::Loc> = std::env::args().skip(1).map(|a| git::Loc::parse(&a)).collect();
    application().run(move |cx: &mut App| {
        input::bind_keys(cx);
        app::init_actions(cx);
        cx.bind_keys([
            KeyBinding::new(modk!("n"), workspace::NewWindow, None),
            KeyBinding::new(modk!("shift-w"), workspace::CloseWindow, None),
            KeyBinding::new(modk!("t"), workspace::NewTab, None),
            KeyBinding::new(modk!("w"), workspace::CloseTab, None),
            KeyBinding::new("ctrl-tab", workspace::NextTab, None),
            KeyBinding::new("ctrl-shift-tab", workspace::PrevTab, None),
        ]);
        cx.on_action(|_: &workspace::NewWindow, cx| workspace::open_window(cx, Vec::new(), 0, false));

        // Closing the last window quits (keeping its session); closing one of several updates the session.
        cx.on_window_closed(|cx, _| workspace::on_window_closed(cx)).detach();

        cx.set_menus(vec![
            Menu {
                name: "Braid".into(),
                items: vec![
                    MenuItem::action("Check for Updates…", workspace::CheckForUpdates),
                    MenuItem::separator(),
                    MenuItem::action("Quit Braid", app::Quit),
                ],
                disabled: false,
            },
            Menu {
                name: "File".into(),
                items: vec![
                    MenuItem::action("New Window", workspace::NewWindow),
                    MenuItem::action("Open Repository…", app::OpenRepo),
                    MenuItem::action("Clone Repository…", app::CloneRepo),
                    MenuItem::action("Clone from My Account…", app::BrowseRepos),
                    MenuItem::action("New Tab", workspace::NewTab),
                    MenuItem::action("Close Tab", workspace::CloseTab),
                    MenuItem::action("Close Window", workspace::CloseWindow),
                    MenuItem::separator(),
                    MenuItem::action("Refresh", app::Refresh),
                    MenuItem::action("Toggle Sidebar", app::ToggleSidebar),
                    MenuItem::action("Toggle Details Panel", app::ToggleDetail),
                    MenuItem::action("Toggle Graph Order (Date / Topo)", app::ToggleGraphOrder),
                ],
                disabled: false,
            },
            Menu {
                name: "Edit".into(),
                items: vec![
                    MenuItem::action("Find…", app::Find),
                    MenuItem::action("Find Next", app::FindNext),
                    MenuItem::action("Find Previous", app::FindPrev),
                ],
                disabled: false,
            },
        ]);

        if !args.is_empty() {
            workspace::open_window(cx, args.clone(), 0, true);
        } else {
            let saved = workspace::load_sessions();
            if saved.is_empty() {
                workspace::open_window(cx, Vec::new(), 0, true);
            } else {
                for (i, w) in saved.into_iter().enumerate() {
                    workspace::open_window(cx, w.tabs, w.active, i == 0);
                }
            }
        }
    });
}
