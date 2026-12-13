//! Embedded metadata (EXIF, XMP, IPTC, ID3, QuickTime, PDF, Office and the rest) through ExifTool.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

pub struct Tag {
    /// Group and name as ExifTool writes them, such as `IFD0:Artist`.
    pub key: String,
    pub value: String,
    pub editable: bool,
}

/// The tags of one file, and whether ExifTool can write that kind of file at all.
pub struct Embedded {
    pub tags: Vec<Tag>,
    pub writable: bool,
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

/// Every tag name ExifTool can write in some group; the fallback for groups it cannot list.
fn writable_names() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| {
        run(&["-listw"])
            .map(|(out, _)| out.split_whitespace().skip(2).map(str::to_owned).collect())
            .unwrap_or_default()
    })
}

/// The file extensions ExifTool can write, such as JPG and PDF (not MP3 or DOCX).
fn writable_types() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| {
        run(&["-listwf"])
            .map(|(out, _)| out.split_whitespace().skip(3).map(str::to_owned).collect())
            .unwrap_or_default()
    })
}

/// The group ExifTool lists writable tags for: one EXIF list covers all of its IFDs.
fn list_group(group: &str) -> &str {
    let ifd = group.starts_with("IFD") || group.starts_with("SubIFD");
    if ifd || matches!(group, "ExifIFD" | "GPS" | "InteropIFD" | "GlobParamIFD") { "EXIF" } else { group }
}

/// Writable tag names per group (`None`: ExifTool cannot list that group), fetched once per group
/// in one ExifTool run. A name alone is not enough: MP3 Title is not writable, XMP-dc Title is.
fn writable_in(groups: &HashSet<&str>) -> HashMap<String, Option<HashSet<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<HashSet<String>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let missing: Vec<String> = {
        let c = cache.lock().unwrap_or_else(|e| e.into_inner());
        let mut m: Vec<String> = groups.iter().map(|g| list_group(g).to_owned()).filter(|g| !c.contains_key(g)).collect();
        m.sort();
        m.dedup();
        m
    };
    if !missing.is_empty() {
        let queries: Vec<String> = missing.iter().map(|g| format!("-{g}:all")).collect();
        let mut args = vec![];
        for (i, q) in queries.iter().enumerate() {
            if i > 0 {
                args.push("-execute");
            }
            args.extend(["-listw", q.as_str()]);
        }
        let out = run(&args).map(|(o, _)| o).unwrap_or_default();
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        c.extend(parse_listw(&out));
        for g in missing {
            c.entry(g).or_insert(None);
        }
    }
    cache.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Reads "Writable XMP-dc tags:" sections followed by indented names.
fn parse_listw(out: &str) -> HashMap<String, Option<HashSet<String>>> {
    let mut found: HashMap<String, Option<HashSet<String>>> = HashMap::new();
    let mut current = None;
    for line in out.lines() {
        if let Some(g) = line.strip_prefix("Writable ").and_then(|l| l.strip_suffix(" tags:")) {
            found.insert(g.to_owned(), Some(HashSet::new()));
            current = Some(g.to_owned());
        } else if line.starts_with(' ') && !line.contains("[empty list]") {
            if let Some(Some(set)) = current.as_ref().and_then(|g| found.get_mut(g)) {
                set.extend(line.split_whitespace().map(str::to_owned));
            }
        } else {
            current = None;
        }
    }
    found
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn read(path: &Path) -> Result<Embedded, String> {
    let p = path_arg(path);
    let (json, types) = std::thread::scope(|s| {
        let types = s.spawn(writable_types);
        let json = run(&["-j", "-a", "-G1", "-s", "-sep", ", ", "-api", "largefilesupport=1", &p]);
        (json, types.join().unwrap_or_else(|_| writable_types()))
    });
    let (out, err) = json?;
    let parsed: serde_json::Value =
        serde_json::from_str(&out).map_err(|_| if err.trim().is_empty() { out.trim().to_owned() } else { err.trim().to_owned() })?;
    let Some(obj) = parsed.get(0).and_then(|v| v.as_object()) else { return Ok(Embedded { tags: vec![], writable: false }) };
    // Unknown type or no list: leave it to ExifTool, which says so on Save.
    let type_writable = match obj.get("File:FileTypeExtension").and_then(|v| v.as_str()) {
        Some(ext) if !types.is_empty() => types.contains(&ext.to_uppercase()),
        _ => true,
    };
    let groups: HashSet<&str> = obj.keys().filter_map(|k| k.split_once(':')).map(|(g, _)| g).collect();
    let by_group = writable_in(&groups);
    let tags = obj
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
            let in_group = match by_group.get(list_group(group)) {
                Some(Some(names)) => names.contains(name),
                _ => writable_names().contains(name),
            };
            let editable = type_writable && !binary && in_group && (group != "File" || name == "Comment");
            Some(Tag { key: key.clone(), value, editable })
        })
        .collect();
    Ok(Embedded { tags, writable: type_writable })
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
    fn listw_sections() {
        let out = "Can't list tags for specific IFD\nWritable ID3v2_4 tags:\n  [empty list]\nWritable XMP-dc tags:\n  Creator Title\n  Type\n";
        let m = parse_listw(out);
        assert_eq!(m["ID3v2_4"].as_ref().map(HashSet::len), Some(0));
        assert!(m["XMP-dc"].as_ref().unwrap().contains("Type"));
        assert_eq!(list_group("IFD0"), "EXIF");
        assert_eq!(list_group("XMP-dc"), "XMP-dc");
    }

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
        let e = read(&jpg).unwrap();
        assert!(e.writable);
        let tags = e.tags;
        let get = |k: &str| tags.iter().find(|t| t.key == k).map(|t| t.value.clone());
        assert_eq!(get("IFD0:Artist").as_deref(), Some("Ünïcode Artist"));
        assert_eq!(get("XMP-dc:Description").as_deref(), Some("line 1\n line 2 "));
        assert!(tags.iter().find(|t| t.key == "IFD0:Artist").unwrap().editable);
        write(&jpg, &[("IFD0:Artist".into(), None)], false).unwrap();
        assert_eq!(get_after(&jpg, "IFD0:Artist"), None);
        write(&jpg, &[], true).unwrap();
        assert_eq!(get_after(&jpg, "XMP-dc:Description"), None);
        assert!(write(&jpg, &[("IFD0:NoSuchTag".into(), Some("x".into()))], false).is_err());
        // ExifTool reads text files but cannot write them.
        let txt = dir.join("note.txt");
        std::fs::write(&txt, "hello").unwrap();
        let e = read(&txt).unwrap();
        assert!(!e.writable && e.tags.iter().all(|t| !t.editable));
    }

    fn get_after(p: &Path, k: &str) -> Option<String> {
        read(p).unwrap().tags.into_iter().find(|t| t.key == k).map(|t| t.value)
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
