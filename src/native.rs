//! What the file system keeps about a file: dates, attributes or permissions, and
//! alternate data streams (Windows) or extended attributes (Linux).

use std::fs;
use std::io;
use std::path::Path;
use std::time::SystemTime;

/// Created, modified, accessed.
pub type Times = [Option<SystemTime>; 3];

/// Streams larger than this are listed but not loaded or edited.
pub const MAX_STREAM: u64 = 1 << 20;

pub struct Stream {
    pub name: String,
    pub size: u64,
    pub data: Option<Vec<u8>>,
}

pub fn times(m: &fs::Metadata) -> Times {
    [m.created().ok(), m.modified().ok(), m.accessed().ok()]
}

pub const CAN_SET_CREATED: bool = cfg!(windows);

pub fn set_times(path: &Path, t: &Times) -> io::Result<()> {
    let mut ft = fs::FileTimes::new();
    if let Some(m) = t[1] {
        ft = ft.set_modified(m);
    }
    if let Some(a) = t[2] {
        ft = ft.set_accessed(a);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        if let Some(c) = t[0] {
            ft = ft.set_created(c);
        }
        // Write-attributes access only, so a read-only file can still get new dates.
        fs::OpenOptions::new().access_mode(0x100).open(path)?.set_times(ft)
    }
    #[cfg(not(windows))]
    fs::File::open(path)?.set_times(ft)
}

/// Windows file attributes, or the Unix mode.
pub fn attributes(m: &fs::Metadata) -> u32 {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes()
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode()
    }
}

#[cfg(windows)]
pub const READ_ONLY: u32 = 0x1;

/// The attributes SetFileAttributes accepts, with what each means.
#[cfg(windows)]
pub const FLAGS: &[(u32, &str, &str)] = &[
    (0x1, "Read-only", "Programs may read the file but not change it"),
    (0x2, "Hidden", "Explorer and dir leave it out unless asked to show hidden files"),
    (0x4, "System", "Part of the operating system; hidden even more strictly"),
    (0x20, "Archive", "Changed since the last backup"),
    (0x2000, "Not content indexed", "Windows Search does not index the contents"),
    (0x100, "Temporary", "Kept in memory where possible, meant to be deleted soon"),
    (0x1000, "Offline", "The data is said to live on offline storage"),
];

pub fn set_attributes(path: &Path, value: u32) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
        let settable = FLAGS.iter().fold(0, |a, f| a | f.0);
        let v = match value & settable {
            0 => 0x80, // FILE_ATTRIBUTE_NORMAL
            v => v,
        };
        unsafe { SetFileAttributesW(&windows::core::HSTRING::from(path.as_os_str()), FILE_FLAGS_AND_ATTRIBUTES(v)) }.map_err(io::Error::other)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(value & 0o7777))
    }
}

fn load(size: u64, read: impl FnOnce() -> io::Result<Vec<u8>>) -> io::Result<Option<Vec<u8>>> {
    if size > MAX_STREAM { Ok(None) } else { read().map(Some) }
}

#[cfg(windows)]
fn stream_path(path: &Path, name: &str) -> std::path::PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(":");
    s.push(name);
    s.into()
}

