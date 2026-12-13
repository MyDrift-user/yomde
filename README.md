<p align="center">
  <img src="assets/icon-256.png" width="128" alt="YOMDE icon">
</p>

<h1 align="center">YOMDE</h1>

<p align="center">
  <b>Your own metadata editor.</b><br>
  Right-click any file and edit every kind of metadata it carries, including what other editors hide or refuse to touch.
</p>

<p align="center">
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4">
  <img alt="Linux" src="https://img.shields.io/badge/Linux-x86__64-FCC624">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-egui-B7410E">
  <img alt="License GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-green">
</p>

---

Right-click a file, choose **Edit metadata**, change what you want, press **Save**. That is all
YOMDE does, but it does it for everything a file carries:

| Tab | What it edits |
| --- | --- |
| **Embedded** | Every tag stored inside the file: EXIF, XMP, IPTC, GPS, maker notes, ID3, Vorbis comments, QuickTime and MP4 atoms, PDF info, Office document properties and hundreds of formats more. In the files ExifTool can write (JPEG, PNG, TIFF, WebP, HEIC, camera RAW, PDF, MP4, MOV and more), edit, remove, add any tag by name, or strip everything at once. Tags it cannot write, and files such as MP3, FLAC or Office documents, are shown read-only. |
| **File** | Created, modified and accessed dates; on Windows the attributes (read-only, hidden, system, archive, not content indexed, temporary, offline); on Linux the permissions. |
| **Streams** (Windows) | NTFS alternate data streams, such as `Zone.Identifier`, the "downloaded from the internet" mark. View, edit, remove, add. |
| **Extended attributes** (Linux) | The file's xattrs, such as `user.xdg.origin.url`. View, edit, remove, add. |

<p align="center">
  <img src="docs/screenshot.png" width="820" alt="The Embedded tab with the EXIF and XMP tags of a photo">
</p>

Saving writes the file in place: editing a tag keeps the file's dates, attributes and streams, unless
you changed those too. Several selected files open one window each.

The embedded tags are read and written by [ExifTool](https://exiftool.org), the most complete
metadata tool there is. The Windows build carries its own copy.

## Install

### Windows

Download **YOMDE-*version*-Setup.exe** from [Releases](https://github.com/MyDrift-user/yomde/releases)
and run it. Windows asks once for administrator rights to trust YOMDE's signing certificate, then
installs it for your account. Right-click any file and pick **Edit metadata**. It is removed under
**Settings > Apps**.

For deployment tools such as Intune, each release also has the plain `.msix` package, signed with the
same certificate.

### Linux

Install ExifTool (`perl-image-exiftool` on Arch, `libimage-exiftool-perl` on Debian and Ubuntu,
`perl-Image-ExifTool` on Fedora), then:

```sh
tar xzf yomde-*-linux-x86_64.tar.gz
./yomde-*/yomde --install
```

`--install` copies YOMDE to `~/.local/bin` and adds **Edit metadata** to the right-click menu of
Dolphin (top level), Nautilus (under Scripts) and Nemo, and YOMDE to "Open with" in every file
manager. `yomde --uninstall` takes all of it away again. Other file managers can call
`yomde <file>` from a custom action.

Run without a file, YOMDE opens an empty window that takes a file dropped on it.

## Build

```sh
cargo build --release            # yomde, and yomde_shell.dll on Windows
cargo test -- --include-ignored  # the ignored test needs exiftool on PATH
```

`tools/package.ps1` builds the signed MSIX on Windows, `tools/check-install.ps1` installs it and checks
that the menu handler activates. A tag `vX.Y.Z` matching `Cargo.toml` runs the release workflow, which
builds both platforms, signs, installs and uninstalls the setup, and publishes the release.

## License

GPL-3.0-or-later. ExifTool is by Phil Harvey, under the same terms as Perl; see
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
