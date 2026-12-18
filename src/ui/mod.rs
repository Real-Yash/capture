use crate::backend::display;
use crate::backend::RecorderManager;
use crate::config::{AppConfig, CaptureMode};
use crate::control;
use anyhow::Result;
use gtk4::prelude::*;
use gtk4::{
    glib, Align, Box as GtkBox, Button, DropDown, Entry, Grid, Label, Orientation, ScrolledWindow,
    SpinButton, Switch,
};
use libadwaita as adw;
use libadwaita::prelude::*;
use parking_lot::Mutex;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

pub fn run(config: AppConfig) -> Result<()> {
    let app = adw::Application::builder()
        .application_id("dev.capture.ScreenRecorder")
        .build();

    let config = Arc::new(Mutex::new(config));
    app.connect_activate(move |app| {
        build_ui(app, config.clone());
    });

    // Run with no args so clap doesn't conflict.
    let empty: [&str; 0] = [];
    app.run_with_args(&empty);
    Ok(())
}

#[derive(Clone)]
struct Choice {
    ids: Rc<Vec<String>>,
}

fn make_dropdown(items: &[(&str, &str)]) -> (DropDown, Choice) {
    let labels: Vec<&str> = items.iter().map(|(_, l)| *l).collect();
    let ids: Vec<String> = items.iter().map(|(id, _)| id.to_string()).collect();
    let dd = DropDown::from_strings(&labels);
    (dd, Choice { ids: Rc::new(ids) })
}

fn dropdown_selected_id(dd: &DropDown, choice: &Choice) -> Option<String> {
    let idx = dd.selected();
    if idx == gtk4::INVALID_LIST_POSITION {
        return None;
    }
    choice.ids.get(idx as usize).cloned()
}

fn dropdown_set_id(dd: &DropDown, choice: &Choice, id: &str) {
    if let Some((idx, _)) = choice.ids.iter().enumerate().find(|(_, v)| v.as_str() == id) {
        dd.set_selected(idx as u32);
    }
}

