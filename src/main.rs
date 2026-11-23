#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;

use eframe::egui::{self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Layout, RichText, Stroke, Vec2};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---- palette (Auxer-style dark UI) ----
const BG: Color32 = Color32::from_rgb(0x12, 0x12, 0x17);
const CARD: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x22);
const BORDER: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x36);
const TRACK: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x38);
const ACCENT: Color32 = Color32::from_rgb(0x66, 0x79, 0xd8);
const TEXT: Color32 = Color32::from_rgb(0xf2, 0xf2, 0xf7);
const ACCENT_SOFT: Color32 = Color32::from_rgb(0x23, 0x2a, 0x45);
const ACCENT_TEXT: Color32 = Color32::from_rgb(0x8f, 0xa3, 0xec);
const HOVER: Color32 = Color32::from_rgb(0x24, 0x26, 0x2d);
const MUTED_ICON: Color32 = Color32::from_rgb(0x92, 0x98, 0xa5);
const MUTED: Color32 = Color32::from_rgb(0x8a, 0x8a, 0x99);

#[derive(Clone, Copy, PartialEq)]
pub enum Phase {
    Listening,
    Identifying,
    Found,
    Stopped,
}

#[derive(Clone)]
pub struct Track {
    pub title: String,
    pub artist: String,
    /// Direct YouTube video link when Shazam provides one.
    pub youtube: Option<String>,
}

pub struct Shared {
    pub phase: Phase,
    pub progress: f32,
    pub status: String,
    pub track: Option<Track>,
}

// ---------- persisted setting: "open as pop-up on launch" ----------

fn settings_path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("MusicFinder").join("settings.txt"))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Speed {
    Fast,
    Slow,
}

impl Speed {
    /// (first attempt after s, retry every s, max audio kept s). Slow listens longer -> more accurate.
    fn timing(self) -> (f32, f32, f32) {
        match self {
            // Attempts overlap and the first match is shown immediately.
            Speed::Fast => (2.0, 1.0, 8.0),
            Speed::Slow => (6.0, 3.0, 16.0),
        }
    }
    fn key(self) -> &'static str {
        match self {
            Speed::Fast => "fast",
            Speed::Slow => "slow",
        }
    }
}

fn load_settings() -> (bool, Speed, bool) {
    let text = settings_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let mut popup = false;
    let mut speed = Speed::Fast; // old "speed=normal" files fall back to Fast
    let mut spotify_app = false;
    for line in text.lines() {
        match line.trim() {
            "popup=1" => popup = true,
            "speed=slow" => speed = Speed::Slow,
            "spotify=app" => spotify_app = true,
            _ => {}
        }
    }
    (popup, speed, spotify_app)
}

fn load_popup_setting() -> bool {
    load_settings().0
}

fn save_settings(popup: bool, speed: Speed, spotify_app: bool) {
    if let Some(p) = settings_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, format!("popup={}
speed={}
spotify={}
", popup as u8, speed.key(), if spotify_app { "app" } else { "browser" }));
    }
}

const POP_W: f32 = 340.0;
const POP_H: f32 = 190.0;
const FULL_W: f32 = 380.0;
const FULL_H: f32 = 330.0;

