mod preferences;

use crate::backend::display;
use crate::backend::ffmpeg::ToggleResult;
use crate::backend::state::RecordingState;
use crate::backend::RecorderManager;
use crate::config::{AppConfig, CaptureMode};
use crate::control;
use anyhow::Result;
use gtk4::prelude::*;
use gtk4::{gio, glib, Align, Box as GtkBox, Button, Image, Justification, Label, Orientation};
use libadwaita as adw;
use libadwaita::prelude::*;
use parking_lot::Mutex;
use std::cell::RefCell;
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
pub(crate) struct Choice {
    pub(crate) ids: Rc<Vec<String>>,
}

pub(crate) fn combo_row(
    title: &str,
    items: &[(&str, &str)],
    current: &str,
) -> (adw::ComboRow, Choice) {
    let labels: Vec<&str> = items.iter().map(|(_, label)| *label).collect();
    let ids: Vec<String> = items.iter().map(|(id, _)| id.to_string()).collect();
    let model = gtk4::StringList::new(&labels);
    let row = adw::ComboRow::builder().title(title).model(&model).build();
    let choice = Choice {
        ids: Rc::new(ids),
    };
    if let Some((idx, _)) = choice
        .ids
        .iter()
        .enumerate()
        .find(|(_, id)| id.as_str() == current)
    {
        row.set_selected(idx as u32);
    }
    (row, choice)
}

pub(crate) fn choice_id(row: &adw::ComboRow, choice: &Choice) -> Option<String> {
    let idx = row.selected();
    if idx == gtk4::INVALID_LIST_POSITION {
        return None;
    }
    choice.ids.get(idx as usize).cloned()
}

pub(crate) fn save_config(config: &Arc<Mutex<AppConfig>>) {
    if let Err(e) = config.lock().save() {
        tracing::warn!("failed to save config: {e}");
    }
}

