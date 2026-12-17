use crate::backend::RecorderManager;
use crate::config::{AppConfig, ShortcutConfig};
use anyhow::{anyhow, Context, Result};
use parking_lot::Mutex;
use std::sync::Arc;

/// Parsed shortcut: modifier mask + keysym.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedShortcut {
    pub modifiers: u16,
    pub keysym: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Start,
    Stop,
    Pause,
    Resume,
    OpenUi,
}

pub fn parse_shortcut(s: &str) -> Result<ParsedShortcut> {
    let mut modifiers: u16 = 0;
    let mut key: Option<u32> = None;
    for part in s.split('+') {
        let p = part.trim().to_lowercase();
        if p.is_empty() { continue; }
        match p.as_str() {
            "ctrl" | "control" => modifiers |= 0x4, // ControlMask
            "alt" | "mod1" => modifiers |= 0x8,     // Mod1Mask
            "shift" => modifiers |= 0x1,             // ShiftMask
            "super" | "meta" | "mod4" | "win" => modifiers |= 0x40, // Mod4Mask
            _ => {
                key = Some(parse_keysym(&p)?);
            }
        }
    }
    let keysym = key.ok_or_else(|| anyhow!("shortcut '{}' has no key", s))?;
    Ok(ParsedShortcut { modifiers, keysym })
}

fn parse_keysym(key: &str) -> Result<u32> {
    // Minimal keysym map (X11 keysyms). Letters map to lowercase XK_a..XK_z.
    if key.len() == 1 {
        let ch = key.chars().next().unwrap();
        if ch.is_ascii_alphabetic() {
            return Ok(ch.to_ascii_lowercase() as u32);
        }
        if ch.is_ascii_digit() {
            return Ok(ch as u32);
        }
    }
    let sym = match key {
        "enter" | "return" => 0xff0d,
        "esc" | "escape" => 0xff1b,
        "space" => 0x0020,
        "tab" => 0xff09,
        "backspace" => 0xff08,
        "delete" => 0xffff,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "f1" => 0xffbe,
        "f2" => 0xffbf,
        "f3" => 0xffc0,
        "f4" => 0xffc1,
        "f5" => 0xffc2,
        "f6" => 0xffc3,
        "f7" => 0xffc4,
        "f8" => 0xffc5,
        "f9" => 0xffc6,
        "f10" => 0xffc7,
        "f11" => 0xffc8,
        "f12" => 0xffc9,
        "print" | "printscr" | "printscreen" => 0xff61,
        _ => return Err(anyhow!("unsupported key name '{}'", key)),
    };
    Ok(sym)
}

pub fn load_bindings(cfg: &ShortcutConfig) -> Vec<(Action, ParsedShortcut, String)> {
    let mut out = Vec::new();
    let items: [(&str, Action); 6] = [
        (&cfg.toggle_record, Action::Toggle),
        (&cfg.start_record, Action::Start),
        (&cfg.stop_record, Action::Stop),
        (&cfg.pause_record, Action::Pause),
        (&cfg.resume_record, Action::Resume),
        (&cfg.open_ui, Action::OpenUi),
    ];
    for (s, action) in items {
        match parse_shortcut(s) {
            Ok(p) => out.push((action, p, s.to_string())),
            Err(e) => tracing::warn!("invalid shortcut '{}': {}", s, e),
        }
    }
    out
}

/// Start a best-effort X11 global hotkey listener. Reads configured shortcuts and
/// triggers recorder actions. Returns immediately; listener runs on a background thread.
/// On non-X11 sessions this is a no-op.
pub fn start_x11_listener(manager: Arc<RecorderManager>, config: Arc<Mutex<AppConfig>>) -> Result<()> {
    // Only attempt on X11 (or when DISPLAY is present). On pure Wayland this would fail/conflict.
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default().to_lowercase();
    if session == "wayland" && std::env::var("DISPLAY").is_err() {
        tracing::info!("skipping X11 global shortcut listener on Wayland (no DISPLAY)");
        return Ok(());
    }
    if std::env::var("DISPLAY").is_err() {
        tracing::info!("skipping X11 global shortcut listener (no DISPLAY)");
        return Ok(());
    }

    std::thread::spawn(move || {
        if let Err(e) = run_x11_listener(manager, config) {
            tracing::warn!("X11 global shortcut listener stopped: {e}");
        }
    });
    Ok(())
}