fn build_ui(app: &adw::Application, config: Arc<Mutex<AppConfig>>) {
    let manager = Arc::new(RecorderManager::new());

    // Start control socket so WM keybinds / CLI can control the running UI.
    let control_config = config.clone();
    if let Err(e) = control::start_control_server(manager.clone(), control_config) {
        tracing::warn!("failed to start control socket: {e}");
    }
    // Start global shortcut listener (reads configured shortcuts; best-effort X11 grab).
    let shortcuts_config = config.clone();
    if let Err(e) = crate::shortcuts::start_x11_listener(manager.clone(), shortcuts_config) {
        tracing::warn!("failed to start global shortcut listener: {e}");
    }

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Capture")
        .default_width(760)
        .default_height(720)
        .build();

    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("Capture", "Linux screen recorder");
    header.set_title_widget(Some(&title));

    let root = GtkBox::new(Orientation::Vertical, 0);
    root.append(&header);

    let scroll = ScrolledWindow::builder().vexpand(true).hexpand(true).build();
    let content = GtkBox::new(Orientation::Vertical, 16);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);

    // Status card
    let status_frame = GtkBox::new(Orientation::Vertical, 8);
    status_frame.add_css_class("card");
    status_frame.set_margin_top(4);
    status_frame.set_margin_bottom(4);
    status_frame.set_margin_start(4);
    status_frame.set_margin_end(4);

    let status_label = Label::new(Some("Idle"));
    status_label.add_css_class("title-1");
    status_label.set_halign(Align::Start);
    let status_detail = Label::new(Some("Ready to record."));
    status_detail.set_halign(Align::Start);
    status_detail.set_wrap(true);
    status_detail.add_css_class("dim-label");
    let session_label = Label::new(Some(&format!(
        "Session: {} | Backend: ffmpeg",
        display::session_type()
    )));
    session_label.set_halign(Align::Start);
    session_label.add_css_class("dim-label");

    let status_inner = GtkBox::new(Orientation::Vertical, 6);
    status_inner.set_margin_top(16);
    status_inner.set_margin_bottom(16);
    status_inner.set_margin_start(16);
    status_inner.set_margin_end(16);
    status_inner.append(&status_label);
    status_inner.append(&status_detail);
    status_inner.append(&session_label);
    status_frame.append(&status_inner);
    content.append(&status_frame);

    // Controls
    let controls = GtkBox::new(Orientation::Horizontal, 8);
    controls.set_halign(Align::Start);
    let btn_start = Button::with_label("Start (Ctrl+R)");
    btn_start.add_css_class("suggested-action");
    let btn_pause = Button::with_label("Pause (Ctrl+P)");
    let btn_resume = Button::with_label("Resume (Ctrl+Shift+P)");
    let btn_stop = Button::with_label("Stop (Ctrl+S)");
    btn_stop.add_css_class("destructive-action");
    controls.append(&btn_start);
    controls.append(&btn_pause);
    controls.append(&btn_resume);
    controls.append(&btn_stop);
    content.append(&controls);

    // Settings grid
    let grid = Grid::builder().row_spacing(10).column_spacing(12).build();

    let mut row = 0;
    let mode_label = Label::new(Some("Capture mode"));
    mode_label.set_halign(Align::Start);
    let mode_items: Vec<(&str, &str)> = CaptureMode::all()
        .iter()
        .map(|m| (mode_key(m), m.label()))
        .collect();
    let (mode_combo, mode_choice) = make_dropdown(&mode_items);
    let current_mode = config.lock().capture.mode.clone();
    dropdown_set_id(&mode_combo, &mode_choice, mode_key(&current_mode));
    grid.attach(&mode_label, 0, row, 1, 1);
    grid.attach(&mode_combo, 1, row, 1, 1);
    row += 1;

    let display_label = Label::new(Some("Display target"));
    display_label.set_halign(Align::Start);
    let mut display_items: Vec<(String, String)> = vec![("auto".to_string(), "Auto / Primary".to_string())];
    for d in display::list_displays() {
        display_items.push((d.name.clone(), d.label()));
    }
    let display_refs: Vec<(&str, &str)> = display_items
        .iter()
        .map(|(id, label)| (id.as_str(), label.as_str()))
        .collect();
    let (display_combo, display_choice) = make_dropdown(&display_refs);
    dropdown_set_id(&display_combo, &display_choice, "auto");
    grid.attach(&display_label, 0, row, 1, 1);
    grid.attach(&display_combo, 1, row, 1, 1);
    row += 1;

    let region_label = Label::new(Some("Region (x,y,w,h)"));
    region_label.set_halign(Align::Start);
    let region_entry = Entry::new();
    region_entry.set_placeholder_text(Some("e.g. 100,100,1280,720 (X11)"));
    if let Some(r) = &config.lock().capture.region {
        region_entry.set_text(r);
    }
    grid.attach(&region_label, 0, row, 1, 1);
    grid.attach(&region_entry, 1, row, 1, 1);
    row += 1;

    let app_label = Label::new(Some("App/window target"));
    app_label.set_halign(Align::Start);
    let app_entry = Entry::new();
    app_entry.set_placeholder_text(Some("Window name/class/0xid (X11) or leave for portal picker"));
    if let Some(a) = &config.lock().capture.app_target {
        app_entry.set_text(a);
    }
    grid.attach(&app_label, 0, row, 1, 1);
    grid.attach(&app_entry, 1, row, 1, 1);
    row += 1;

    let res_label = Label::new(Some("Resolution"));
    res_label.set_halign(Align::Start);
    let (res_combo, res_choice) = make_dropdown(&[
        ("source", "source"),
        ("3840x2160", "3840x2160"),
        ("2560x1440", "2560x1440"),
        ("1920x1080", "1920x1080"),
        ("1280x720", "1280x720"),
    ]);
    dropdown_set_id(&res_combo, &res_choice, &config.lock().capture.resolution);
    grid.attach(&res_label, 0, row, 1, 1);
    grid.attach(&res_combo, 1, row, 1, 1);
    row += 1;

    let fps_label = Label::new(Some("FPS"));
    fps_label.set_halign(Align::Start);
    let fps_spin = SpinButton::with_range(5.0, 240.0, 1.0);
    fps_spin.set_value(config.lock().capture.fps as f64);
    grid.attach(&fps_label, 0, row, 1, 1);
    grid.attach(&fps_spin, 1, row, 1, 1);
    row += 1;

    let enc_label = Label::new(Some("Encoder"));
    enc_label.set_halign(Align::Start);
    let (enc_combo, enc_choice) = make_dropdown(&[
        ("auto", "auto"),
        ("h264", "h264"),
        ("h264_vaapi", "h264_vaapi"),
        ("h264_nvenc", "h264_nvenc"),
        ("vp9", "vp9"),
        ("av1", "av1"),
    ]);
    dropdown_set_id(&enc_combo, &enc_choice, &config.lock().capture.encoder);
    grid.attach(&enc_label, 0, row, 1, 1);
    grid.attach(&enc_combo, 1, row, 1, 1);
    row += 1;

    let preset_label = Label::new(Some("Quality preset"));
    preset_label.set_halign(Align::Start);
    let (preset_combo, preset_choice) = make_dropdown(&[
        ("performance", "performance"),
        ("balanced", "balanced"),
        ("quality", "quality"),
        ("lossless", "lossless"),
    ]);
    dropdown_set_id(&preset_combo, &preset_choice, &config.lock().capture.preset);
    grid.attach(&preset_label, 0, row, 1, 1);
    grid.attach(&preset_combo, 1, row, 1, 1);
    row += 1;

    let br_label = Label::new(Some("Bitrate (kbps, 0=auto)"));
    br_label.set_halign(Align::Start);
    let br_spin = SpinButton::with_range(0.0, 200000.0, 500.0);
    br_spin.set_value(config.lock().capture.bitrate_kbps as f64);
    grid.attach(&br_label, 0, row, 1, 1);
    grid.attach(&br_spin, 1, row, 1, 1);
    row += 1;

    let fmt_label = Label::new(Some("Format"));
    fmt_label.set_halign(Align::Start);
    let (fmt_combo, fmt_choice) = make_dropdown(&[
        ("mp4", "mp4"),
        ("mkv", "mkv"),
        ("webm", "webm"),
    ]);
    dropdown_set_id(&fmt_combo, &fmt_choice, &config.lock().capture.format);
    grid.attach(&fmt_label, 0, row, 1, 1);
    grid.attach(&fmt_combo, 1, row, 1, 1);
    row += 1;

    let sys_label = Label::new(Some("System audio"));
    sys_label.set_halign(Align::Start);
    let sys_switch = Switch::new();
    sys_switch.set_active(config.lock().audio.system_audio);
    sys_switch.set_halign(Align::Start);
    grid.attach(&sys_label, 0, row, 1, 1);
    grid.attach(&sys_switch, 1, row, 1, 1);
    row += 1;

    let mic_label = Label::new(Some("Microphone"));
    mic_label.set_halign(Align::Start);
    let mic_switch = Switch::new();
    mic_switch.set_active(config.lock().audio.microphone);
    mic_switch.set_halign(Align::Start);
    grid.attach(&mic_label, 0, row, 1, 1);
    grid.attach(&mic_switch, 1, row, 1, 1);
    row += 1;

    let out_label = Label::new(Some("Output directory"));
    out_label.set_halign(Align::Start);
    let out_entry = Entry::new();
    out_entry.set_hexpand(true);
    out_entry.set_text(&config.lock().output.directory);
    grid.attach(&out_label, 0, row, 1, 1);
    grid.attach(&out_entry, 1, row, 1, 1);
    row += 1;

    let name_label = Label::new(Some("Filename pattern"));
    name_label.set_halign(Align::Start);
    let name_entry = Entry::new();
    name_entry.set_text(&config.lock().output.filename_pattern);
    grid.attach(&name_label, 0, row, 1, 1);
    grid.attach(&name_entry, 1, row, 1, 1);
    row += 1;

    let cursor_label = Label::new(Some("Show cursor"));
    cursor_label.set_halign(Align::Start);
    let cursor_switch = Switch::new();
    cursor_switch.set_active(config.lock().capture.show_cursor);
    cursor_switch.set_halign(Align::Start);
    grid.attach(&cursor_label, 0, row, 1, 1);
    grid.attach(&cursor_switch, 1, row, 1, 1);

    content.append(&grid);

    // Shortcut / help info
    let help = Label::new(None);
    help.set_halign(Align::Start);
    help.set_wrap(true);
    help.add_css_class("dim-label");
    let sock = control::control_socket_path();
    help.set_text(&format!(
        "Keyboard-first controls:\n\
         - In app: Ctrl+R toggle, Ctrl+P pause, Ctrl+Shift+P resume, Ctrl+S stop, Ctrl+Q quit\n\
         - Global/WM: bind your desktop shortcuts to `capture toggle`, `capture start`, `capture stop`, `capture pause`, `capture resume`\n\
         - Control socket: {}\n\
         - Wayland capture uses the native xdg-desktop-portal picker. X11 capture uses ffmpeg x11grab.\n\
         - Pause/resume is implemented via process control (SIGSTOP/SIGCONT) for reliable low-overhead pausing.",
        sock.display()
    ));
    content.append(&help);

    // Save config button
    let save_row = GtkBox::new(Orientation::Horizontal, 8);
    let btn_save = Button::with_label("Save settings");
    let save_status = Label::new(Some(""));
    save_status.add_css_class("dim-label");
    save_row.append(&btn_save);
    save_row.append(&save_status);
    content.append(&save_row);

    scroll.set_child(Some(&content));
    root.append(&scroll);
    window.set_content(Some(&root));

    // Wire actions
    let state = Rc::new(UiState {
        manager: manager.clone(),
        config: config.clone(),
        status_label,
        status_detail,
        mode_combo,
        mode_choice,
        display_combo,
        display_choice,
        region_entry,
        app_entry,
        res_combo,
        res_choice,
        fps_spin,
        enc_combo,
        enc_choice,
        preset_combo,
        preset_choice,
        br_spin,
        fmt_combo,
        fmt_choice,
        sys_switch,
        mic_switch,
        out_entry,
        name_entry,
        cursor_switch,
        save_status,
    });

    {
        let s = state.clone();
        btn_start.connect_clicked(move |_| {
            s.sync_config_from_ui();
            let cfg = s.config.lock().clone();
            s.set_status("Starting...", "Requesting capture source / opening portal picker...");
            // Run on main thread: portal dialog is modal anyway; keeps code simple and GTK-safe.
            match s.manager.start(&cfg) {
                Ok(path) => s.set_status("Recording", &format!("Output: {}", path.display())),
                Err(e) => s.set_status("Failed", &format!("{e}")),
            }
        });
    }
    {
        let s = state.clone();
        btn_stop.connect_clicked(move |_| match s.manager.stop() {
            Ok(Some(path)) => s.set_status("Idle", &format!("Saved: {}", path.display())),
            Ok(None) => s.set_status("Idle", "Stopped."),
            Err(e) => s.set_status("Error", &format!("{e}")),
        });
    }
    {
        let s = state.clone();
        btn_pause.connect_clicked(move |_| match s.manager.pause() {
            Ok(()) => s.set_status("Paused", "Recording paused."),
            Err(e) => s.set_status("Error", &format!("{e}")),
        });
    }
    {
        let s = state.clone();
        btn_resume.connect_clicked(move |_| match s.manager.resume() {
            Ok(()) => s.set_status("Recording", "Recording resumed."),
            Err(e) => s.set_status("Error", &format!("{e}")),
        });
    }
    {
        let s = state.clone();
        btn_save.connect_clicked(move |_| {
            s.sync_config_from_ui();
            match s.config.lock().save() {
                Ok(path) => s
                    .save_status
                    .set_text(&format!("Saved: {}", path.display())),
                Err(e) => s.save_status.set_text(&format!("Save failed: {e}")),
            }
        });
    }

    // Keyboard shortcuts (in-app, keyboard-first)
    let key_controller = gtk4::EventControllerKey::new();
    {
        let s = state.clone();
        let window_weak = window.downgrade();
        key_controller.connect_key_pressed(move |_, key, _code, modifier| {
            use gtk4::gdk;
            let ctrl = modifier.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = modifier.contains(gdk::ModifierType::SHIFT_MASK);
            if ctrl && !shift && key == gdk::Key::r {
                s.sync_config_from_ui();
                let cfg = s.config.lock().clone();
                let st = s.manager.status().state;
                match s.manager.toggle(&cfg) {
                    Ok(crate::backend::ffmpeg::ToggleResult::Started(p)) => {
                        s.set_status("Recording", &format!("Output: {}", p.display()))
                    }
                    Ok(crate::backend::ffmpeg::ToggleResult::Stopped(Some(p))) => {
                        s.set_status("Idle", &format!("Saved: {}", p.display()))
                    }
                    Ok(crate::backend::ffmpeg::ToggleResult::Stopped(None)) => {
                        s.set_status("Idle", "Stopped.")
                    }
                    Err(e) => s.set_status("Error", &format!("{} (state was {})", e, st)),
                }
                return glib::Propagation::Stop;
            }
            if ctrl && !shift && key == gdk::Key::p {
                match s.manager.pause() {
                    Ok(()) => s.set_status("Paused", "Recording paused."),
                    Err(e) => s.set_status("Error", &format!("{e}")),
                }
                return glib::Propagation::Stop;
            }
            if ctrl && shift && (key == gdk::Key::P || key == gdk::Key::p) {
                match s.manager.resume() {
                    Ok(()) => s.set_status("Recording", "Recording resumed."),
                    Err(e) => s.set_status("Error", &format!("{e}")),
                }
                return glib::Propagation::Stop;
            }
            if ctrl && !shift && key == gdk::Key::s {
                match s.manager.stop() {
                    Ok(Some(p)) => s.set_status("Idle", &format!("Saved: {}", p.display())),
                    Ok(None) => s.set_status("Idle", "Stopped."),
                    Err(e) => s.set_status("Error", &format!("{e}")),
                }
                return glib::Propagation::Stop;
            }
            if ctrl && !shift && key == gdk::Key::q {
                if let Some(w) = window_weak.upgrade() {
                    w.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    window.add_controller(key_controller);

    // Periodic status refresh
    {
        let s = state.clone();
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let st = s.manager.status();
            let detail = match (&st.output_path, &st.message) {
                (Some(p), Some(m)) => format!("{m}\n{p}"),
                (Some(p), None) => p.clone(),
                (None, Some(m)) => m.clone(),
                (None, None) => "Ready to record.".to_string(),
            };
            let elapsed = if st.elapsed_seconds > 0 {
                format!(" | {}s", st.elapsed_seconds)
            } else {
                String::new()
            };
            s.status_label.set_text(&format!("{}{}", st.state, elapsed));
            s.status_detail.set_text(&detail);
            glib::ControlFlow::Continue
        });
    }

    // Cleanup socket on close
    {
        let manager = manager.clone();
        window.connect_close_request(move |_| {
            let _ = manager.stop();
            let sock = control::control_socket_path();
            let _ = std::fs::remove_file(sock);
            glib::Propagation::Proceed
        });
    }

    window.present();
}

struct UiState {
    manager: Arc<RecorderManager>,
    config: Arc<Mutex<AppConfig>>,
    status_label: Label,
    status_detail: Label,
    mode_combo: DropDown,
    mode_choice: Choice,
    display_combo: DropDown,
    display_choice: Choice,
    region_entry: Entry,
    app_entry: Entry,
    res_combo: DropDown,
    res_choice: Choice,
    fps_spin: SpinButton,
    enc_combo: DropDown,
    enc_choice: Choice,
    preset_combo: DropDown,
    preset_choice: Choice,
    br_spin: SpinButton,
    fmt_combo: DropDown,
    fmt_choice: Choice,
    sys_switch: Switch,
    mic_switch: Switch,
    out_entry: Entry,
    name_entry: Entry,
    cursor_switch: Switch,
    save_status: Label,
}

impl UiState {
    fn set_status(&self, title: &str, detail: &str) {
        self.status_label.set_text(title);
        self.status_detail.set_text(detail);
    }

    fn sync_config_from_ui(&self) {
        let mut cfg = self.config.lock();
        if let Some(id) = dropdown_selected_id(&self.mode_combo, &self.mode_choice) {
            cfg.capture.mode = mode_from_key(&id);
        }
        if let Some(id) = dropdown_selected_id(&self.display_combo, &self.display_choice) {
            if id == "auto" {
                cfg.capture.display_target = None;
            } else {
                cfg.capture.display_target = Some(id);
            }
        }
        let region = self.region_entry.text().to_string();
        cfg.capture.region = if region.trim().is_empty() {
            None
        } else {
            Some(region)
        };
        let app = self.app_entry.text().to_string();
        cfg.capture.app_target = if app.trim().is_empty() { None } else { Some(app) };
        if let Some(id) = dropdown_selected_id(&self.res_combo, &self.res_choice) {
            cfg.capture.resolution = id;
        }
        cfg.capture.fps = self.fps_spin.value() as u32;
        if let Some(id) = dropdown_selected_id(&self.enc_combo, &self.enc_choice) {
            cfg.capture.encoder = id;
        }
        if let Some(id) = dropdown_selected_id(&self.preset_combo, &self.preset_choice) {
            cfg.capture.preset = id;
        }
        cfg.capture.bitrate_kbps = self.br_spin.value() as u32;
        if let Some(id) = dropdown_selected_id(&self.fmt_combo, &self.fmt_choice) {
            cfg.capture.format = id;
        }
        cfg.audio.system_audio = self.sys_switch.is_active();
        cfg.audio.microphone = self.mic_switch.is_active();
        cfg.output.directory = self.out_entry.text().to_string();
        cfg.output.filename_pattern = self.name_entry.text().to_string();
        cfg.capture.show_cursor = self.cursor_switch.is_active();
    }
}

fn mode_key(mode: &CaptureMode) -> &'static str {
    match mode {
        CaptureMode::Fullscreen => "fullscreen",
        CaptureMode::AllDisplays => "all_displays",
        CaptureMode::Display => "display",
        CaptureMode::Region => "region",
        CaptureMode::Workspace => "workspace",
        CaptureMode::Application => "application",
        CaptureMode::Applications => "applications",
    }
}

fn mode_from_key(key: &str) -> CaptureMode {
    match key {
        "all_displays" => CaptureMode::AllDisplays,
        "display" => CaptureMode::Display,
        "region" => CaptureMode::Region,
        "workspace" => CaptureMode::Workspace,
        "application" => CaptureMode::Application,
        "applications" => CaptureMode::Applications,
        _ => CaptureMode::Fullscreen,
    }
}