fn build_ui(app: &adw::Application, config: Arc<Mutex<AppConfig>>) {
    let manager = Arc::new(RecorderManager::new());

    // Start control socket so WM keybinds / CLI can control the running UI.
    if let Err(e) = control::start_control_server(manager.clone(), config.clone()) {
        tracing::warn!("failed to start control socket: {e}");
    }
    // Start global shortcut listener (reads configured shortcuts; best-effort X11 grab).
    if let Err(e) = crate::shortcuts::start_x11_listener(manager.clone(), config.clone()) {
        tracing::warn!("failed to start global shortcut listener: {e}");
    }

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Capture Lite")
        .default_width(460)
        .default_height(560)
        .build();

    let header = adw::HeaderBar::new();

    let menu = gio::Menu::new();
    let menu_section = gio::Menu::new();
    menu_section.append(Some("Preferences"), Some("win.preferences"));
    menu_section.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
    menu.append_section(None, &menu_section);

    let menu_button = gtk4::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .tooltip_text("Main Menu")
        .build();
    header.pack_end(&menu_button);

    let cfg = config.lock().clone();

    // Main content
    let main_box = GtkBox::new(Orientation::Vertical, 24);
    main_box.set_halign(Align::Center);
    main_box.set_valign(Align::Center);
    main_box.set_vexpand(true);
    main_box.set_width_request(380);
    main_box.set_margin_top(24);
    main_box.set_margin_bottom(32);
    main_box.set_margin_start(24);
    main_box.set_margin_end(24);

    // Status block
    let status_box = GtkBox::new(Orientation::Vertical, 8);
    status_box.set_halign(Align::Center);

    let status_icon = Image::from_icon_name("media-record-symbolic");
    status_icon.set_pixel_size(56);
    status_icon.set_halign(Align::Center);
    status_icon.add_css_class("dim-label");

    let status_title = Label::new(Some("Ready to record"));
    status_title.add_css_class("title-2");
    status_title.set_halign(Align::Center);

    let status_detail = Label::new(Some("Choose what to capture, then press Start."));
    status_detail.add_css_class("dim-label");
    status_detail.set_halign(Align::Center);
    status_detail.set_justify(Justification::Center);
    status_detail.set_wrap(true);
    status_detail.set_max_width_chars(48);

    status_box.append(&status_icon);
    status_box.append(&status_title);
    status_box.append(&status_detail);
    main_box.append(&status_box);

    // Capture settings
    let group = adw::PreferencesGroup::new();

    let mode_items: Vec<(&str, &str)> = CaptureMode::all()
        .iter()
        .map(|m| (mode_key(m), m.label()))
        .collect();
    let (mode_row, mode_choice) = combo_row(
        "Capture mode",
        &mode_items,
        mode_key(&cfg.capture.mode),
    );
    group.add(&mode_row);

    let mut display_items: Vec<(String, String)> = vec![(
        "auto".to_string(),
        "Primary display".to_string(),
    )];
    for d in display::list_displays() {
        display_items.push((d.name.clone(), d.label()));
    }
    let display_refs: Vec<(&str, &str)> = display_items
        .iter()
        .map(|(id, label)| (id.as_str(), label.as_str()))
        .collect();
    let current_display = cfg
        .capture
        .display_target
        .clone()
        .unwrap_or_else(|| "auto".to_string());
    let (display_row, display_choice) = combo_row("Display", &display_refs, &current_display);
    if !display_choice.ids.iter().any(|id| id == &current_display) {
        display_row.set_selected(0);
    }
    group.add(&display_row);

    let region_row = adw::EntryRow::builder()
        .title("Region (x, y, width, height)")
        .text(cfg.capture.region.clone().unwrap_or_default())
        .build();
    group.add(&region_row);

    let app_row = adw::EntryRow::builder()
        .title("Application")
        .text(cfg.capture.app_target.clone().unwrap_or_default())
        .build();
    group.add(&app_row);

    main_box.append(&group);

    // Controls
    let controls = GtkBox::new(Orientation::Horizontal, 12);
    controls.set_halign(Align::Center);

    let (btn_start, _start_icon, _start_label) = icon_button(
        "Start Recording",
        "media-record-symbolic",
        &["pill", "suggested-action"],
    );

    let (btn_pause, pause_icon, pause_label) =
        icon_button("Pause", "media-playback-pause-symbolic", &["pill"]);
    btn_pause.set_visible(false);

    let (btn_stop, _stop_icon, _stop_label) = icon_button(
        "Stop",
        "media-playback-stop-symbolic",
        &["pill", "destructive-action"],
    );
    btn_stop.set_visible(false);

    controls.append(&btn_start);
    controls.append(&btn_pause);
    controls.append(&btn_stop);
    main_box.append(&controls);

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&main_box)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scroll));
    window.set_content(Some(&toolbar));

    let state = Rc::new(MainState {
        manager: manager.clone(),
        config: config.clone(),
        mode_row,
        mode_choice,
        display_row,
        display_choice,
        region_row,
        app_row,
        status_icon,
        status_title,
        status_detail,
        btn_start,
        btn_pause,
        pause_icon,
        pause_label,
        btn_stop,
        last_error: RefCell::new(None),
    });
    state.update_target_visibility();

    // Main window actions
    {
        let prefs_window: Rc<RefCell<Option<adw::PreferencesWindow>>> = Rc::new(RefCell::new(None));
        let action = gio::SimpleAction::new("preferences", None);
        {
            let window_weak = window.downgrade();
            let config = config.clone();
            let prefs_window = prefs_window.clone();
            action.connect_activate(move |_, _| {
                if let Some(win) = prefs_window.borrow().as_ref() {
                    win.present();
                    return;
                }
                let parent = window_weak.upgrade();
                let win = preferences::build(parent.as_ref(), config.clone());
                win.present();
                let slot = prefs_window.clone();
                win.connect_close_request(move |_| {
                    // Drop our reference on close so the next open starts fresh.
                    let _ = slot.borrow_mut().take();
                    glib::Propagation::Proceed
                });
                *prefs_window.borrow_mut() = Some(win);
            });
        }
        window.add_action(&action);
    }
    {
        let action = gio::SimpleAction::new("shortcuts", None);
        let window_weak = window.downgrade();
        let config = config.clone();
        action.connect_activate(move |_, _| {
            if let Some(parent) = window_weak.upgrade() {
                let cfg = config.lock().clone();
                preferences::show_shortcuts(&parent, &cfg);
            }
        });
        window.add_action(&action);
    }

    // Main window settings bindings
    {
        let s = state.clone();
        state.mode_row.clone().connect_selected_notify(move |row| {
            let current = s.config.lock().capture.mode.clone();
            if let Some(id) = choice_id(row, &s.mode_choice) {
                let mode = mode_from_key(&id);
                if mode != current {
                    s.config.lock().capture.mode = mode;
                    s.update_target_visibility();
                    save_config(&s.config);
                }
            }
        });
    }
    {
        let s = state.clone();
        state
            .display_row
            .clone()
            .connect_selected_notify(move |row| {
                if let Some(id) = choice_id(row, &s.display_choice) {
                    s.config.lock().capture.display_target = if id == "auto" { None } else { Some(id) };
                    save_config(&s.config);
                }
            });
    }
    {
        let s = state.clone();
        state.region_row.clone().connect_changed(move |row| {
            let text = row.text().to_string();
            s.config.lock().capture.region = if text.trim().is_empty() {
                None
            } else {
                Some(text)
            };
            save_config(&s.config);
        });
    }
    {
        let s = state.clone();
        state.app_row.clone().connect_changed(move |row| {
            let text = row.text().to_string();
            s.config.lock().capture.app_target = if text.trim().is_empty() {
                None
            } else {
                Some(text)
            };
            save_config(&s.config);
        });
    }

    // Control buttons
    {
        let s = state.clone();
        state.btn_start.clone().connect_clicked(move |_| {
            s.status_icon.set_icon_name(Some("content-loading-symbolic"));
            s.status_icon.remove_css_class("error");
            s.status_icon.add_css_class("dim-label");
            s.status_title.set_text("Starting…");
            s.status_detail.set_text("Choose a screen or window to share.");
            let cfg = s.config.lock().clone();
            match s.manager.start(&cfg) {
                Ok(_) => {
                    *s.last_error.borrow_mut() = None;
                    s.refresh();
                }
                Err(e) => {
                    tracing::warn!("failed to start recording: {e}");
                    let msg = format_start_error(&e);
                    *s.last_error.borrow_mut() = Some(msg.clone());
                    s.set_icon("dialog-warning-symbolic", "error");
                    s.status_title.set_text("Could not start recording");
                    s.status_detail.set_text(&msg);
                }
            }
        });
    }
    {
        let s = state.clone();
        state.btn_pause.clone().connect_clicked(move |_| {
            let paused = s.manager.status().state == RecordingState::Paused;
            let result = if paused {
                s.manager.resume()
            } else {
                s.manager.pause()
            };
            match result {
                Ok(()) => s.refresh(),
                Err(e) => s.status_detail.set_text(&format!("{e}")),
            }
        });
    }
    {
        let s = state.clone();
        state.btn_stop.clone().connect_clicked(move |_| {
            match s.manager.stop() {
                Ok(_) => s.refresh(),
                Err(e) => s.status_detail.set_text(&format!("{e}")),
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
                let cfg = s.config.lock().clone();
                match s.manager.toggle(&cfg) {
                    Ok(ToggleResult::Started(_)) | Ok(ToggleResult::Stopped(_)) => {
                        *s.last_error.borrow_mut() = None;
                        s.refresh();
                    }
                    Err(e) => {
                        let st = s.manager.status().state;
                        let msg = format_start_error(&e);
                        *s.last_error.borrow_mut() = Some(msg.clone());
                        s.status_title.set_text("Could not start recording");
                        s.set_icon("dialog-warning-symbolic", "error");
                        s.status_detail.set_text(&format!("{msg} (state: {st})"));
                    }
                }
                return glib::Propagation::Stop;
            }
            if ctrl && !shift && key == gdk::Key::p {
                match s.manager.pause() {
                    Ok(()) => s.refresh(),
                    Err(e) => s.status_detail.set_text(&format!("{e}")),
                }
                return glib::Propagation::Stop;
            }
            if ctrl && shift && (key == gdk::Key::P || key == gdk::Key::p) {
                match s.manager.resume() {
                    Ok(()) => s.refresh(),
                    Err(e) => s.status_detail.set_text(&format!("{e}")),
                }
                return glib::Propagation::Stop;
            }
            if ctrl && !shift && key == gdk::Key::s {
                match s.manager.stop() {
                    Ok(_) => s.refresh(),
                    Err(e) => s.status_detail.set_text(&format!("{e}")),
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
            s.refresh();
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

struct MainState {
    manager: Arc<RecorderManager>,
    config: Arc<Mutex<AppConfig>>,
    mode_row: adw::ComboRow,
    mode_choice: Choice,
    display_row: adw::ComboRow,
    display_choice: Choice,
    region_row: adw::EntryRow,
    app_row: adw::EntryRow,
    status_icon: Image,
    status_title: Label,
    status_detail: Label,
    btn_start: Button,
    btn_pause: Button,
    pause_icon: Image,
    pause_label: Label,
    btn_stop: Button,
    last_error: RefCell<Option<String>>,
}

impl MainState {
    fn current_mode(&self) -> CaptureMode {
        self.config.lock().capture.mode.clone()
    }

    fn update_target_visibility(&self) {
        let mode = self.current_mode();
        self.display_row
            .set_visible(matches!(mode, CaptureMode::Display));
        self.region_row
            .set_visible(matches!(mode, CaptureMode::Region));
        self.app_row.set_visible(matches!(
            mode,
            CaptureMode::Application | CaptureMode::Applications
        ));
    }

    fn set_icon(&self, name: &str, class: &str) {
        self.status_icon.set_icon_name(Some(name));
        self.status_icon.remove_css_class("dim-label");
        self.status_icon.remove_css_class("error");
        self.status_icon.add_css_class(class);
    }

    fn refresh(&self) {
        let st = self.manager.status();
        let elapsed = format_elapsed(st.elapsed_seconds);

        match st.state {
            RecordingState::Idle => {
                let saved = st
                    .message
                    .as_deref()
                    .map(|m| {
                        m.starts_with("Recording saved") || m.starts_with("Recording finished")
                    })
                    .unwrap_or(false);
                let err = self.last_error.borrow().clone();
                if !saved {
                    if let Some(msg) = err {
                        self.set_icon("dialog-warning-symbolic", "error");
                        self.status_title.set_text("Could not start recording");
                        self.status_detail.set_text(&msg);
                    } else {
                        self.set_icon("media-record-symbolic", "dim-label");
                        self.status_title.set_text("Ready to record");
                        self.status_detail
                            .set_text("Choose what to capture, then press Start.");
                    }
                } else {
                    self.set_icon("media-record-symbolic", "dim-label");
                    self.status_title.set_text("Ready to record");
                    match st.output_path.as_deref() {
                        Some(path) => self.status_detail.set_text(&format!("Saved to {path}")),
                        None => self
                            .status_detail
                            .set_text("Choose what to capture, then press Start."),
                    }
                }
            }
            RecordingState::Starting => {
                self.set_icon("content-loading-symbolic", "dim-label");
                self.status_title.set_text("Starting…");
                self.status_detail
                    .set_text(st.message.as_deref().unwrap_or("Preparing capture."));
            }
            RecordingState::Recording => {
                self.set_icon("media-record-symbolic", "error");
                self.status_title.set_text(&format!("Recording  {elapsed}"));
                let detail = st
                    .output_path
                    .clone()
                    .or_else(|| st.message.clone())
                    .unwrap_or_default();
                self.status_detail.set_text(&detail);
            }
            RecordingState::Paused => {
                self.set_icon("media-playback-pause-symbolic", "dim-label");
                self.status_title.set_text(&format!("Paused  {elapsed}"));
                let detail = st
                    .output_path
                    .clone()
                    .unwrap_or_else(|| "Recording is paused.".to_string());
                self.status_detail.set_text(&detail);
            }
            RecordingState::Stopping => {
                self.set_icon("content-loading-symbolic", "dim-label");
                self.status_title.set_text("Saving recording…");
                self.status_detail.set_text("Finishing up.");
            }
            RecordingState::Failed => {
                self.set_icon("dialog-warning-symbolic", "error");
                self.status_title.set_text("Recording failed");
                self.status_detail
                    .set_text(st.message.as_deref().unwrap_or("Something went wrong."));
            }
        }

        let start_visible = matches!(st.state, RecordingState::Idle | RecordingState::Failed);
        let paused = st.state == RecordingState::Paused;
        let recording = st.state == RecordingState::Recording;
        let stop_visible = matches!(
            st.state,
            RecordingState::Recording
                | RecordingState::Paused
                | RecordingState::Starting
                | RecordingState::Stopping
        );

        self.btn_start.set_visible(start_visible);
        self.btn_pause.set_visible(paused || recording);
        self.pause_label.set_text(if paused { "Resume" } else { "Pause" });
        self.pause_icon.set_icon_name(Some(if paused {
            "media-playback-start-symbolic"
        } else {
            "media-playback-pause-symbolic"
        }));
        self.btn_stop.set_visible(stop_visible);

        // These rows only matter while idle; lock them during capture.
        let editable = matches!(st.state, RecordingState::Idle | RecordingState::Failed);
        self.mode_row.set_sensitive(editable);
        self.display_row.set_sensitive(editable);
        self.region_row.set_sensitive(editable);
        self.app_row.set_sensitive(editable);
    }
}

fn format_start_error(err: &anyhow::Error) -> String {
    let msg = format!("{err:#}");
    let lower = msg.to_lowercase();
    if lower.contains("portal") || lower.contains("screencast") || lower.contains("cancelled") {
        return format!(
            "{msg}

On Wayland, screen recording needs the desktop portal (xdg-desktop-portal and a backend like xdg-desktop-portal-hyprland)."
        );
    }
    if lower.contains("ffmpeg") {
        return format!("{msg}

Check that ffmpeg is installed and supports the selected encoder.");
    }
    msg
}

fn icon_button(label: &str, icon_name: &str, css: &[&str]) -> (Button, Image, Label) {
    let button = Button::new();
    let content = GtkBox::new(Orientation::Horizontal, 6);
    content.set_halign(Align::Center);
    let icon = Image::from_icon_name(icon_name);
    let text = Label::new(Some(label));
    content.append(&icon);
    content.append(&text);
    button.set_child(Some(&content));
    for class in css {
        button.add_css_class(class);
    }
    (button, icon, text)
}

fn format_elapsed(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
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
