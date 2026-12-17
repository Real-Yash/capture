use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub name: String,
    pub primary: bool,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
}

impl DisplayInfo {
    pub fn geometry_string(&self) -> String {
        format!("{}x{}+{}+{}", self.width, self.height, self.x, self.y)
    }

    pub fn label(&self) -> String {
        let prim = if self.primary { " (primary)" } else { "" };
        format!("{}{} - {}x{} @ {},{}", self.name, prim, self.width, self.height, self.x, self.y)
    }
}

pub fn list_displays() -> Vec<DisplayInfo> {
    // Try x11rb first (works on X11 and XWayland).
    if let Ok(displays) = list_displays_x11rb() {
        if !displays.is_empty() {
            return displays;
        }
    }
    // Fallback: parse xrandr --query
    if let Ok(displays) = list_displays_xrandr() {
        if !displays.is_empty() {
            return displays;
        }
    }
    // Fallback: single unknown display
    vec![DisplayInfo {
        name: "default".to_string(),
        primary: true,
        width: 0,
        height: 0,
        x: 0,
        y: 0,
    }]
}

fn list_displays_x11rb() -> Result<Vec<DisplayInfo>> {
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt as _;
    let (conn, screen_num) = x11rb::rust_connection::RustConnection::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let res = conn.randr_get_screen_resources_current(root)?.reply()?;
    let mut out = Vec::new();
    for &crtc in &res.crtcs {
        let info = match conn.randr_get_crtc_info(crtc, res.config_timestamp) {
            Ok(cookie) => match cookie.reply() {
                Ok(r) => r,
                Err(_) => continue,
            },
            Err(_) => continue,
        };
        if info.width == 0 || info.height == 0 || info.num_outputs() == 0 {
            continue;
        }
        let mut name = format!("crtc-{}", crtc);
        let mut primary = false;
        if let Some(&output) = info.outputs.first() {
            if let Ok(cookie) = conn.randr_get_output_info(output, res.config_timestamp) {
                if let Ok(oi) = cookie.reply() {
                    let n = String::from_utf8_lossy(&oi.name).to_string();
                    if !n.is_empty() {
                        name = n;
                    }
                }
            }
            // primary check
            if let Ok(cookie) = conn.randr_get_output_primary(root) {
                if let Ok(p) = cookie.reply() {
                    primary = p.output == output;
                }
            }
        }
        out.push(DisplayInfo {
            name,
            primary,
            width: info.width as u32,
            height: info.height as u32,
            x: info.x as i32,
            y: info.y as i32,
        });
    }
    // sort by position then name
    out.sort_by(|a, b| (a.x, a.y, a.name.clone()).cmp(&(b.x, b.y, b.name.clone())));
    // ensure at least one primary
    if !out.is_empty() && !out.iter().any(|d| d.primary) {
        out[0].primary = true;
    }
    Ok(out)
}

fn list_displays_xrandr() -> Result<Vec<DisplayInfo>> {
    let out = std::process::Command::new("xrandr").arg("--query").output()?;
    if !out.status.success() {
        anyhow::bail!("xrandr failed");
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut displays = Vec::new();
    for line in text.lines() {
        // e.g. "DP-1 connected primary 2560x1440+0+0 ..."
        // or "HDMI-1 connected 1920x1080+2560+0 ..."
        if !line.contains(" connected") {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() { continue; }
        let name = parts[0].to_string();
        let primary = parts.contains(&"primary");
        // find geometry token like 1920x1080+0+0
        let geom = parts.iter().find(|p| {
            p.contains('x') && p.contains('+') && p.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
        });
        if let Some(g) = geom {
            if let Some((w, h, x, y)) = parse_geom(g) {
                displays.push(DisplayInfo { name, primary, width: w, height: h, x, y });
            }
        }
    }
    Ok(displays)
}

fn parse_geom(s: &str) -> Option<(u32, u32, i32, i32)> {
    // 1920x1080+0+0
    let (wh, rest) = s.split_once('+')?;
    let (w, h) = wh.split_once('x')?;
    let (x, y) = rest.split_once('+')?;
    Some((w.parse().ok()?, h.parse().ok()?, x.parse().ok()?, y.parse().ok()?))
}

pub fn session_type() -> SessionType {
    let xdg = std::env::var("XDG_SESSION_TYPE").unwrap_or_default().to_lowercase();
    match xdg.as_str() {
        "wayland" => SessionType::Wayland,
        "x11" => SessionType::X11,
        _ => {
            if std::env::var("WAYLAND_DISPLAY").is_ok() {
                SessionType::Wayland
            } else if std::env::var("DISPLAY").is_ok() {
                SessionType::X11
            } else {
                SessionType::Unknown
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionType {
    Wayland,
    X11,
    Unknown,
}

impl std::fmt::Display for SessionType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionType::Wayland => f.write_str("Wayland"),
            SessionType::X11 => f.write_str("X11"),
            SessionType::Unknown => f.write_str("Unknown"),
        }
    }
}
