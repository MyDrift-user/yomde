#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod exif;
#[cfg(target_os = "linux")]
mod integrate;
mod native;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::SystemTime;

const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const ROW: f32 = 26.0;

fn main() -> eframe::Result {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(target_os = "linux")]
    if let Some(cmd) = args.first().filter(|a| matches!(a.as_str(), "--install" | "--uninstall")) {
        let result = if cmd == "--install" { integrate::install() } else { integrate::uninstall() };
        if let Err(e) = result {
            eprintln!("yomde: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    // Several files: one window each.
    if args.len() > 1
        && let Ok(exe) = std::env::current_exe()
    {
        for a in args.drain(1..) {
            let _ = std::process::Command::new(&exe).arg(a).spawn();
        }
    }
    let path = args.pop().map(PathBuf::from);
    let title = path.as_deref().map(file_name).unwrap_or_else(|| "YOMDE".into());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([820.0, 580.0])
            .with_min_inner_size([560.0, 400.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).expect("icon")),
        ..Default::default()
    };
    eframe::run_native("YOMDE", options, Box::new(|cc| Ok(Box::new(App::new(cc, path)))))
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// Everything read from a file in one go, off the UI thread.
struct Loaded {
    size: u64,
    times: native::Times,
    attributes: u32,
    tags: Result<exif::Embedded, String>,
    streams: Result<Vec<native::Stream>, String>,
}

fn load(path: &Path) -> Result<Loaded, String> {
    let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !m.is_file() {
        return Err("Not a file".into());
    }
    let (tags, streams) = std::thread::scope(|s| {
        let streams = s.spawn(|| native::streams(path).map_err(|e| e.to_string()));
        (exif::read(path), streams.join().unwrap_or_else(|_| Err("Could not read streams".into())))
    });
    // Reading the content moves the accessed date; put it back, so opening a file (or the reload
    // after Save) does not change it.
    let accessed = m.accessed().ok();
    if accessed.is_some() && std::fs::metadata(path).ok().and_then(|a| a.accessed().ok()) != accessed {
        let _ = native::set_times(path, &[None, None, accessed]);
    }
    Ok(Loaded { size: m.len(), times: native::times(&m), attributes: native::attributes(&m), tags, streams })
}

/// What Save writes.
struct Changes {
    tags: Vec<exif::Change>,
    strip: bool,
    streams_removed: Vec<String>,
    streams_written: Vec<(String, Vec<u8>)>,
    attributes: Option<u32>,
    times: native::Times,
    times_changed: bool,
    original_attributes: u32,
}

fn save(path: &Path, c: &Changes) -> Result<(), String> {
    let content = c.strip || !c.tags.is_empty() || !c.streams_removed.is_empty() || !c.streams_written.is_empty();
    #[cfg(windows)]
    let unlocked = content && c.original_attributes & native::READ_ONLY != 0;
    #[cfg(not(windows))]
    let unlocked = false;
    if unlocked {
        native::set_attributes(path, c.original_attributes & !0x1).map_err(|e| e.to_string())?;
    }
    let written = (|| {
        if c.strip || !c.tags.is_empty() {
            exif::write(path, &c.tags, c.strip)?;
        }
        for name in &c.streams_removed {
            native::remove_stream(path, name).map_err(|e| format!("{name}: {e}"))?;
        }
        for (name, data) in &c.streams_written {
            native::write_stream(path, name, data).map_err(|e| format!("{name}: {e}"))?;
        }
        Ok::<(), String>(())
    })();
    // Attributes and dates go last, and always: they restore what writing the content touched.
    let attrs = match c.attributes {
        Some(a) => native::set_attributes(path, a),
        None if unlocked => native::set_attributes(path, c.original_attributes),
        None => Ok(()),
    };
    let times = if content || c.times_changed { native::set_times(path, &c.times) } else { Ok(()) };
    written?;
    attrs.map_err(|e| e.to_string())?;
    times.map_err(|e| e.to_string())
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    File,
    Embedded,
    Streams,
}

struct TagRow {
    key: String,
    original: Option<String>,
    value: String,
    editable: bool,
    deleted: bool,
}

impl TagRow {
    fn changed(&self) -> bool {
        self.deleted || self.original.as_deref() != Some(&self.value)
    }
}

struct StreamRow {
    name: String,
    size: u64,
    /// `None` for binary or large streams, which can only be removed.
    original: Option<String>,
    text: String,
    added: bool,
    deleted: bool,
}

impl StreamRow {
    fn changed(&self) -> bool {
        self.deleted || self.added || self.original.as_ref().is_some_and(|o| *o != self.text)
    }
}

enum Job {
    Load(Result<Loaded, String>),
    Save(Result<(), String>),
}

struct App {
    path: Option<PathBuf>,
    tab: Tab,
    job: Option<Receiver<Job>>,
    error: Option<String>,
    confirm_close: bool,
    loaded: Option<Loaded>,
    times: [String; 3],
    attributes: u32,
    tags: Vec<TagRow>,
    tags_error: Option<String>,
    /// Whether ExifTool can write this kind of file, so tags can be added.
    tags_writable: bool,
    strip: bool,
    filter: String,
    new_key: String,
    new_value: String,
    streams: Vec<StreamRow>,
    streams_error: Option<String>,
    selected: Option<usize>,
    new_stream: String,
}

fn format_time(t: Option<SystemTime>) -> String {
    t.map(|t| DateTime::<Local>::from(t).format(TIME_FORMAT).to_string()).unwrap_or_default()
}

fn parse_time(s: &str) -> Option<SystemTime> {
    let n = NaiveDateTime::parse_from_str(s.trim(), TIME_FORMAT).ok()?;
    // Only the exact form shown, so a year missing a digit ("026") is not taken as year 26.
    if n.format(TIME_FORMAT).to_string() != s.trim() {
        return None;
    }
    let secs = Local.from_local_datetime(&n).earliest()?.timestamp();
    let d = std::time::Duration::from_secs(secs.unsigned_abs());
    // Checked: SystemTime on Windows starts in 1601, and chrono's From panics below that.
    if secs >= 0 { SystemTime::UNIX_EPOCH.checked_add(d) } else { SystemTime::UNIX_EPOCH.checked_sub(d) }
}

fn size_text(n: u64) -> String {
    match n {
        n if n < 1024 => format!("{n} bytes"),
        n if n < 1 << 20 => format!("{:.1} KB ({n} bytes)", n as f64 / 1024.0),
        n if n < 1 << 30 => format!("{:.1} MB ({n} bytes)", n as f64 / (1u64 << 20) as f64),
        n => format!("{:.2} GB ({n} bytes)", n as f64 / (1u64 << 30) as f64),
    }
}

impl App {
    fn new(cc: &eframe::CreationContext, path: Option<PathBuf>) -> Self {
        setup_style(&cc.egui_ctx);
        let mut app = App {
            path: None,
            tab: Tab::Embedded,
            job: None,
            error: None,
            confirm_close: false,
            loaded: None,
            times: Default::default(),
            attributes: 0,
            tags: vec![],
            tags_error: None,
            tags_writable: false,
            strip: false,
            filter: String::new(),
            new_key: String::new(),
            new_value: String::new(),
            streams: vec![],
            streams_error: None,
            selected: None,
            new_stream: String::new(),
        };
        if let Some(p) = path {
            app.open(&cc.egui_ctx, p);
        }
        app
    }

    fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(file_name(&path)));
        self.path = Some(path);
        self.reload(ctx);
    }

    fn reload(&mut self, ctx: &egui::Context) {
        let Some(path) = self.path.clone() else { return };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Job::Load(load(&path)));
            ctx.request_repaint();
        });
        self.job = Some(rx);
    }

    fn apply(&mut self, l: Loaded) {
        self.times = l.times.map(format_time);
        self.attributes = l.attributes;
        self.strip = false;
        self.new_key.clear();
        self.new_value.clear();
        self.new_stream.clear();
        (self.tags, self.tags_error) = match &l.tags {
            Ok(e) => (
                e.tags
                    .iter()
                    .map(|t| TagRow { key: t.key.clone(), original: Some(t.value.clone()), value: t.value.clone(), editable: t.editable, deleted: false })
                    .collect(),
                None,
            ),
            Err(e) => (vec![], Some(e.clone())),
        };
        self.tags_writable = matches!(&l.tags, Ok(e) if e.writable);
        // What can be changed first; the read-only description of the container after it.
        self.tags.sort_by_key(|t| !t.editable);
        (self.streams, self.streams_error) = match &l.streams {
            Ok(s) => (
                s.iter()
                    .map(|s| {
                        let text = s.data.as_ref().and_then(|d| String::from_utf8(d.clone()).ok());
                        StreamRow { name: s.name.clone(), size: s.size, text: text.clone().unwrap_or_default(), original: text, added: false, deleted: false }
                    })
                    .collect(),
                None,
            ),
            Err(e) => (vec![], Some(e.clone())),
        };
        self.selected = self.selected.filter(|&i| i < self.streams.len()).or(if self.streams.is_empty() { None } else { Some(0) });
        self.loaded = Some(l);
    }

    fn parsed_times(&self) -> Option<native::Times> {
        let l = self.loaded.as_ref()?;
        let mut out = l.times;
        for i in 0..3 {
            if self.times[i] != format_time(l.times[i]) {
                out[i] = Some(parse_time(&self.times[i])?);
            }
        }
        Some(out)
    }

    fn changes(&self) -> Option<Changes> {
        let l = self.loaded.as_ref()?;
        let times = self.parsed_times()?;
        let times_changed = (0..3).any(|i| self.times[i] != format_time(l.times[i]));
        Some(Changes {
            tags: self
                .tags
                .iter()
                .filter(|t| t.changed() && !(self.strip && t.deleted && t.original.is_some()))
                .map(|t| (t.key.clone(), if t.deleted { None } else { Some(t.value.clone()) }))
                .collect(),
            strip: self.strip,
            streams_removed: self.streams.iter().filter(|s| s.deleted && !s.added).map(|s| s.name.clone()).collect(),
            streams_written: self
                .streams
                .iter()
                .filter(|s| !s.deleted && s.changed())
                .map(|s| (s.name.clone(), s.text.clone().into_bytes()))
                .collect(),
            attributes: (self.attributes != l.attributes).then_some(self.attributes),
            times,
            times_changed,
            original_attributes: l.attributes,
        })
    }

    fn dirty(&self) -> bool {
        let Some(l) = &self.loaded else { return false };
        self.strip
            || self.attributes != l.attributes
            || (0..3).any(|i| self.times[i] != format_time(l.times[i]))
            || self.tags.iter().any(TagRow::changed)
            || self.streams.iter().any(StreamRow::changed)
    }

    fn save(&mut self, ctx: &egui::Context) {
        let (Some(path), Some(changes)) = (self.path.clone(), self.changes()) else { return };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Job::Save(save(&path, &changes)));
            ctx.request_repaint();
        });
        self.job = Some(rx);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = self.job.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.job = None;
        match job {
            Job::Load(Ok(l)) => {
                self.error = None;
                self.apply(l);
            }
            Job::Load(Err(e)) => {
                self.error = Some(e);
                self.loaded = None;
            }
            Job::Save(Ok(())) => self.reload(ctx),
            // Keep the edits so nothing typed is lost; Revert reloads.
            Job::Save(Err(e)) => self.error = Some(e),
        }
    }

    fn file_tab(&mut self, ui: &mut egui::Ui) {
        let Some(l) = &self.loaded else { return };
        let path = self.path.as_deref().map(|p| p.display().to_string()).unwrap_or_default();
        egui::Grid::new("file").num_columns(2).spacing([24.0, 10.0]).show(ui, |ui| {
            ui.label("Location");
            ui.add(egui::Label::new(path).truncate()).on_hover_text("The full path of the file");
            ui.end_row();
            ui.label("Size");
            ui.label(size_text(l.size));
            ui.end_row();
            let labels = [
                ("Created", "When the file was created on this disk"),
                ("Modified", "When the content last changed"),
                ("Accessed", "When the file was last read"),
            ];
            for (i, (label, tip)) in labels.iter().enumerate() {
                ui.label(*label).on_hover_text(*tip);
                let original = format_time(l.times[i]);
                let enabled = l.times[i].is_some() && (i != 0 || native::CAN_SET_CREATED);
                let valid = self.times[i] == original || parse_time(&self.times[i]).is_some();
                let mut edit = egui::TextEdit::singleline(&mut self.times[i]).desired_width(200.0).font(egui::TextStyle::Monospace);
                if !valid {
                    edit = edit.text_color(ui.visuals().error_fg_color);
                }
                ui.add_enabled(enabled, edit).on_hover_text("Local time, YYYY-MM-DD HH:MM:SS");
                ui.end_row();
            }
        });
        ui.add_space(16.0);
        #[cfg(windows)]
        egui::Grid::new("attributes").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
            for (n, (bit, label, tip)) in native::FLAGS.iter().enumerate() {
                if n == 0 {
                    ui.label("Attributes");
                } else {
                    ui.label("");
                }
                let mut on = self.attributes & bit != 0;
                if ui.checkbox(&mut on, *label).on_hover_text(*tip).changed() {
                    self.attributes ^= bit;
                }
                ui.end_row();
            }
        });
        #[cfg(unix)]
        egui::Grid::new("permissions").num_columns(4).spacing([24.0, 8.0]).show(ui, |ui| {
            ui.label("Permissions");
            for h in ["Read", "Write", "Execute"] {
                ui.label(RichText::new(h).weak());
            }
            ui.end_row();
            for (who, shift) in [("Owner", 6), ("Group", 3), ("Others", 0)] {
                ui.label(who);
                for bit in [4u32, 2, 1] {
                    let mask = bit << shift;
                    let mut on = self.attributes & mask != 0;
                    if ui.checkbox(&mut on, "").changed() {
                        self.attributes ^= mask;
                    }
                }
                ui.end_row();
            }
        });
    }

    fn embedded_tab(&mut self, ui: &mut egui::Ui) {
        if let Some(e) = &self.tags_error {
            ui.colored_label(ui.visuals().error_fg_color, e);
            return;
        }
        egui::Panel::bottom("add").show_separator_line(false).frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 8))).show(ui, |ui| {
            ui.horizontal(|ui| {
                let remove_all = ui.add_enabled(self.tags.iter().any(|t| t.editable) && !self.strip, egui::Button::new("Remove all"));
                if remove_all.on_hover_text("Strip every embedded tag that can be removed").clicked() {
                    self.strip = true;
                    for t in self.tags.iter_mut().filter(|t| t.editable) {
                        t.deleted = true;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok = self.tags_writable && !self.new_key.trim().is_empty();
                    if ui.add_enabled(ok, egui::Button::new("Add")).on_hover_text("Add the tag, or set it if it exists").clicked() {
                        let key = self.new_key.trim().to_owned();
                        let value = std::mem::take(&mut self.new_value);
                        match self.tags.iter_mut().find(|t| t.key.eq_ignore_ascii_case(&key)) {
                            Some(t) => {
                                t.value = value;
                                t.deleted = false;
                            }
                            None => {
                                // With the other editable tags, not below the read-only ones out of sight.
                                let at = self.tags.iter().position(|t| !t.editable).unwrap_or(self.tags.len());
                                self.tags.insert(at, TagRow { key, original: None, value, editable: true, deleted: false });
                            }
                        }
                        self.new_key.clear();
                    }
                    ui.add_enabled(self.tags_writable, egui::TextEdit::singleline(&mut self.new_value).hint_text("Value").desired_width(ui.available_width() * 0.55));
                    ui.add_enabled(self.tags_writable, egui::TextEdit::singleline(&mut self.new_key).hint_text("Tag").desired_width(ui.available_width()))
                        .on_hover_text("An ExifTool tag name, with or without its group: Artist, XMP-dc:Title, IPTC:Keywords")
                        .on_disabled_hover_text("ExifTool can read this kind of file but not write it");
                });
            });
        });
        egui::Panel::top("filter").show_separator_line(false).frame(egui::Frame::NONE.inner_margin(egui::Margin { bottom: 8, ..Default::default() })).show(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter").desired_width(f32::INFINITY));
        });
        let needle = self.filter.to_lowercase();
        let shown: Vec<usize> = (0..self.tags.len())
            .filter(|&i| needle.is_empty() || self.tags[i].key.to_lowercase().contains(&needle) || self.tags[i].value.to_lowercase().contains(&needle))
            .collect();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            if self.tags.is_empty() {
                ui.centered_and_justified(|ui| ui.label(RichText::new("No embedded metadata").weak()));
                return;
            }
            let weak = ui.visuals().weak_text_color();
            TableBuilder::new(ui)
                .striped(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::initial(240.0).at_least(120.0).resizable(true).clip(true))
                .column(Column::remainder().clip(true))
                .column(Column::exact(28.0))
                .auto_shrink(false)
                .body(|body| {
                    body.rows(ROW, shown.len(), |mut row| {
                        let t = &mut self.tags[shown[row.index()]];
                        let changed = t.changed();
                        row.col(|ui| {
                            let (group, name) = t.key.split_once(':').unwrap_or(("", &t.key));
                            let mut text = egui::text::LayoutJob::default();
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            text.append(&format!("{group}:"), 0.0, egui::TextFormat { font_id: font.clone(), color: weak, ..Default::default() });
                            let color = if changed { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
                            text.append(name, 0.0, egui::TextFormat { font_id: font, color, ..Default::default() });
                            ui.add(egui::Label::new(text).truncate()).on_hover_text(&t.key);
                        });
                        row.col(|ui| {
                            if t.deleted {
                                ui.add(egui::Label::new(RichText::new(t.original.as_deref().unwrap_or(&t.value)).strikethrough().weak()).truncate());
                            } else if t.editable {
                                ui.add(egui::TextEdit::singleline(&mut t.value).desired_width(f32::INFINITY));
                            } else {
                                ui.add(egui::Label::new(RichText::new(&t.value).weak()).truncate()).on_hover_text(format!("{}\n\nRead-only", t.value));
                            }
                        });
                        row.col(|ui| {
                            if !t.editable {
                                return;
                            }
                            if t.deleted {
                                if ui.add(egui::Button::new(RichText::new("↺").monospace().size(16.0)).frame(false)).on_hover_text("Keep this tag").clicked() {
                                    t.deleted = false;
                                }
                            } else if ui.add(egui::Button::new(RichText::new("×").monospace().size(16.0)).frame(false)).on_hover_text("Remove this tag").clicked() {
                                t.deleted = true;
                            }
                        });
                    });
                });
        });
    }

    fn streams_tab(&mut self, ui: &mut egui::Ui) {
        if let Some(e) = &self.streams_error {
            ui.colored_label(ui.visuals().error_fg_color, e);
            return;
        }
        let what = if cfg!(windows) { "stream" } else { "attribute" };
        egui::Panel::left("streams").resizable(false).exact_size(260.0).frame(egui::Frame::NONE.inner_margin(egui::Margin { right: 12, ..Default::default() })).show(ui, |ui| {
            egui::Panel::bottom("add-stream").show_separator_line(false).frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 8))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let name = self.new_stream.trim().to_owned();
                    let ok = !name.is_empty() && !name.contains([':', '\\', '/']) && !self.streams.iter().any(|s| s.name == name && !s.deleted);
                    let add = ui.add_enabled(ok, egui::Button::new("Add"));
                    ui.add(egui::TextEdit::singleline(&mut self.new_stream).hint_text("Name").desired_width(ui.available_width()))
                        .on_hover_text(if cfg!(windows) { "A new alternate data stream, such as Zone.Identifier" } else { "A new extended attribute, such as user.comment" });
                    if add.clicked() {
                        self.streams.retain(|s| s.name != name);
                        self.streams.push(StreamRow { name, size: 0, original: Some(String::new()), text: String::new(), added: true, deleted: false });
                        self.selected = Some(self.streams.len() - 1);
                        self.new_stream.clear();
                    }
                });
            });
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                    for (i, s) in self.streams.iter().enumerate() {
                        let mut text = RichText::new(&s.name);
                        if s.deleted {
                            text = text.strikethrough().weak();
                        } else if s.changed() {
                            text = text.strong();
                        }
                        let r = ui.add(egui::Button::selectable(self.selected == Some(i), text).truncate().min_size(egui::vec2(0.0, ROW)));
                        if r.on_hover_text(size_text(s.size)).clicked() {
                            self.selected = Some(i);
                        }
                    }
                    });
                });
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let Some(s) = self.selected.and_then(|i| self.streams.get_mut(i)) else {
                ui.centered_and_justified(|ui| ui.label(RichText::new(format!("No {what}s")).weak()));
                return;
            };
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new(&s.name).strong()).truncate());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if s.deleted {
                        if ui.button("Keep").on_hover_text(format!("Keep this {what}")).clicked() {
                            s.deleted = false;
                        }
                    } else if ui.button("Remove").on_hover_text(format!("Remove this {what}")).clicked() {
                        s.deleted = true;
                    }
                });
            });
            ui.add_space(6.0);
            if s.original.is_none() {
                ui.label(RichText::new(format!("{}, not text", size_text(s.size))).weak());
                return;
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_enabled(
                    !s.deleted,
                    egui::TextEdit::multiline(&mut s.text).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).desired_rows(12),
                );
            });
        });
    }
}

