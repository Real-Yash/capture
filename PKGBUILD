# Maintainer: Real-Yash
pkgname=capture-lite
pkgver=0.1.0
pkgrel=1
pkgdesc="Lightweight Linux screen recorder (GTK4/libadwaita)"
arch=('x86_64')
url="https://github.com/Real-Yash/capture"
license=('MIT')
depends=('gtk4' 'libadwaita' 'ffmpeg' 'pipewire' 'pipewire-pulse')
optdepends=(
  'wf-recorder: Wayland fallback recorder when ffmpeg lacks PipeWire support'
  'xdg-desktop-portal: Wayland screencast portal'
  'xdg-desktop-portal-hyprland: Hyprland portal backend'
  'slurp: region selection helpers'
  'grim: screenshot helpers'
)
makedepends=('cargo' 'git')
source=()
sha256sums=()

prepare() {
  # Build from local project checkout when packaged from this repo.
  :
}

build() {
  cd "$startdir"
  cargo build --release --locked
}

package() {
  cd "$startdir"
  install -Dm755 target/release/capture-lite "$pkgdir/usr/bin/capture-lite"
  install -Dm644 capture.desktop "$pkgdir/usr/share/applications/dev.capture.CaptureLite.desktop"
  install -Dm644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"
  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$pkgname/LICENSE" 2>/dev/null || true
}
