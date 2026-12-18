use super::{choice_id, combo_row, save_config};
use crate::config::AppConfig;
use gtk4::prelude::*;
use gtk4::Label;
use libadwaita as adw;
use libadwaita::prelude::*;
use parking_lot::Mutex;
use std::sync::Arc;

pub fn build(
    parent: Option<&adw::ApplicationWindow>,
    config: Arc<Mutex<AppConfig>>,
) -> adw::PreferencesWindow {
    let window = adw::PreferencesWindow::builder()
        .title("Preferences")
        .default_width(560)
        .default_height(680)
        .search_enabled(false)
        .build();
    if let Some(parent) = parent {
        window.set_transient_for(Some(parent));
    }

    let cfg = config.lock().clone();

    // Recording page
    let recording_page = adw::PreferencesPage::builder()
        .title("Recording")
        .icon_name("media-record-symbolic")
        .build();

    let capture_group = adw::PreferencesGroup::builder().title("Capture").build();
    let cursor_row = adw::SwitchRow::builder()
        .title("Show cursor")
        .subtitle("Include the mouse pointer in recordings")
        .active(cfg.capture.show_cursor)
        .build();
    capture_group.add(&cursor_row);
    {
        let config = config.clone();
        cursor_row.connect_active_notify(move |row| {
            config.lock().capture.show_cursor = row.is_active();
            save_config(&config);
        });
    }
    recording_page.add(&capture_group);

    let audio_group = adw::PreferencesGroup::builder().title("Audio").build();
    let sys_row = adw::SwitchRow::builder()
        .title("System audio")
        .subtitle("Record desktop sound")
        .active(cfg.audio.system_audio)
        .build();
    let mic_row = adw::SwitchRow::builder()
        .title("Microphone")
        .subtitle("Record from your microphone")
        .active(cfg.audio.microphone)
        .build();
    audio_group.add(&sys_row);
    audio_group.add(&mic_row);
    {
        let config = config.clone();
        sys_row.connect_active_notify(move |row| {
            config.lock().audio.system_audio = row.is_active();
            save_config(&config);
        });
    }
    {
        let config = config.clone();
        mic_row.connect_active_notify(move |row| {
            config.lock().audio.microphone = row.is_active();
            save_config(&config);
        });
    }
    recording_page.add(&audio_group);

    let output_group = adw::PreferencesGroup::builder().title("Output").build();
    let dir_row = adw::EntryRow::builder()
        .title("Folder")
        .text(cfg.output.directory.clone())
        .build();
    let name_row = adw::EntryRow::builder()
        .title("Filename pattern")
        .text(cfg.output.filename_pattern.clone())
        .build();
    output_group.add(&dir_row);
    output_group.add(&name_row);
    {
        let config = config.clone();
        dir_row.connect_changed(move |row| {
            config.lock().output.directory = row.text().to_string();
            save_config(&config);
        });
    }
    {
        let config = config.clone();
        name_row.connect_changed(move |row| {
            config.lock().output.filename_pattern = row.text().to_string();
            save_config(&config);
        });
    }
    recording_page.add(&output_group);

    window.add(&recording_page);

    // Video page
    let video_page = adw::PreferencesPage::builder()
        .title("Video")
        .icon_name("applications-multimedia-symbolic")
        .build();
    let video_group = adw::PreferencesGroup::builder().title("Video").build();

    let (format_row, format_choice) = combo_row(
        "Format",
        &[("mp4", "MP4"), ("mkv", "MKV"), ("webm", "WebM")],
        &cfg.capture.format,
    );
    video_group.add(&format_row);
    {
        let config = config.clone();
        format_row.connect_selected_notify(move |row| {
            if let Some(id) = choice_id(row, &format_choice) {
                config.lock().capture.format = id;
                save_config(&config);
            }
        });
    }

    let (res_row, res_choice) = combo_row(
        "Resolution",
        &[
            ("source", "Source"),
            ("3840x2160", "3840 × 2160 (4K)"),
            ("2560x1440", "2560 × 1440 (QHD)"),
            ("1920x1080", "1920 × 1080 (Full HD)"),
            ("1280x720", "1280 × 720 (HD)"),
        ],
        &cfg.capture.resolution,
    );
    video_group.add(&res_row);
    {
        let config = config.clone();
        res_row.connect_selected_notify(move |row| {
            if let Some(id) = choice_id(row, &res_choice) {
                config.lock().capture.resolution = id;
                save_config(&config);
            }
        });
    }

    let fps_row = adw::SpinRow::with_range(5.0, 240.0, 1.0);
    fps_row.set_title("Frame rate");
    fps_row.set_value(cfg.capture.fps as f64);
    video_group.add(&fps_row);
    {
        let config = config.clone();
        fps_row.connect_value_notify(move |row| {
            config.lock().capture.fps = row.value().round().max(1.0) as u32;
            save_config(&config);
        });
    }

    let (preset_row, preset_choice) = combo_row(
        "Quality",
        &[
            ("performance", "Performance"),
            ("balanced", "Balanced"),
            ("quality", "High quality"),
            ("lossless", "Lossless"),
        ],
        &cfg.capture.preset,
    );
    video_group.add(&preset_row);
    {
        let config = config.clone();
        preset_row.connect_selected_notify(move |row| {
            if let Some(id) = choice_id(row, &preset_choice) {
                config.lock().capture.preset = id;
                save_config(&config);
            }
        });
    }

    let (encoder_row, encoder_choice) = combo_row(
        "Encoder",
        &[
            ("auto", "Automatic"),
            ("h264", "H.264 (software)"),
            ("h264_vaapi", "H.264 (VA-API)"),
            ("h264_nvenc", "H.264 (NVENC)"),
            ("vp9", "VP9"),
            ("av1", "AV1"),
        ],
        &cfg.capture.encoder,
    );
    video_group.add(&encoder_row);
    {
        let config = config.clone();
        encoder_row.connect_selected_notify(move |row| {
            if let Some(id) = choice_id(row, &encoder_choice) {
                config.lock().capture.encoder = id;
                save_config(&config);
            }
        });
    }

    let bitrate_row = adw::SpinRow::with_range(0.0, 200000.0, 500.0);
    bitrate_row.set_title("Bitrate");
    bitrate_row.set_subtitle("In kbps · 0 for automatic");
    bitrate_row.set_value(cfg.capture.bitrate_kbps as f64);
    video_group.add(&bitrate_row);
    {
        let config = config.clone();
        bitrate_row.connect_value_notify(move |row| {
            config.lock().capture.bitrate_kbps = row.value().round().max(0.0) as u32;
            save_config(&config);
        });
    }

    video_page.add(&video_group);
    window.add(&video_page);

    window
}