fn setup_style(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        let mut fonts = egui::FontDefinitions::default();
        let dir = std::path::Path::new(&std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        for (name, file, first) in [("segoe", "segoeui.ttf", true), ("cjk", "msyh.ttc", false)] {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
                let family = fonts.families.entry(egui::FontFamily::Proportional).or_default();
                if first { family.insert(0, name.into()) } else { family.push(name.into()) }
            }
        }
        ctx.set_fonts(fonts);
    }
    match std::env::var("YOMDE_THEME").as_deref() {
        Ok("light") => ctx.set_theme(egui::Theme::Light),
        Ok("dark") => ctx.set_theme(egui::Theme::Dark),
        _ => {}
    }
    ctx.all_styles_mut(|s| {
        for (style, size) in [(egui::TextStyle::Body, 14.0), (egui::TextStyle::Button, 14.0), (egui::TextStyle::Monospace, 13.0), (egui::TextStyle::Heading, 18.0)] {
            if let Some(f) = s.text_styles.get_mut(&style) {
                f.size = size;
            }
        }
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.interact_size.y = 24.0;
    });
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        let style = root.style().clone();
        self.poll(ctx);
        let busy = self.job.is_some();
        let dirty = self.dirty();

        if ctx.input(|i| i.viewport().close_requested()) && dirty && !self.confirm_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
        }
        if !dirty
            && !busy
            && let Some(f) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()))
        {
            self.open(ctx, f);
        }
        let can_save = dirty && !busy && self.parsed_times().is_some();
        if can_save && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            self.save(ctx);
        }

        egui::Panel::top("tabs").frame(egui::Frame::side_top_panel(&style).inner_margin(egui::Margin::symmetric(12, 8))).show(root, |ui| {
            ui.horizontal(|ui| {
                let streams = if cfg!(windows) { "Streams" } else { "Extended attributes" };
                for (tab, label, tip) in [
                    (Tab::Embedded, "Embedded", "Tags stored inside the file: EXIF, XMP, IPTC, ID3, QuickTime, PDF, Office and more"),
                    (Tab::File, "File", "Dates, attributes and permissions kept by the file system"),
                    (Tab::Streams, streams, if cfg!(windows) { "Alternate data streams attached to the file, such as Zone.Identifier" } else { "Name and value pairs the file system keeps beside the file" }),
                ] {
                    ui.selectable_value(&mut self.tab, tab, label).on_hover_text(tip);
                }
            });
        });

        egui::Panel::bottom("actions").frame(egui::Frame::side_top_panel(&style).inner_margin(egui::Margin::symmetric(12, 8))).show(root, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(can_save, egui::Button::new("Save")).on_hover_text("Write the changes to the file (Ctrl+S)").clicked() {
                        self.save(ctx);
                    }
                    if ui.add_enabled((dirty || self.error.is_some()) && !busy && self.path.is_some(), egui::Button::new("Revert")).on_hover_text("Read the file again and drop the changes").clicked() {
                        self.reload(ctx);
                    }
                    if busy {
                        ui.spinner();
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if let Some(e) = &self.error {
                            let first = e.lines().next().unwrap_or_default();
                            ui.add(egui::Label::new(RichText::new(first).color(ui.visuals().error_fg_color)).truncate()).on_hover_text(e);
                        }
                    });
                });
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::central_panel(&style).inner_margin(egui::Margin::same(12))).show(root, |ui| {
            if self.path.is_none() {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Drop a file here").size(16.0).weak()));
                return;
            }
            if self.loaded.is_none() {
                return;
            }
            ui.add_enabled_ui(!busy, |ui| match self.tab {
                Tab::File => self.file_tab(ui),
                Tab::Embedded => self.embedded_tab(ui),
                Tab::Streams => self.streams_tab(ui),
            });
        });

        if self.confirm_close {
            let modal = egui::Modal::new(egui::Id::unique("close")).show(ctx, |ui| {
                ui.set_width(300.0);
                ui.label("The changes have not been saved.");
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Discard").clicked() {
                        self.tags.clear();
                        self.streams.clear();
                        self.loaded = None;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_close = false;
                    }
                });
            });
            if modal.should_close() {
                self.confirm_close = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip_at_second_precision() {
        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        assert_eq!(parse_time(&format_time(Some(t))), Some(t));
        assert_eq!(parse_time("2024-13-01 00:00:00"), None);
        let old = SystemTime::UNIX_EPOCH - std::time::Duration::from_secs(86_400 * 365);
        assert_eq!(parse_time(&format_time(Some(old))), Some(old));
    }

    #[test]
    fn short_years_and_years_before_1601_are_rejected() {
        // Deleting one digit of "2026" while typing gives year 26.
        assert_eq!(parse_time("026-12-13 20:02:24"), None);
        assert_eq!(parse_time("2026-1-13 20:02:24"), None);
        if cfg!(windows) {
            assert_eq!(parse_time("1600-12-31 00:00:00"), None);
        }
    }
}