struct App {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    ctx: egui::Context,
    popup: bool,         // currently showing the compact pop-up
    popup_setting: bool, // the saved "pop-up on launch" toggle
    placed: bool,
    last_h: f32,
    speed: Speed,
    spotify_app: bool,
    settings_open: bool,
    hwnd: isize,
    frames: u32,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_style(&cc.egui_ctx);
        let hwnd = style_native_window(cc);
        let (popup_setting, speed, spotify_app) = load_settings();
        let mut app = App {
            hwnd,
            frames: 0,
            speed,
            spotify_app,
            settings_open: false,
            popup: popup_setting,
            popup_setting,
            placed: false,
            last_h: 0.0,
            shared: Arc::new(Mutex::new(Shared {
                phase: Phase::Listening,
                progress: 0.0,
                status: "Starting…".into(),
                track: None,
            })),
            stop: Arc::new(AtomicBool::new(false)),
            ctx: cc.egui_ctx.clone(),
        };
        if popup_setting {
            app.start(); // auto-search on launch only when the pop-up setting is on
        } else {
            let mut s = app.shared.lock().unwrap();
            s.phase = Phase::Stopped;
            s.status = "Ready".into();
        }
        app
    }

    fn start(&mut self) {
        self.stop.store(true, Ordering::SeqCst); // stop any previous worker
        self.stop = Arc::new(AtomicBool::new(false));
        {
            let mut s = self.shared.lock().unwrap();
            s.phase = Phase::Listening;
            s.progress = 0.0;
            s.status = "Listening…".into();
            s.track = None;
        }
        let (shared, stop, ctx) = (self.shared.clone(), self.stop.clone(), self.ctx.clone());
        let timing = self.speed.timing();
        let quiet = self.speed == Speed::Fast;
        std::thread::spawn(move || audio::run(shared, stop, ctx, timing, quiet));
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let mut s = self.shared.lock().unwrap();
        if s.phase != Phase::Found {
            s.phase = Phase::Stopped;
            s.status = "Stopped".into();
            s.progress = 0.0;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (phase, status, track) = {
            let s = self.shared.lock().unwrap();
            (s.phase, s.status.clone(), s.track.clone())
        };
        let active = matches!(phase, Phase::Listening | Phase::Identifying);
        if active {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }

        self.frames = self.frames.saturating_add(1);
        if self.popup && self.frames == 12 {
            // Done a few frames in: winit re-applies its own window styles when it first shows the
            // window, which would undo this earlier.
            set_taskbar_button(self.hwnd, false);
        }
        if self.popup {
            // Snap to the top-right corner of the screen once we know the monitor size.
            if !self.placed {
                if let Some(ms) = ui.ctx().input(|i| i.viewport().monitor_size) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(ms.x - POP_W - 16.0, 16.0)));
                    self.placed = true;
                }
                ui.ctx().request_repaint();
            }
            self.popup_ui(ui, phase, &status, &track, active);
            return;
        }

        let used = egui::Frame::new().fill(BG).show(ui, |ui| {
        title_bar(ui, &mut self.settings_open);
        egui::Frame::new().inner_margin(16).show(ui, |ui| {
            if self.settings_open {
                self.settings_ui(ui);
            } else {
            // ---- header ----
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Song finder").size(21.0).strong().color(TEXT));
                    ui.label(RichText::new(&status).size(12.0).color(MUTED));
                });
            });
            ui.add_space(14.0);

            // ---- result / listening ----
            if let Some(t) = &track {
                card(ui, |ui| {
                    ui.label(RichText::new(&t.title).size(18.0).strong().color(TEXT));
                    ui.label(RichText::new(&t.artist).size(13.0).color(MUTED));
                });
                ui.add_space(10.0);
                let q = urlencoding::encode(&format!("{} {}", t.artist, t.title)).into_owned();
                let yt_url = t.youtube.clone().unwrap_or_else(|| format!("https://www.youtube.com/results?search_query={q}"));
                link_row(ui, true, "YouTube", if t.youtube.is_some() { "Open the video" } else { "Search this song" }, || {
                    let _ = webbrowser::open(&yt_url);
                });
                ui.add_space(8.0);
                let sp_app = self.spotify_app;
                link_row(ui, false, "Spotify", if sp_app { "Opens in the Spotify app" } else { "Search this song" }, || open_spotify(&q, sp_app));
                ui.add_space(10.0);
            }
            if listen_button(ui, if track.is_some() { 22.0 } else { 56.0 }, phase).clicked() {
                if active { self.stop() } else { self.start() }
            }

            }
        });
        });
        self.fit(ui.ctx(), FULL_W, used.response.rect.height());
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [BG.r() as f32 / 255.0, BG.g() as f32 / 255.0, BG.b() as f32 / 255.0, 1.0]
    }
}