#[cfg(windows)]
pub fn streams(path: &Path) -> io::Result<Vec<Stream>> {
    use windows::Win32::Foundation::ERROR_HANDLE_EOF;
    use windows::Win32::Storage::FileSystem::{FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard, WIN32_FIND_STREAM_DATA};
    let mut data = WIN32_FIND_STREAM_DATA::default();
    let wide = windows::core::HSTRING::from(path.as_os_str());
    let handle = match unsafe { FindFirstStreamW(&wide, FindStreamInfoStandard, &mut data as *mut _ as *mut _, None) } {
        Ok(h) => h,
        Err(e) if e.code() == ERROR_HANDLE_EOF.to_hresult() => return Ok(vec![]),
        Err(e) => return Err(io::Error::other(e)),
    };
    let mut found = vec![];
    loop {
        let len = data.cStreamName.iter().position(|&c| c == 0).unwrap_or(data.cStreamName.len());
        let raw = String::from_utf16_lossy(&data.cStreamName[..len]);
        // ":Zone.Identifier:$DATA"; the unnamed "::$DATA" is the file's content.
        let name = raw.strip_suffix(":$DATA").unwrap_or(&raw);
        let name = name.strip_prefix(':').unwrap_or(name).to_owned();
        if !name.is_empty() {
            found.push((name, data.StreamSize as u64));
        }
        if unsafe { FindNextStreamW(handle, &mut data as *mut _ as *mut _) }.is_err() {
            break;
        }
    }
    unsafe {
        let _ = FindClose(handle);
    }
    found
        .into_iter()
        .map(|(name, size)| Ok(Stream { data: load(size, || fs::read(stream_path(path, &name)))?, name, size }))
        .collect()
}

#[cfg(windows)]
pub fn write_stream(path: &Path, name: &str, data: &[u8]) -> io::Result<()> {
    fs::write(stream_path(path, name), data)
}

#[cfg(windows)]
pub fn remove_stream(path: &Path, name: &str) -> io::Result<()> {
    fs::remove_file(stream_path(path, name))
}

#[cfg(unix)]
pub fn streams(path: &Path) -> io::Result<Vec<Stream>> {
    let mut found = vec![];
    for name in xattr::list(path)? {
        let value = xattr::get(path, &name)?.unwrap_or_default();
        let size = value.len() as u64;
        found.push(Stream { name: name.to_string_lossy().into_owned(), size, data: load(size, || Ok(value))? });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

#[cfg(unix)]
pub fn write_stream(path: &Path, name: &str, data: &[u8]) -> io::Result<()> {
    xattr::set(path, name, data)
}

#[cfg(unix)]
pub fn remove_stream(path: &Path, name: &str) -> io::Result<()> {
    xattr::remove(path, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_and_times_round_trip() {
        let dir = std::env::temp_dir().join("yomde-native-test");
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("file.txt");
        fs::write(&f, "content").unwrap();
        #[cfg(windows)]
        let name = "Zone.Identifier";
        #[cfg(unix)]
        let name = "user.yomde.test";
        match write_stream(&f, name, b"[ZoneTransfer]\nZoneId=3") {
            Ok(()) => {
                let s = streams(&f).unwrap();
                let found = s.iter().find(|s| s.name == name).expect("stream listed");
                assert_eq!(found.data.as_deref(), Some(&b"[ZoneTransfer]\nZoneId=3"[..]));
                remove_stream(&f, name).unwrap();
                assert!(streams(&f).unwrap().iter().all(|s| s.name != name));
            }
            // tmpfs in some containers has no user xattrs.
            Err(e) if cfg!(unix) && e.raw_os_error() == Some(95) => {}
            Err(e) => panic!("{e}"),
        }
        let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        set_times(&f, &[Some(when), Some(when), Some(when)]).unwrap();
        let t = times(&fs::metadata(&f).unwrap());
        assert_eq!(t[1], Some(when));
        #[cfg(windows)]
        assert_eq!(t[0], Some(when));
        let a = attributes(&fs::metadata(&f).unwrap());
        #[cfg(windows)]
        {
            set_attributes(&f, a | READ_ONLY).unwrap();
            assert!(attributes(&fs::metadata(&f).unwrap()) & READ_ONLY != 0);
            set_times(&f, &[None, Some(when), None]).unwrap();
            set_attributes(&f, a & !READ_ONLY).unwrap();
        }
        #[cfg(unix)]
        {
            set_attributes(&f, 0o600).unwrap();
            assert_eq!(attributes(&fs::metadata(&f).unwrap()) & 0o777, 0o600);
            set_attributes(&f, a).unwrap();
        }
        fs::remove_file(&f).unwrap();
    }
}
