# Varco live compositor

The VM runs [niri v26.04](https://github.com/niri-wm/niri/releases/tag/v26.04),
a Rust Wayland compositor built on Smithay. It owns the DRM/KMS display and
input devices through libseat. The Varco panel uses layer-shell for the bar
and wallpaper. The launcher is a floating Wayland window.

## Build

Use an amd64 Debian 13 build environment with stable Rust, Cargo and these
Debian development packages. Building against newer system libraries can
make the binary incompatible with the image, particularly with libinput.

```text
build-essential git ca-certificates pkg-config clang
libudev-dev libgbm-dev libdrm-dev libxkbcommon-dev libegl-dev libgles-dev
libwayland-dev libinput-dev libseat-dev libpango1.0-dev libcairo2-dev
libpixman-1-dev libdisplay-info-dev
```

From the Varco root, run `os/compositor/build` for a stripped development
binary or `os/compositor/build --release` for an optimized one. The first
build needs network access to GitHub and crates.io. The script checks out
[the pinned commit](https://github.com/niri-wm/niri/commit/8ed0da44d974c32c6877d2f4630c314da0717ecb),
checks for local changes and builds with niri's own Cargo.lock. It disables
the optional D-Bus, systemd and screencast features. The image starts the
session and supplies its environment.

The checkout, Cargo build directory and validated executable live under
`target/rust-compositor/`. The upstream license is GPL-3.0-or-later,
in `niri/LICENSE` inside that directory. Keep the upstream source revision
and license with the build records.

## Run and inspect the session

After staging the Rust apps with `os/prepare`, run `os/build-live --with-niri`
to include the executable, configuration and packages from `niri.list`.
Use `os/run-live --test` for the headless VM check.

The guest needs a working EGL renderer. For QEMU, use a VirGL-capable
virtio GPU and a GL display backend, such as `-vga none -device virtio-vga-gl
-display egl-headless` for tests. This requires host render-node access and
QEMU OpenGL support. Leave `LIBGL_ALWAYS_SOFTWARE` unset in the guest.
This niri version skips software EGL devices in its DRM backend.

Launch `niri -c /etc/varco/config.kdl` on the guest seat. The config starts
the Varco panel and launcher. The systemd service runs the VM session check. Inside that session, the
following commands use the inherited `NIRI_SOCKET`.

```sh
niri msg --json outputs
niri msg --json layers
niri msg --json windows
```

Look for a non-null `current_mode` on an output, the panel surfaces in
`layers`, and `app_id` equal to `varco-shell` with `is_floating` set in
`windows`. The latter lists mapped windows. For an automated shutdown,
`niri msg action quit --skip-confirmation` ends the compositor immediately.

| Shortcut | Action |
| --- | --- |
| Super+Space | Toggle the launcher |
| Super+Return | Open the terminal |
| Super+E | Open Files |
| Super+Comma | Open Settings |
| Super+Tab or Alt+Tab | Switch windows |
| Super+Left or Super+Right | Focus an adjacent column |
| Super+F or Super+Shift+F | Maximize the column or toggle fullscreen |
| Super+V | Toggle floating mode |
| Super+O | Toggle overview |
| Super+Shift+/ | Show shortcuts |
| Super+Shift+Q | Close the focused window |
| Super+Shift+E, then Enter | End the session |
