//! Behaviour that depends on how slate was launched: from a terminal, or as `Slate.app` from
//! Finder / the Dock / Spotlight (where the working directory is `/` and PATH is minimal).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::Duration;

/// The enclosing `Slate.app` when running from a macOS bundle.
pub fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let ok = macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && app.extension()? == "app";
    ok.then(|| app.to_path_buf())
}

/// GUI apps on macOS inherit launchd's PATH (`/usr/bin:/bin:/usr/sbin:/sbin`), so Homebrew's
/// `rg`/`git` and anything else the user set up in their shell profile would be missing. Ask the
/// user's login shell for its PATH once at startup, like VS Code does. Gives up after 3 s.
pub fn import_login_path() {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let out = Command::new(&shell)
            .args(["-l", "-i", "-c", "printf '\\n__SLATE_PATH__%s\\n' \"$PATH\""])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        let _ = tx.send(out);
    });
    let Ok(Ok(out)) = rx.recv_timeout(Duration::from_secs(3)) else { return };
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(path) = text.lines().find_map(|l| l.strip_prefix("__SLATE_PATH__")) else { return };
    if !path.trim().is_empty() {
        // SAFETY: called from main() before any other thread that reads the environment exists
        // (the probe thread above has finished or is only waiting on its child).
        unsafe { std::env::set_var("PATH", path.trim()) };
    }
}

fn recent_file() -> PathBuf {
    crate::app::config_dir().join("recent-workspaces.json")
}

/// Workspaces opened before, most recent first; folders that no longer exist are dropped.
pub fn recent_workspaces() -> Vec<PathBuf> {
    let list: Vec<PathBuf> = std::fs::read_to_string(recent_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    list.into_iter().filter(|p| p.is_dir()).collect()
}

pub fn push_recent_workspace(root: &Path) {
    let mut list = recent_workspaces();
    list.retain(|p| p != root);
    list.insert(0, root.to_path_buf());
    list.truncate(12);
    let f = recent_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, serde_json::to_string_pretty(&list).unwrap_or_default());
}

fn spawn_slate(args: &[&Path]) -> std::io::Result<()> {
    if let Some(app) = app_bundle() {
        // `open -n` registers the new instance with LaunchServices so it activates properly.
        let mut cmd = Command::new("open");
        cmd.arg("-n").arg("-a").arg(app).arg("--args");
        for a in args {
            cmd.arg(a);
        }
        cmd.spawn()?;
    } else {
        let mut cmd = Command::new(std::env::current_exe()?);
        for a in args {
            cmd.arg(a);
        }
        cmd.spawn()?;
    }
    Ok(())
}

/// Open `path` (a folder, or a file whose repo/folder becomes the workspace) in a new
/// slate window (a new process; one workspace per window).
pub fn open_window(path: &Path) -> std::io::Result<()> {
    spawn_slate(&[path])
}

/// Open a new empty (no-folder) slate window, where the user can choose a file or folder.
pub fn open_new_window() -> std::io::Result<()> {
    spawn_slate(&[Path::new("--no-folder")])
}

/// Symlink the bundle's `slate` launcher into a bin directory on PATH, so `slate .` works from a
/// terminal. Tries Homebrew's and /usr/local's bin (when writable), then ~/.local/bin.
pub fn install_cli() -> Result<PathBuf, String> {
    let app = app_bundle().ok_or("Run Slate.app (not the bare binary) to install the shell command.")?;
    let src = app.join("Contents/Resources/bin/slate");
    if !src.is_file() {
        return Err(format!("launcher missing: {}", src.display()));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let candidates = [PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"), home.join(".local/bin")];
    let mut last_err = String::new();
    for dir in candidates {
        let user_dir = dir.starts_with(&home);
        if !dir.is_dir() && !user_dir {
            continue;
        }
        if user_dir {
            let _ = std::fs::create_dir_all(&dir);
        }
        let dst = dir.join("slate");
        if dst.symlink_metadata().is_ok() {
            // only replace our own symlink, never someone else's `slate`
            match std::fs::read_link(&dst) {
                Ok(t) if t.ends_with("Contents/Resources/bin/slate") => {
                    let _ = std::fs::remove_file(&dst);
                }
                _ => {
                    last_err = format!("{} exists and isn't slate's launcher", dst.display());
                    continue;
                }
            }
        }
        #[cfg(unix)]
        match std::os::unix::fs::symlink(&src, &dst) {
            Ok(()) => return Ok(dst),
            Err(e) => last_err = format!("{}: {e}", dst.display()),
        }
    }
    Err(if last_err.is_empty() { "no writable bin directory found".into() } else { last_err })
}
