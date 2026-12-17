use anyhow::{Context, Result};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct AudioSource {
    pub name: String,
    pub description: String,
    pub is_monitor: bool,
}

pub fn list_sources() -> Result<Vec<AudioSource>> {
    // Prefer pactl (works with PipeWire-Pulse and PulseAudio).
    if which::which("pactl").is_ok() {
        return list_sources_pactl();
    }
    // Fallback: try wpctl? wpctl doesn't list sources in a parse-friendly way.
    Ok(Vec::new())
}

fn list_sources_pactl() -> Result<Vec<AudioSource>> {
    let out = Command::new("pactl")
        .args(["-f", "json", "list", "sources"])
        .output()
        .context("failed to run pactl list sources")?;
    if out.status.success() {
        if let Ok(sources) = parse_pactl_json(&out.stdout) {
            return Ok(sources);
        }
    }
    // Fallback to plain text parsing for older pactl.
    let out = Command::new("pactl")
        .args(["list", "sources", "short"])
        .output()
        .context("failed to run pactl list sources short")?;
    if !out.status.success() {
        return Ok(Vec::new());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut sources = Vec::new();
    for line in text.lines() {
        // index\tname\tmodule\tformat\tstate
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 2 {
            let name = parts[1].to_string();
            let is_monitor = name.contains(".monitor") || name.ends_with("_monitor");
            sources.push(AudioSource {
                description: name.clone(),
                name,
                is_monitor,
            });
        }
    }
    Ok(sources)
}

fn parse_pactl_json(bytes: &[u8]) -> Result<Vec<AudioSource>> {
    let v: serde_json::Value = serde_json::from_slice(bytes)?;
    let arr = match v.as_array() {
        Some(a) => a,
        None => return Ok(Vec::new()),
    };
    let mut out = Vec::new();
    for item in arr {
        let name = item.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let description = item
            .get("description")
            .and_then(|x| x.as_str())
            .unwrap_or(&name)
            .to_string();
        let monitor_of = item.get("monitor_source").and_then(|x| x.as_str()).unwrap_or("");
        let is_monitor = !monitor_of.is_empty()
            || name.contains(".monitor")
            || name.ends_with("_monitor");
        out.push(AudioSource { name, description, is_monitor });
    }
    Ok(out)
}

pub fn default_system_monitor() -> Option<String> {
    // Get default sink, then use its monitor.
    if which::which("pactl").is_err() {
        return None;
    }
    let out = Command::new("pactl")
        .args(["get-default-sink"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sink = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if sink.is_empty() {
        return None;
    }
    Some(format!("{sink}.monitor"))
}

pub fn default_microphone() -> Option<String> {
    if which::which("pactl").is_err() {
        return None;
    }
    let out = Command::new("pactl")
        .args(["get-default-source"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let src = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if src.is_empty() { None } else { Some(src) }
}

pub fn resolve_system_source(configured: &str) -> Option<String> {
    if configured != "auto" && !configured.trim().is_empty() {
        return Some(configured.to_string());
    }
    default_system_monitor()
}

pub fn resolve_mic_source(configured: &str) -> Option<String> {
    if configured != "auto" && !configured.trim().is_empty() {
        return Some(configured.to_string());
    }
    default_microphone()
}