impl App {
    /// Resize the window so it always hugs its content (no empty strip at the bottom).
    fn fit(&mut self, ctx: &egui::Context, w: f32, h: f32) {
        if (h - self.last_h).abs() > 0.5 {
            self.last_h = h;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w, h.ceil())));
            ctx.request_repaint();
        }
    }

    fn popup_ui(&mut self, ui: &mut egui::Ui, phase: Phase, status: &str, track: &Option<Track>, active: bool) {
        let used = egui::Frame::new()
            .fill(BG)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Music Finder").size(16.0).strong().color(TEXT));
                        ui.label(RichText::new(status).size(11.5).color(MUTED));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if close_button(ui).clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if small_button(ui, "Open app", false).clicked() {
                            self.popup = false;
                            set_taskbar_button(self.hwnd, true);
                            let ctx = ui.ctx();
                            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(FULL_W, FULL_H)));
                            if let Some(ms) = ctx.input(|i| i.viewport().monitor_size) {
                                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                                    (ms.x - FULL_W) / 2.0,
                                    ((ms.y - FULL_H) / 2.0).max(20.0),
                                )));
                            }
                        }
                    });
                });
                ui.add_space(10.0);

                if let Some(t) = track {
                    card(ui, |ui| {
                        ui.label(RichText::new(&t.title).size(16.0).strong().color(TEXT));
                        ui.label(RichText::new(&t.artist).size(12.5).color(MUTED));
                    });
                    ui.add_space(8.0);
                    let q = urlencoding::encode(&format!("{} {}", t.artist, t.title)).into_owned();
                    let sp_app = self.spotify_app;
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 8.0) / 2.0;
                        if link_button(ui, w, true, "YouTube").clicked() {
                            let _ = webbrowser::open(
                                &t.youtube.clone().unwrap_or_else(|| format!("https://www.youtube.com/results?search_query={q}")),
                            );
                        }
                        if link_button(ui, w, false, "Spotify").clicked() {
                            open_spotify(&q, sp_app);
                        }
                    });
                    ui.add_space(8.0);
                }
                if listen_button(ui, if track.is_some() { 18.0 } else { 40.0 }, phase).clicked() {
                    if active { self.stop() } else { self.start() }
                }
            });
        self.fit(ui.ctx(), POP_W, used.response.rect.height());
    }
}

/// The big start/stop button: a card with the animated waveform; click to listen or stop.
fn listen_button(ui: &mut egui::Ui, wave_h: f32, phase: Phase) -> egui::Response {
    let caption = match phase {
        Phase::Stopped => "Tap to listen",
        Phase::Listening => "Listening… tap to stop",
        Phase::Identifying => "Identifying… tap to stop",
        Phase::Found => "Tap to listen again",
    };
    let w = ui.available_width();
    let h = 12.0 + wave_h + 8.0 + 16.0 + 10.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::click());
    let hov = resp.hovered();
    ui.painter().rect(
        rect,
        CornerRadius::same(10),
        if hov { Color32::from_rgb(0x20, 0x20, 0x2a) } else { CARD },
        Stroke::new(1.0, if hov { ACCENT.gamma_multiply(0.6) } else { BORDER }),
        egui::StrokeKind::Inside,
    );
    let inner = egui::Rect::from_min_size(rect.min + Vec2::new(14.0, 12.0), Vec2::new(w - 28.0, wave_h));
    draw_wave(ui, inner, phase);
    ui.painter().text(
        egui::pos2(rect.center().x, rect.bottom() - 17.0),
        egui::Align2::CENTER_CENTER,
        caption,
        egui::FontId::proportional(12.5),
        MUTED,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Animated "listening" waveform (flat when stopped).
fn draw_wave(ui: &egui::Ui, rect: egui::Rect, phase: Phase) {
    let height = rect.height();
    let t = ui.input(|i| i.time) as f32;
    let (n, gap) = (34usize, 4.0f32);
    let bw = (rect.width() - gap * (n as f32 - 1.0)) / n as f32;
    let speed = if phase == Phase::Identifying { 9.0 } else { 4.0 };
    for i in 0..n {
        let x = rect.left() + i as f32 * (bw + gap);
        let f = i as f32;
        let level = match phase {
            Phase::Stopped | Phase::Found => 0.08,
            _ => {
                let a = ((t * speed + f * 0.55).sin() * 0.5 + 0.5) * 0.6;
                let b = ((t * speed * 0.63 + f * 1.3).sin() * 0.5 + 0.5) * 0.4;
                0.12 + 0.88 * (a + b)
            }
        };
        let h = (height * level).max(3.0);
        let color = if matches!(phase, Phase::Stopped | Phase::Found) { TRACK } else { ACCENT.gamma_multiply(0.45 + 0.55 * level) };
        let bar = egui::Rect::from_center_size(egui::pos2(x + bw / 2.0, rect.center().y), Vec2::new(bw, h));
        ui.painter().rect_filled(bar, CornerRadius::same((bw / 2.0) as u8), color);
    }
}

/// Close "X" icon button drawn with lines (the font has no ✕ glyph).
fn close_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::click());
    let fill = if resp.hovered() { Color32::from_rgb(0x2a, 0x2a, 0x36) } else { CARD };
    ui.painter().rect(rect, CornerRadius::same(8), fill, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
    let c = rect.center();
    let s = Stroke::new(1.5, TEXT);
    ui.painter().line_segment([c + Vec2::new(-4.0, -4.0), c + Vec2::new(4.0, 4.0)], s);
    ui.painter().line_segment([c + Vec2::new(-4.0, 4.0), c + Vec2::new(4.0, -4.0)], s);
    resp
}

