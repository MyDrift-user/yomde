//! `yomde --install`: puts YOMDE in the right-click menus of the Linux file managers that have a
//! hook for it (Dolphin, Nautilus, Nemo) and in "Open with" everywhere else.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

const ICON: &[u8] = include_bytes!("../assets/icon-256.png");

fn data_home() -> io::Result<PathBuf> {
    if let Some(d) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
        return Ok(d.into());
    }
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
    Ok(PathBuf::from(home).join(".local/share"))
}

fn bin() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
    Ok(PathBuf::from(home).join(".local/bin/yomde"))
}

/// Every file `--install` writes, with its content and whether it must be executable.
fn files() -> io::Result<Vec<(PathBuf, Vec<u8>, bool)>> {
    let d = data_home()?;
    let exe = bin()?;
    let exe = exe.display();
    Ok(vec![
        (
            d.join("applications/yomde.desktop"),
            format!(
                "[Desktop Entry]\nType=Application\nName=YOMDE\nGenericName=Metadata editor\nComment=Edit every kind of metadata of a file\n\
                 Exec=\"{exe}\" %F\nIcon=yomde\nTerminal=false\nCategories=Utility;\nMimeType=application/octet-stream;\n"
            )
            .into_bytes(),
            false,
        ),
        (
            d.join("kio/servicemenus/yomde.desktop"),
            format!(
                "[Desktop Entry]\nType=Service\nMimeType=all/allfiles;\nActions=yomde;\nX-KDE-Priority=TopLevel\n\n\
                 [Desktop Action yomde]\nName=Edit metadata\nIcon=yomde\nExec=\"{exe}\" %F\n"
            )
            .into_bytes(),
            true,
        ),
        (
            d.join("nautilus/scripts/Edit metadata"),
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$NAUTILUS_SCRIPT_SELECTED_FILE_PATHS\" | while IFS= read -r f; do\n  [ -n \"$f\" ] && \"{exe}\" \"$f\" &\ndone\n"
            )
            .into_bytes(),
            true,
        ),
        (
            d.join("nemo/actions/yomde.nemo_action"),
            format!("[Nemo Action]\nName=Edit metadata\nIcon-Name=yomde\nExec=\"{exe}\" %F\nSelection=notnone\nExtensions=nodirs;\n").into_bytes(),
            false,
        ),
        (d.join("icons/hicolor/256x256/apps/yomde.png"), ICON.to_vec(), false),
    ])
}

pub fn install() -> io::Result<()> {
    let target = bin()?;
    let me = std::env::current_exe()?;
    fs::create_dir_all(target.parent().unwrap())?;
    if me != target {
        // Copy beside, then rename: replacing a running binary in place fails with ETXTBSY.
        let tmp = target.with_extension("new");
        fs::copy(&me, &tmp)?;
        fs::rename(&tmp, &target)?;
    }
    for (path, content, exec) in files()? {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, content)?;
        if exec {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
        println!("{}", path.display());
    }
    println!("{}", target.display());
    Ok(())
}

pub fn uninstall() -> io::Result<()> {
    for (path, _, _) in files()?.into_iter().chain([(bin()?, vec![], false)]) {
        match fs::remove_file(&path) {
            Ok(()) => println!("removed {}", path.display()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
