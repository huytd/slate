//! slate — a small, fast code editor: jump to any symbol (ripgrep-backed, no LSP),
//! terminal splits, drag-and-drop panel layout, and a branch review mode.

mod app;
mod diff;
mod doc;
mod editor;
mod git;
mod icons;
mod input;
mod markdown;
mod palette;
mod panels;
#[cfg(test)]
mod perf;
mod platform;
mod review;
mod seti;
mod symbols;
mod syntax;
mod terminal;
mod theme;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

const USAGE: &str = "\
slate — code editor with symbol jump, terminals and branch review

USAGE:
    slate [PATH] [--base REF]

ARGS:
    PATH          folder to open, or a file (its git repo or folder becomes the workspace)

OPTIONS:
    --base REF    base ref for the Changes/review panel (default: master, then main, origin/…)
    --no-folder   open an empty window (choose a file or folder there)
    -h, --help    show this help";

fn workspace_for(p: &Path) -> PathBuf {
    let dir = if p.is_dir() { p.to_path_buf() } else { p.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")) };
    let top = std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(&dir)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    if p.is_dir() { dir } else { top.unwrap_or(dir) }
}

fn main() -> ExitCode {
    // GPUI reports failures (e.g. a window that could not open) via `log`; without a
    // logger they vanish. Errors print by default, `RUST_LOG=info` for more.
    env_logger::Builder::from_default_env().format_timestamp_millis().init();
    let bundle = platform::app_bundle();
    if bundle.is_some() {
        platform::import_login_path();
    }
    let mut path: Option<PathBuf> = None;
    let mut base: Option<String> = None;
    let mut no_folder_flag = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--no-folder" => no_folder_flag = true,
            "--base" => base = args.next(),
            s if s.starts_with("--base=") => base = Some(s[7..].to_string()),
            // process serial number LaunchServices passes on older macOS
            s if s.starts_with("-psn_") => {}
            s if s.starts_with('-') => {
                eprintln!("slate: unknown option {s}\n\n{USAGE}");
                return ExitCode::from(2);
            }
            s => path = Some(PathBuf::from(s)),
        }
    }
    if no_folder_flag && path.is_some() {
        eprintln!("slate: --no-folder cannot be combined with PATH\n\n{USAGE}");
        return ExitCode::from(2);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    // Launched from Finder / the Dock / Spotlight: no path and cwd is `/`. Reopen the last
    // workspace, or start folder-less (home dir, nothing indexed) with a welcome page.
    let launched_by_gui = path.is_none() && cwd == Path::new("/");
    let mut no_folder = no_folder_flag;
    let target = match path {
        Some(p) => if p.is_absolute() { p } else { cwd.join(p) },
        // Explicit empty window (File: New Window): don't reopen the last workspace.
        None if no_folder_flag => std::env::var_os("HOME").map(PathBuf::from).unwrap_or(cwd),
        None if launched_by_gui => match platform::recent_workspaces().into_iter().next() {
            Some(last) => last,
            None => {
                no_folder = true;
                std::env::var_os("HOME").map(PathBuf::from).unwrap_or(cwd)
            }
        },
        None => cwd,
    };
    let target = target.canonicalize().unwrap_or(target);
    let root = if no_folder { target.clone() } else { workspace_for(&target) };
    let open_file = target.is_file().then_some(target.clone());
    if !no_folder {
        platform::push_recent_workspace(&root);
    }
    let title = if no_folder {
        "No Folder Opened — slate".to_string()
    } else {
        let name = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| root.display().to_string());
        format!("{name} — slate")
    };

    let root_m = root.clone();
    let open_m = open_file.clone();
    let base_m = base.clone();
    let title_m = title.clone();
    let no_folder_m = no_folder;
    application().run(move |cx: &mut App| {
        icons::setup_fonts(cx);
        app::bind_keys(cx);
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1440.0), px(920.0)), cx);
        let open_file_c = open_m;
        let root_c = root_m;
        let base_c = base_m;
        #[allow(unused_mut)] // only mutated on non-macOS
        let mut window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(640.0), px(420.0))),
            app_id: Some("slate".into()),
            // Transparent titlebar: our own tab row sits under the macOS traffic lights
            // and we own dragging it (double-click zooms).
            app_owns_titlebar_drag: true,
            titlebar: Some(TitlebarOptions {
                title: Some(title_m.into()),
                appears_transparent: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        #[cfg(not(target_os = "macos"))]
        {
            window_options.window_decorations = Some(gpui::WindowDecorations::Client);
        }
        let view = cx
            .open_window(window_options, move |window, cx| {
                    let view = cx.new(|cx| app::AppView::new(root_c, open_file_c, base_c, no_folder_m, cx));
                    // veto close while unsaved changes exist (confirm dialog in the view)
                    let v = view.clone();
                    window.on_window_should_close(cx, move |_window, cx| {
                        v.update(cx, |app, cx| app.request_close_pub(_window, cx))
                    });
                    let _ = window;
                    view
                },
            )
            .detach_and_log_err(cx);
        let _ = view;
        cx.activate(true);
    });
    ExitCode::SUCCESS
}