/// Custom title bar: app mark on the left, centered title, minimize + close on the right.
fn title_bar(ui: &mut egui::Ui, settings_open: &mut bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), egui::Sense::hover());
    // Drag area first, so the buttons added after it sit on top.
    let drag = ui.interact(rect, ui.id().with("titlebar"), egui::Sense::drag());
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    let cy = rect.center().y;
    ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, BORDER));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Music Finder", egui::FontId::proportional(13.0), TEXT);

    // page tabs (Auxer-style icon buttons): Home / Settings. The active page is shown in accent colors.
    nav_button(ui, rect, 0, '\u{E80F}', "Home", !*settings_open, || *settings_open = false);
    nav_button(ui, rect, 1, '\u{E713}', "Settings", *settings_open, || *settings_open = true);

    // window buttons
    let close_r = egui::Rect::from_center_size(egui::pos2(rect.right() - 30.0, cy), Vec2::new(40.0, 28.0));
    let min_r = egui::Rect::from_center_size(egui::pos2(rect.right() - 30.0 - 46.0, cy), Vec2::new(40.0, 28.0));
    let min = ui.interact(min_r, ui.id().with("min"), egui::Sense::click());
    let close = ui.interact(close_r, ui.id().with("close"), egui::Sense::click());
    if min.hovered() {
        ui.painter().rect_filled(min_r, CornerRadius::same(8), Color32::from_rgb(0x24, 0x24, 0x30));
    }
    if close.hovered() {
        ui.painter().rect_filled(close_r, CornerRadius::same(8), Color32::from_rgb(0xc4, 0x2b, 0x1c));
    }
    let mc = min_r.center();
    ui.painter().line_segment([mc + Vec2::new(-5.0, 0.0), mc + Vec2::new(5.0, 0.0)], Stroke::new(1.5, TEXT));
    let cc = close_r.center();
    let s = Stroke::new(1.5, TEXT);
    ui.painter().line_segment([cc + Vec2::new(-5.0, -5.0), cc + Vec2::new(5.0, 5.0)], s);
    ui.painter().line_segment([cc + Vec2::new(-5.0, 5.0), cc + Vec2::new(5.0, -5.0)], s);
    if min.clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
    if close.clicked() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

