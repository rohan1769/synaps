//! Linux AppImage: put Synapse in the desktop's app menu.
//!
//! The .deb and .rpm (and the Windows and macOS installers) add Synapse to the app menu
//! themselves. An AppImage is a single file that adds nothing, so when Synapse runs as one it
//! offers, once, to write a menu entry and icons under `~/.local/share` (XDG data home). If the
//! AppImage is later moved, the next start points the entry at its new place.

use std::path::{Path, PathBuf};

use crate::dto::{CmdError, DesktopEntry};

const FILE_NAME: &str = "synapse.desktop";
/// Marks an entry this module wrote, so it is only ever rewritten or removed by us.
const MARKER: &str = "X-Synapse-AppImage=true";
const ICON_NAME: &str = "synapse-desktop";
const ICONS: [(&str, &[u8]); 4] = [
    ("32x32", include_bytes!("../icons/32x32.png")),
    ("64x64", include_bytes!("../icons/64x64.png")),
    ("128x128", include_bytes!("../icons/128x128.png")),
    ("512x512", include_bytes!("../icons/icon.png")),
];

/// The AppImage file Synapse is running from (its runtime sets `$APPIMAGE`), if any.
fn appimage() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let p = PathBuf::from(std::env::var_os("APPIMAGE")?);
    (p.is_absolute() && p.is_file()).then_some(p)
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
fn data_home() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|d| d.is_absolute()) {
        return Some(d);
    }
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share"))
}

fn entry_file(data: &Path) -> PathBuf {
    data.join("applications").join(FILE_NAME)
}

/// Quote a path for the `Exec` key (Desktop Entry spec: quoting rules, then string escapes).
fn exec_arg(path: &Path) -> String {
    let mut quoted = String::from("\"");
    for c in path.to_string_lossy().chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted.replace('\\', "\\\\").replace('%', "%%")
}

/// The menu entry for an AppImage at `appimage`.
pub fn render(appimage: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Synapse\n\
         GenericName=Second brain\n\
         Comment=A local-first, Markdown-first second brain\n\
         Exec={} %U\n\
         TryExec={}\n\
         Icon={ICON_NAME}\n\
         StartupWMClass=synapse-desktop\n\
         Categories=Office;\n\
         Keywords=notes;markdown;knowledge;wiki;\n\
         Terminal=false\n\
         {MARKER}\n",
        exec_arg(appimage),
        appimage.to_string_lossy().replace('\\', "\\\\"),
    )
}

pub fn status() -> DesktopEntry {
    let installed = data_home().is_some_and(|d| entry_file(&d).is_file());
    DesktopEntry { available: appimage().is_some(), installed }
}

pub fn install() -> Result<DesktopEntry, CmdError> {
    let app = appimage().ok_or_else(|| CmdError::new("unsupported", "Synapse isn't running as an AppImage"))?;
    let data = data_home().ok_or_else(|| CmdError::internal("cannot find your home folder"))?;
    write_entry(&data, &app).map_err(CmdError::internal)?;
    refresh_caches(&data);
    Ok(status())
}

fn write_entry(data: &Path, app: &Path) -> std::io::Result<()> {
    for (size, png) in ICONS {
        let dir = data.join("icons/hicolor").join(size).join("apps");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(format!("{ICON_NAME}.png")), png)?;
    }
    let file = entry_file(data);
    std::fs::create_dir_all(file.parent().expect("has a parent"))?;
    let tmp = file.with_extension("desktop.tmp");
    std::fs::write(&tmp, render(app))?;
    std::fs::rename(tmp, file)
}

/// Ask the desktop to notice the new entry now (it would anyway, a little later).
fn refresh_caches(data: &Path) {
    let run = |cmd: &str, args: &[&Path]| {
        let _ = std::process::Command::new(cmd)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    };
    run("update-desktop-database", &[&data.join("applications")]);
    run("gtk-update-icon-cache", &[&data.join("icons/hicolor")]);
    run("kbuildsycoca6", &[]);
}

/// At startup: if our entry exists but points at a different place (the AppImage was moved or
/// replaced under a new name), point it here.
pub fn refresh_on_start() {
    let (Some(app), Some(data)) = (appimage(), data_home()) else { return };
    let file = entry_file(&data);
    let Ok(current) = std::fs::read_to_string(&file) else { return };
    if current.contains(MARKER) && current != render(&app) {
        match write_entry(&data, &app) {
            Ok(()) => refresh_caches(&data),
            Err(e) => tracing::warn!("could not update the app menu entry: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_quotes_spaces_and_escapes_specials() {
        assert_eq!(exec_arg(Path::new("/home/me/Apps/Synapse.AppImage")), "\"/home/me/Apps/Synapse.AppImage\"");
        assert_eq!(exec_arg(Path::new("/home/me/My Apps/100%/a$b")), "\"/home/me/My Apps/100%%/a\\\\$b\"");
    }

    #[test]
    fn entry_names_the_appimage_and_is_marked() {
        let e = render(Path::new("/opt/Synapse.AppImage"));
        assert!(e.starts_with("[Desktop Entry]\n"));
        assert!(e.contains("Exec=\"/opt/Synapse.AppImage\" %U\n"));
        assert!(e.contains("TryExec=/opt/Synapse.AppImage\n"));
        assert!(e.contains("Icon=synapse-desktop\n"));
        assert!(e.contains(MARKER));
    }

    #[test]
    fn writes_entry_and_icons_under_the_data_home() {
        let data = tempfile::tempdir().unwrap();
        write_entry(data.path(), Path::new("/opt/Synapse.AppImage")).unwrap();
        let entry = std::fs::read_to_string(data.path().join("applications/synapse.desktop")).unwrap();
        assert!(entry.contains("/opt/Synapse.AppImage"));
        for size in ["32x32", "64x64", "128x128", "512x512"] {
            assert!(data.path().join(format!("icons/hicolor/{size}/apps/synapse-desktop.png")).is_file());
        }
    }
}
