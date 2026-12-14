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

use gpui::{App, Bounds, KeyBinding, Menu, MenuItem, WindowBounds, WindowOptions, prelude::*, px, size};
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
            KeyBinding::new(modk!("t"), workspace::NewTab, None),
            KeyBinding::new(modk!("w"), workspace::CloseTab, None),
            KeyBinding::new("ctrl-tab", workspace::NextTab, None),
            KeyBinding::new("ctrl-shift-tab", workspace::PrevTab, None),
        ]);

        // Closing the last window quits, so clicking the app icon again always starts a fresh one.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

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
                    MenuItem::action("Open Repository…", app::OpenRepo),
                    MenuItem::action("Clone Repository…", app::CloneRepo),
                    MenuItem::action("Clone from My Account…", app::BrowseRepos),
                    MenuItem::action("New Tab", workspace::NewTab),
                    MenuItem::action("Close Tab", workspace::CloseTab),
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

        let bounds = Bounds::centered(None, size(px(1440.), px(860.)), cx);
        let initial = if args.is_empty() { workspace::load_session() } else { args.clone() };
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some("braid".into()),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| workspace::Workspace::new(window, cx, initial)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