pub fn show_shortcuts(parent: &adw::ApplicationWindow, cfg: &AppConfig) {
    let window = adw::PreferencesWindow::builder()
        .title("Keyboard Shortcuts")
        .default_width(460)
        .default_height(540)
        .search_enabled(false)
        .build();
    window.set_transient_for(Some(parent));

    let page = adw::PreferencesPage::builder().title("Shortcuts").build();

    let app_group = adw::PreferencesGroup::builder().title("In the app").build();
    for (title, accel) in [
        ("Start or stop recording", "Ctrl+R"),
        ("Pause recording", "Ctrl+P"),
        ("Resume recording", "Ctrl+Shift+P"),
        ("Stop recording", "Ctrl+S"),
        ("Quit", "Ctrl+Q"),
    ] {
        app_group.add(&shortcut_row(title, accel));
    }
    page.add(&app_group);

    let global_group = adw::PreferencesGroup::builder()
        .title("Global shortcuts")
        .description("Configured hotkeys for desktop or window manager bindings")
        .build();
    for (title, accel) in [
        ("Toggle recording", &cfg.shortcuts.toggle_record),
        ("Start recording", &cfg.shortcuts.start_record),
        ("Stop recording", &cfg.shortcuts.stop_record),
        ("Pause recording", &cfg.shortcuts.pause_record),
        ("Resume recording", &cfg.shortcuts.resume_record),
        ("Open Capture Lite", &cfg.shortcuts.open_ui),
    ] {
        global_group.add(&shortcut_row(title, accel));
    }
    page.add(&global_group);

    window.add(&page);
    window.present();
}

fn shortcut_row(title: &str, accel: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .activatable(false)
        .build();
    let label = Label::new(Some(accel));
    label.add_css_class("dim-label");
    row.add_suffix(&label);
    row
}