impl App {
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Settings").size(21.0).strong().color(TEXT));
        ui.label(RichText::new("Changes are saved automatically").size(12.0).color(MUTED));
        ui.add_space(14.0);

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Pop-up on launch").size(14.0).strong().color(TEXT));
                    ui.label(RichText::new("Open as a small pop-up at the top right
and search automatically").size(11.5).color(MUTED));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if toggle(ui, &mut self.popup_setting).changed() {
                        save_settings(self.popup_setting, self.speed, self.spotify_app);
                    }
                });
            });
        });
        ui.add_space(10.0);

        card(ui, |ui| {
            ui.label(RichText::new("Search speed").size(14.0).strong().color(TEXT));
            let desc = match self.speed {
                Speed::Fast => "Around 3 seconds. Shows the song the moment it's found.",
                Speed::Slow => "Around 7 seconds. Listens longer, so it's more accurate.",
            };
            ui.label(RichText::new(desc).size(11.5).color(MUTED));
            ui.add_space(10.0);
            if segmented(ui, &mut self.speed) {
                save_settings(self.popup_setting, self.speed, self.spotify_app);
                let searching = matches!(self.shared.lock().unwrap().phase, Phase::Listening | Phase::Identifying);
                if searching {
                    self.start(); // apply the new speed right away
                }
            }
        });
        ui.add_space(10.0);

        card(ui, |ui| {
            ui.label(RichText::new("Open Spotify links in").size(14.0).strong().color(TEXT));
            ui.label(RichText::new("Spotify app falls back to the browser if it isn't installed.").size(11.5).color(MUTED));
            ui.add_space(10.0);
            if segmented_bool(ui, &mut self.spotify_app, "Browser", "Spotify app") {
                save_settings(self.popup_setting, self.speed, self.spotify_app);
            }
        });
    }
}

/// Two-way segmented control (Fast / Slow). Returns true when the choice changed.
fn segmented(ui: &mut egui::Ui, value: &mut Speed) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(9), BG);
    ui.painter().rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
    let seg_w = rect.width() / 2.0;
    let mut changed = false;
    for (i, (opt, name)) in [(Speed::Fast, "Fast"), (Speed::Slow, "Slow")].into_iter().enumerate() {
        let r = egui::Rect::from_min_size(rect.min + Vec2::new(seg_w * i as f32, 0.0), Vec2::new(seg_w, rect.height())).shrink(3.0);
        let resp = ui.interact(r, ui.id().with(("seg", i)), egui::Sense::click());
        let selected = *value == opt;
        if selected {
            ui.painter().rect_filled(r, CornerRadius::same(7), ACCENT);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(7), Color32::from_rgb(0x24, 0x24, 0x30));
        }
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(13.0), if selected { Color32::WHITE } else { MUTED });
        if resp.clicked() && !selected {
            *value = opt;
            changed = true;
        }
    }
    changed
}

/// Icon tab button in the title bar (32x30, rounded 6) using the Segoe Fluent Icons glyph font.
fn nav_button(ui: &mut egui::Ui, bar: egui::Rect, index: usize, glyph: char, tip: &str, active: bool, on_click: impl FnOnce()) {
    let r = egui::Rect::from_min_size(
        egui::pos2(bar.left() + 12.0 + index as f32 * 38.0, bar.center().y - 15.0),
        Vec2::new(32.0, 30.0),
    );
    let resp = ui.interact(r, ui.id().with(("nav", index)), egui::Sense::click()).on_hover_text(tip);
    let (bg, fg) = if active {
        (Some(ACCENT_SOFT), ACCENT_TEXT)
    } else if resp.hovered() {
        (Some(HOVER), TEXT)
    } else {
        (None, MUTED_ICON)
    };
    if let Some(bg) = bg {
        ui.painter().rect_filled(r, CornerRadius::same(6), bg);
    }
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::new(15.0, FontFamily::Name("icons".into())),
        fg,
    );
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        on_click();
    }
}

/// True if Windows has a handler registered for `spotify:` links (i.e. the desktop app is installed).
fn spotify_app_installed() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg")
        .args(["query", r"HKCR\spotify\shell\open\command"])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Opens the song on Spotify: in the desktop app via the Windows `spotify:` protocol handler