fn run_x11_listener(manager: Arc<RecorderManager>, config: Arc<Mutex<AppConfig>>) -> Result<()> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::*;
    use x11rb::rust_connection::RustConnection;

    let (conn, screen_num) = RustConnection::connect(None).context("failed to connect to X11 for global shortcuts")?;
    let root = conn.setup().roots[screen_num].root;

    let bindings = {
        let cfg = config.lock();
        load_bindings(&cfg.shortcuts)
    };
    if bindings.is_empty() {
        return Ok(());
    }

    // Build keysym->keycode map.
    let mapping = conn.get_keyboard_mapping(8, 248)?.reply()?;
    let keysyms_per_keycode = mapping.keysyms_per_keycode as usize;

    let mut grabbed: Vec<(Action, u8, u16, String)> = Vec::new(); // action, keycode, modifiers, label
    for (action, parsed, label) in &bindings {
        // find keycode for keysym
        let mut found_keycode: Option<u8> = None;
        for (i, chunk) in mapping.keysyms.chunks(keysyms_per_keycode).enumerate() {
            if chunk.iter().any(|&ks| ks == parsed.keysym) {
                found_keycode = Some((8 + i) as u8);
                break;
            }
        }
        let keycode = match found_keycode {
            Some(k) => k,
            None => {
                tracing::warn!("no keycode found for shortcut '{}' (keysym {:#x})", label, parsed.keysym);
                continue;
            }
        };

        // Grab with common lock variants (CapsLock=Lock(2), NumLock=Mod2(16)).
        let variants: [u16; 4] = [0, 0x2, 0x10, 0x2 | 0x10];
        for v in variants {
            let mods = parsed.modifiers | v;
            let _ = conn.grab_key(
                false,
                root,
                ModMask::from(mods),
                keycode,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            );
        }
        grabbed.push((*action, keycode, parsed.modifiers, label.clone()));
        tracing::info!("registered global shortcut: {} -> {:?}", label, action);
    }
    conn.flush()?;

    loop {
        let event = conn.wait_for_event()?;
        if let x11rb::protocol::Event::KeyPress(ev) = event {
            let keycode = ev.detail;
            // mask out lock bits
            let state = u16::from(ev.state) & !(0x2 | 0x10); // ignore CapsLock/NumLock
            // also ignore Mod2/Lock noise generally
            let state = state & (0x1 | 0x4 | 0x8 | 0x40); // Shift, Control, Mod1, Mod4
            for (action, kc, mods, label) in &grabbed {
                if *kc == keycode && *mods == state {
                    tracing::info!("global shortcut triggered: {}", label);
                    dispatch_action(*action, &manager, &config);
                }
            }
        }
    }
}

fn dispatch_action(action: Action, manager: &Arc<RecorderManager>, config: &Arc<Mutex<AppConfig>>) {
    let res = match action {
        Action::Toggle => {
            let cfg = config.lock().clone();
            manager.toggle(&cfg).map(|r| format!("toggle: {:?}", r))
        }
        Action::Start => {
            let cfg = config.lock().clone();
            manager.start(&cfg).map(|p| format!("started: {}", p.display()))
        }
        Action::Stop => manager.stop().map(|p| format!("stopped: {:?}", p)),
        Action::Pause => manager.pause().map(|_| "paused".to_string()),
        Action::Resume => manager.resume().map(|_| "resumed".to_string()),
        Action::OpenUi => {
            // Best-effort: launch UI process.
            let _ = std::process::Command::new(std::env::current_exe().unwrap_or_else(|_| "capture".into()))
                .arg("ui")
                .spawn();
            Ok("opened ui".to_string())
        }
    };
    match res {
        Ok(msg) => tracing::info!("shortcut action ok: {}", msg),
        Err(e) => tracing::warn!("shortcut action error: {e}"),
    }
}
