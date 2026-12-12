//! Embedded metadata (EXIF, XMP, IPTC, ID3, QuickTime, PDF, Office and the rest) through ExifTool.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

pub struct Tag {
    /// Group and name as ExifTool writes them, such as `IFD0:Artist`.
    pub key: String,
    pub value: String,
    pub editable: bool,
}

/// A change to one tag; `None` removes it.
pub type Change = (String, Option<String>);

fn exiftool() -> PathBuf {
    // Windows builds carry their own copy next to the exe.
    #[cfg(windows)]
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("exiftool").join("exiftool.exe")))
        .filter(|p| p.exists())
    {
        return p;
    }
    PathBuf::from("exiftool")
}

/// One argfile line. `#[CSTR]` lets values keep newlines and surrounding spaces.
fn arg_line(arg: &str) -> String {
    let mut s = String::from("#[CSTR]");
    for c in arg.chars() {
        match c {
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            _ => s.push(c),
        }
    }
    s
}

/// Runs ExifTool with the arguments in a UTF-8 argfile on stdin, so any file name works on Windows too.
fn run(args: &[&str]) -> Result<(String, String), String> {
    let mut cmd = Command::new(exiftool());
    cmd.args(["-charset", "filename=utf8", "-@", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("ExifTool could not be started: {e}"))?;
    let input: Vec<String> = args.iter().map(|a| arg_line(a)).collect();
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all((input.join("\n") + "\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if !out.status.success() && stdout.trim().is_empty() {
        return Err(if stderr.trim().is_empty() { "ExifTool failed".into() } else { stderr.trim().into() });
    }
    Ok((stdout, stderr))
}

fn writable() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| {
        run(&["-listw"])
            .map(|(out, _)| out.split_whitespace().skip(2).map(str::to_owned).collect())
            .unwrap_or_default()
    })
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn read(path: &Path) -> Result<Vec<Tag>, String> {
    let p = path_arg(path);
    let (json, tags) = std::thread::scope(|s| {
        let w = s.spawn(writable);
        let r = run(&["-j", "-a", "-G1", "-s", "-sep", ", ", "-api", "largefilesupport=1", &p]);
        let _ = w.join();
        (r, writable())
    });
    let (out, err) = json?;
    let parsed: serde_json::Value =
        serde_json::from_str(&out).map_err(|_| if err.trim().is_empty() { out.trim().to_owned() } else { err.trim().to_owned() })?;
    let Some(obj) = parsed.get(0).and_then(|v| v.as_object()) else { return Ok(vec![]) };
    Ok(obj
        .iter()
        .filter_map(|(key, v)| {
            let (group, name) = key.split_once(':')?;
            // Filled in from the file system or computed from other tags; the File tab covers the former.
            if matches!(group, "System" | "Composite" | "ExifTool") {
                return None;
            }
            let value = match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_owned).unwrap_or(x.to_string())).collect::<Vec<_>>().join(", "),
                other => other.to_string(),
            };
            let binary = value.starts_with("(Binary data ") || value.starts_with("base64:");
            // The File group describes the container; only the JPEG/GIF comment in it can be written.
            let editable = !binary && tags.contains(name) && (group != "File" || name == "Comment");
            Some(Tag { key: key.clone(), value, editable })
        })
        .collect())
}

/// Writes the changes in place, keeping the file's dates, attributes and streams.
pub fn write(path: &Path, changes: &[Change], strip_all: bool) -> Result<(), String> {
    let mut args: Vec<String> = ["-overwrite_original_in_place", "-P", "-sep", ", "].map(String::from).to_vec();
    if strip_all {
        args.push("-all=".into());
    }
    for (key, value) in changes {
        args.push(format!("-{key}={}", value.as_deref().unwrap_or("")));
    }
    args.push(path_arg(path));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (out, err) = run(&refs)?;
    let problems: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty() && !l.contains("[minor]")).collect();
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    if !out.contains("1 image files updated") && !out.contains("1 image files unchanged") {
        return Err(out.trim().to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argfile_lines_escape() {
        assert_eq!(arg_line("-Comment=a\nb\\c"), "#[CSTR]-Comment=a\\nb\\\\c");
        assert_eq!(arg_line(", "), "#[CSTR], ");
    }

    /// Needs exiftool on PATH; CI installs it.
    #[test]
    #[ignore]
    fn round_trip() {
        let dir = std::env::temp_dir().join("yomde-test");
        std::fs::create_dir_all(&dir).unwrap();
        // The smallest valid JPEG: SOI, a 1x1 frame and EOI is enough for ExifTool to write into.
        let jpg = dir.join("tiny é.jpg");
        std::fs::write(&jpg, TINY_JPEG).unwrap();
        write(&jpg, &[("IFD0:Artist".into(), Some("Ünïcode Artist".into())), ("XMP-dc:Description".into(), Some("line 1\n line 2 ".into()))], false).unwrap();
        let tags = read(&jpg).unwrap();
        let get = |k: &str| tags.iter().find(|t| t.key == k).map(|t| t.value.clone());
        assert_eq!(get("IFD0:Artist").as_deref(), Some("Ünïcode Artist"));
        assert_eq!(get("XMP-dc:Description").as_deref(), Some("line 1\n line 2 "));
        assert!(tags.iter().find(|t| t.key == "IFD0:Artist").unwrap().editable);
        write(&jpg, &[("IFD0:Artist".into(), None)], false).unwrap();
        assert_eq!(get_after(&jpg, "IFD0:Artist"), None);
        write(&jpg, &[], true).unwrap();
        assert_eq!(get_after(&jpg, "XMP-dc:Description"), None);
        assert!(write(&jpg, &[("IFD0:NoSuchTag".into(), Some("x".into()))], false).is_err());
    }

    fn get_after(p: &Path, k: &str) -> Option<String> {
        read(p).unwrap().into_iter().find(|t| t.key == k).map(|t| t.value)
    }

    const TINY_JPEG: &[u8] = &[
        0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06, 0x07, 0x06, 0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0A, 0x0C,
        0x14, 0x0D, 0x0C, 0x0B, 0x0B, 0x0C, 0x19, 0x12, 0x13, 0x0F, 0x14, 0x1D, 0x1A, 0x1F, 0x1E, 0x1D, 0x1A, 0x1C, 0x1C, 0x20, 0x24, 0x2E,
        0x27, 0x20, 0x22, 0x2C, 0x23, 0x1C, 0x1C, 0x28, 0x37, 0x29, 0x2C, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1F, 0x27, 0x39, 0x3D, 0x38, 0x32,
        0x3C, 0x2E, 0x33, 0x34, 0x32, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xFF, 0xC4, 0x00, 0x14,
        0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0xFF, 0xC4,
        0x00, 0x14, 0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xDA,
        0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0x2A, 0x9F, 0xFF, 0xD9,
    ];
}