/// (NOT through the browser crate, which would launch the default browser), or in the web player.
/// Falls back to the web player if the app isn't installed.
fn open_spotify(q_encoded: &str, use_app: bool) {
    use std::os::windows::process::CommandExt;
    if use_app && spotify_app_installed() {
        let uri = format!("spotify:search:{q_encoded}");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "start", "", &uri])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return;
        }
    }
    let _ = webbrowser::open(&format!("https://open.spotify.com/search/{q_encoded}"));
}

/// Two-way segmented control (Browser / Spotify app). Returns true when the choice changed.
fn segmented_bool(ui: &mut egui::Ui, value: &mut bool, off: &str, on: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(9), BG);
    ui.painter().rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
    let seg_w = rect.width() / 2.0;
    let mut changed = false;
    for (i, (opt, name)) in [(false, off), (true, on)].into_iter().enumerate() {
        let r = egui::Rect::from_min_size(rect.min + Vec2::new(seg_w * i as f32, 0.0), Vec2::new(seg_w, rect.height())).shrink(3.0);
        let resp = ui.interact(r, ui.id().with(("segb", i)), egui::Sense::click());
        let selected = *value == opt;
        if selected {
            ui.painter().rect_filled(r, CornerRadius::same(7), ACCENT);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(7), Color32::from_rgb(0x24, 0x24, 0x30));
        }
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(13.0), if selected { Color32::WHITE } else { MUTED });
        if resp.clicked() && !selected {
            *value = opt;
            changed = true;
        }
    }
    changed
}

fn small_button(ui: &mut egui::Ui, label: &str, primary: bool) -> egui::Response {
    let (fill, stroke) = if primary { (ACCENT, Stroke::NONE) } else { (CARD, Stroke::new(1.0, BORDER)) };
    ui.add(
        egui::Button::new(RichText::new(label).size(12.0).strong().color(TEXT))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(8)
            .min_size(Vec2::new(0.0, 26.0)),
    )
}

fn toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(40.0, 22.0), egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(11), if *on { ACCENT } else { TRACK });
    let x = if *on { rect.right() - 11.0 } else { rect.left() + 11.0 };
    p.circle_filled(egui::pos2(x, rect.center().y), 8.0, Color32::WHITE);
    resp
}

// ---------- widgets ----------

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
}

fn pill_button(ui: &mut egui::Ui, label: &str, primary: bool) -> egui::Response {
    let (fill, stroke) = if primary { (ACCENT, Stroke::NONE) } else { (CARD, Stroke::new(1.0, BORDER)) };
    ui.add(
        egui::Button::new(RichText::new(label).size(13.0).strong().color(TEXT))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(9)
            .min_size(Vec2::new(78.0, 34.0)),
    )
}

/// Monochrome YouTube / Spotify glyphs, drawn with shapes (no font or image needed).
fn brand_icon(p: &egui::Painter, c: egui::Pos2, youtube: bool, fg: Color32, cut: Color32) {
    if youtube {
        p.rect_filled(egui::Rect::from_center_size(c, Vec2::new(22.0, 15.0)), CornerRadius::same(4), fg);
        p.add(egui::Shape::convex_polygon(
            vec![c + Vec2::new(-2.5, -3.8), c + Vec2::new(-2.5, 3.8), c + Vec2::new(4.0, 0.0)],
            cut,
            Stroke::NONE,
        ));
    } else {
        p.circle_filled(c, 10.5, fg);
        for (i, w) in [13.0f32, 10.5, 7.5].iter().enumerate() {
            let y = c.y - 3.6 + i as f32 * 3.6;
            p.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
                [egui::pos2(c.x - w / 2.0, y + 1.3), egui::pos2(c.x, y - 1.8), egui::pos2(c.x + w / 2.0, y + 1.3)],
                false,
                Color32::TRANSPARENT,
                Stroke::new(1.8, cut),
            ));
        }
    }
}

