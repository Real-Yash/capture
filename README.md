# Capture Lite

A Linux-native, keyboard-first screen recorder written in Rust.

Capture Lite is built for fast, reliable desktop recording on Linux with a clean minimal GTK4/libadwaita UI and a CLI/control interface that works well with keyboard-driven workflows and window-manager keybindings.

## Highlights

- **Native Linux focus**: Wayland and X11 support with session-aware capture backends.
- **Keyboard-first**: in-app shortcuts, CLI control commands, and a local control socket for WM/DE keybindings.
- **Modular Rust architecture**: config, capture backend, audio discovery, portal integration, and UI are separated.
- **Practical capture engine**: ffmpeg-based recording for reliable encoding and broad format support.
- **Low-friction UX**: sensible defaults, fast startup, and a minimal control surface.

## Capture modes

- Fullscreen (current session/screen)
- All displays (full virtual desktop on X11; portal multi-source selection on Wayland where available)
- Single display
- Selected region
- Entire workspace
- Single application/window
- Multiple applications/windows (portal selection on Wayland; best-effort on X11)

### Backend notes

- **Wayland**: uses `xdg-desktop-portal` Screencast to obtain a PipeWire node, then records via `ffmpeg -f pipewire`. This is the native, compositor-approved capture path.
- **X11**: uses `ffmpeg -f x11grab` with display/region targeting. Window targeting is best-effort via `xdotool`/`xwininfo`.

## Quality & encoding

Configurable options:

- **Resolution**: `source`, `3840x2160`, `2560x1440`, `1920x1080`, `1280x720` (or custom in config)
- **FPS**: configurable (default 30)
- **Bitrate**: configurable kbps (0 = auto by preset)
- **Presets**: `performance`, `balanced`, `quality`, `lossless`
- **Encoders**: `auto`, `h264` (libx264), `h264_vaapi`, `h264_nvenc`, `vp9`, `av1` (SVT-AV1)
- **Containers**: `mp4`, `mkv`, `webm`

## Audio

- System audio on/off (PipeWire/Pulse monitor source)
- Microphone on/off
- Independent toggles
- Auto-detect default monitor/mic via `pactl`, with manual source override in config

## Recording controls

- Start
- Pause
- Resume
- Stop
- Toggle

Pause/resume is implemented with Linux process control (`SIGSTOP`/`SIGCONT`) for low overhead and reliable behavior.

## Keyboard-first usage

### In-app shortcuts

- `Ctrl+R` — Toggle recording
- `Ctrl+P` — Pause
- `Ctrl+Shift+P` — Resume
- `Ctrl+S` — Stop
- `Ctrl+Q` — Quit

### CLI

```bash
# Launch UI
capture-lite ui

# Start recording (blocks until Ctrl+C)
capture-lite start --mode fullscreen
capture-lite start --mode display --display DP-1 --fps 60 --resolution 1920x1080
capture-lite start --mode region --region 100,100,1280,720
capture-lite start --mode application --app firefox
capture-lite start --system-audio true --mic true --format mkv

# Control a running UI/daemon
capture-lite daemon            # headless control daemon
capture-lite toggle
capture-lite pause
capture-lite resume
capture-lite stop
capture-lite status

# Inspect environment
capture-lite devices
capture-lite doctor

# Config
capture config path
capture config init
capture config show
```

### WM/DE global keybindings

For reliable global shortcuts across compositors, bind your desktop/window manager shortcuts to Capture commands:

- `capture-lite toggle`
- `capture-lite start`
- `capture-lite stop`
- `capture-lite pause`
- `capture-lite resume`

When the UI or `capture-lite daemon` is running, these commands use a local Unix control socket.

## Output

- Configurable output directory
- Configurable filename pattern (strftime format, default `capture-%Y%m%d-%H%M%S`)
- Automatic collision-safe naming
- Formats: `mp4`, `mkv`, `webm`

## Configuration

Default config location:

```text
~/.config/capture/config.toml
```

Example:

```toml
[capture]
mode = "fullscreen"
display_target = ""
region = ""
app_target = ""
show_cursor = true
fps = 30
resolution = "source"
encoder = "auto"
preset = "balanced"
bitrate_kbps = 0
format = "mp4"

[audio]
system_audio = false
microphone = false
system_source = "auto"
mic_source = "auto"

[output]
directory = "~/Videos"
filename_pattern = "capture-%Y%m%d-%H%M%S"

[shortcuts]
toggle_record = "Ctrl+Alt+R"
start_record = "Ctrl+Alt+Shift+R"
stop_record = "Ctrl+Alt+S"
pause_record = "Ctrl+Alt+P"
resume_record = "Ctrl+Alt+Shift+P"
open_ui = "Ctrl+Alt+C"

[ui]
start_minimized = false
show_notifications = true
```

## Architecture

```text
src/
  main.rs              # CLI entrypoint and command routing
  control.rs           # Unix socket control server/client protocol
  config/              # typed config model, defaults, load/save
  backend/
    mod.rs             # RecorderManager (session-aware orchestration)
    ffmpeg.rs          # ffmpeg command planning + process lifecycle
    portal.rs          # xdg-desktop-portal screencast integration (Wayland)
    audio.rs           # PipeWire/Pulse source discovery
    display.rs         # display enumeration and session detection
    state.rs           # recording state machine
  ui/
    mod.rs             # GTK4/libadwaita minimal UI
```

## Build

### System dependencies

- Rust toolchain (stable)
- `ffmpeg`
- GTK4 and libadwaita development packages
- PipeWire / PulseAudio tooling (`pactl`) for audio source discovery (recommended)
- `xdg-desktop-portal` + a desktop portal backend (for Wayland capture)

On Arch Linux:

```bash
sudo pacman -S rust ffmpeg gtk4 libadwaita pipewire pipewire-pulse xdg-desktop-portal
```

### Compile

```bash
cargo build --release
```

### Run

```bash
cargo run -- ui
```

## Design choices

- **ffmpeg backend**: chosen for reliability, format/codec coverage, and low implementation risk.
- **Portal-first Wayland capture**: respects compositor security model and native source selection.
- **Control socket + CLI**: enables keyboard-first and WM-integrated workflows without depending on fragile global hotkey hooks.
- **Modular core**: backend and UI are decoupled so native capture backends can evolve independently.

## Status

This repository provides a working, modular foundation for a Linux screen recorder with the requested feature set and native desktop integration points. Some desktop-specific behaviors (portal picker capabilities, multi-window composition, global shortcut registration) depend on the running compositor/portal backend.
