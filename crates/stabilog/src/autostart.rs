//! Starting the tray icon at sign-in: a desktop entry in the user's own
//! autostart folder (`~/.config/autostart`), the freedesktop.org way that
//! GNOME, KDE, MATE, Cinnamon and Xfce all follow. No system files change.

use std::path::PathBuf;

const FILE: &str = "stabilog.desktop";

fn autostart_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or("HOME isn't set.")?;
    Ok(base.join("autostart"))
}

pub fn path() -> Result<PathBuf, String> {
    Ok(autostart_dir()?.join(FILE))
}

pub fn is_on() -> bool {
    path().is_ok_and(|p| p.exists())
}

pub fn set(on: bool) -> Result<(), String> {
    let path = path()?;
    if !on {
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|e| format!("could not remove {}: {e}", path.display()))?;
        }
        println!("stabiLog won't start at sign-in.");
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy();
    if exe.contains(char::is_whitespace) {
        return Err(
            "stabilog's path has a space in it; move it somewhere without one first.".into(),
        );
    }
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=stabiLog\nComment=Reliability monitor: what changed, what broke, and since when\n\
         Exec={exe} tray\nIcon=stabilog\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    );
    std::fs::create_dir_all(path.parent().expect("a folder")).map_err(|e| e.to_string())?;
    std::fs::write(&path, entry).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    println!("stabiLog will start at sign-in ({}).", path.display());
    Ok(())
}