/// Neutral button with a brand icon on the left.
fn link_button(ui: &mut egui::Ui, width: f32, youtube: bool, label: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 36.0), egui::Sense::click());
    let fill = if resp.hovered() { Color32::from_rgb(0x24, 0x24, 0x30) } else { CARD };
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(9), fill, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
    let galley = p.layout_no_wrap(label.into(), egui::FontId::proportional(13.0), TEXT);
    let total = 24.0 + 8.0 + galley.size().x;
    let x0 = rect.center().x - total / 2.0;
    brand_icon(p, egui::pos2(x0 + 12.0, rect.center().y), youtube, TEXT, fill);
    p.galley(egui::pos2(x0 + 32.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn link_row(ui: &mut egui::Ui, youtube: bool, name: &str, sub: &str, on_open: impl FnOnce()) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), egui::Sense::hover());
            brand_icon(ui.painter(), rect.center(), youtube, TEXT, CARD);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(name).size(14.0).strong().color(TEXT));
                ui.label(RichText::new(sub).size(11.5).color(MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill_button(ui, "Open", false).clicked() {
                    on_open();
                }
            });
        });
    });
}

/// Native Windows 11 window styling (what Auxer does through DWM): rounded corners, dark mode,
/// and no system border line. Shadow is already provided for undecorated windows by winit.
fn style_native_window(cc: &eframe::CreationContext<'_>) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const core::ffi::c_void, size: u32) -> i32;
    }
    let Ok(handle) = cc.window_handle() else { return 0 };
    let RawWindowHandle::Win32(w) = handle.as_raw() else { return 0 };
    let hwnd = w.hwnd.get();
    let set = |attr: u32, value: i32| unsafe {
        DwmSetWindowAttribute(hwnd, attr, &value as *const i32 as *const _, 4);
    };
    set(20, 1); // DWMWA_USE_IMMERSIVE_DARK_MODE
    set(33, 2); // DWMWA_WINDOW_CORNER_PREFERENCE = round
    set(34, 0xFFFF_FFFEu32 as i32); // DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE (no border line)
    hwnd
}

/// Show or hide the window's taskbar / Alt+Tab entry (pop-up = tool window, full app = normal window).
fn set_taskbar_button(hwnd: isize, show: bool) {
    if hwnd == 0 {
        return;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    }
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x80;
    const WS_EX_APPWINDOW: isize = 0x4_0000;
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let ex = if show { (ex & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW } else { (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        // The shell only re-reads the style when the window is hidden and shown again.
        ShowWindow(hwnd, 0);
        ShowWindow(hwnd, 5);
    }
}

fn setup_style(ctx: &egui::Context) {
    // Segoe UI for text; Segoe Fluent Icons (Win11) / Segoe MDL2 Assets (Win10) for the title-bar tab icons.
    let mut fonts = FontDefinitions::default();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(bytes)));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "segoe".into());
    }
    let icon_bytes = std::fs::read(r"C:\Windows\Fonts\SegoeIcons.ttf").or_else(|_| std::fs::read(r"C:\Windows\Fonts\segmdl2.ttf"));
    if let Ok(bytes) = icon_bytes {
        fonts.font_data.insert("icons".into(), Arc::new(FontData::from_owned(bytes)));
        fonts.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    } else {
        fonts.families.insert(FontFamily::Name("icons".into()), vec![]);
    }
    ctx.set_fonts(fonts);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = BG;
    ctx.set_visuals(v);
}

fn main() -> eframe::Result {
    let popup = load_popup_setting();
    let vp = egui::ViewportBuilder::default().with_resizable(false).with_title("Music Finder");
    let vp = if popup {
        // Compact, borderless, always-on-top; snapped to the top-right on the first frame.
        vp.with_inner_size([POP_W, POP_H])
            .with_decorations(false)
            .with_always_on_top()
            .with_position([1000.0, 16.0])
    } else {
        vp.with_inner_size([FULL_W, FULL_H]).with_decorations(false)
    };
    let options = eframe::NativeOptions { viewport: vp, ..Default::default() };
    eframe::run_native("Music Finder", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
