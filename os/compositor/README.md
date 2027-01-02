# Varco live compositor

The VM runs [niri v26.04](https://github.com/niri-wm/niri/releases/tag/v26.04),
a Rust Wayland compositor built on Smithay. It owns the DRM/KMS display and
input devices through libseat. The Varco panel uses layer-shell for the bar
and wallpaper, and for Start, quick settings, notifications and the small messages that open over
the windows. Applications open as overlapping Wayland windows.

## Build

Use an amd64 Debian 13 build environment with stable Rust, Cargo and these
Debian development packages. Building against newer system libraries can
make the binary incompatible with the image, particularly with libinput.

```text
build-essential git ca-certificates pkg-config clang
libudev-dev libgbm-dev libdrm-dev libxkbcommon-dev libegl-dev libgles-dev
libwayland-dev libinput-dev libseat-dev libpango1.0-dev libcairo2-dev
libpixman-1-dev libdisplay-info-dev libpipewire-0.3-dev
libxcb1-dev libxcb-cursor-dev
```

From the Varco root, run `os/compositor/build` for a stripped development
binary or `os/compositor/build --release` for an optimized one. The first
build needs network access to GitHub and crates.io. The script checks out
[the pinned commit](https://github.com/niri-wm/niri/commit/8ed0da44d974c32c6877d2f4630c314da0717ecb),
applies [varco.patch](varco.patch) and builds with niri's own Cargo.lock. It leaves out
the optional systemd feature: the image starts the session and supplies its environment.
Programs made for X11 run through [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite),
built from its own pinned commit. niri starts it when the first of them opens.

The checkout, Cargo build directory and validated executable live under
`target/rust-compositor/`. The upstream license is GPL-3.0-or-later,
in `niri/LICENSE` inside that directory. Keep the upstream source revision, the patch
and license with the build records.

## Run and inspect the session

After staging the Rust apps with `os/prepare`, run `os/build-live`
to include the executable, configuration and packages from `niri.list`.
Use `os/run-live --test` for the headless VM check.

Interactive guests can use the host GPU through VirGL. Look for `+virgl` in the kernel log.
When the main device only offers software EGL, the patch lets niri use Mesa's llvmpipe and
applications hand over their windows in shared memory. The log says `no graphics card: the processor draws`.

When QEMU advertises a refresh rate above 60 Hz, the patched compositor selects a 60 Hz
mode at the same size, including after a window resize. This default applies only to
virtual outputs. Explicit mode settings in the niri configuration take precedence.

Launch `niri -c /etc/varco/config.kdl` on the guest seat. The config starts
the Varco panel on an empty desktop. The systemd service runs the VM session check. Inside that session, the
following commands use the inherited `NIRI_SOCKET`.

```sh
niri msg --json outputs
niri msg --json layers
niri msg --json windows
```

Look for a non-null `current_mode` on an output, the panel surfaces in
`layers`, and, after pressing Super+Space, one more named `varco-start`.
`windows` lists the mapped applications. For an automated shutdown,
`niri msg action quit --skip-confirmation` ends the compositor immediately.

The panel has one icon for all the windows of an app. The [window controls](../../desktop/windows)
use niri IPC to focus a window by ID or park it on the named `Minimized` workspace
without switching away from `Desktop`. With several displays each has one, `Minimized DP-1`, and a window comes back to the display it was on. The process keeps running. The taskbar
uses workspace membership to distinguish minimized windows after a restart.
A maximized window covers the others while it is in use: niri alone would leave them in front of it,
which the patch changes. A new window opens in the middle, or a step to the right and down from one it would hide.
Super+Left and Super+Right, or a drag to the left or the right edge, put a window on that half; a grey tint shows where it
will land, and dragging it away gives it its size again. The patch also takes niri's own question before it quits away when the screen locks: Enter would answer it there.
What is typed right after Super+Space, or another shortcut that opens something of the panel, is for what opens. The patch adds
`spawn-sh-holding-keys` for it: niri keeps the keys until the command ends, then gives them to who has the keyboard, and
`varco-panel --start --wait` ends when Start has it. After ten seconds the keys are dropped, never given to the window in front.

A display with a variable refresh rate uses it while something fills it, without a rule for each game.

The lock is stricter, with `spawn-sh-locking` for its shortcut and the request `HoldForLock` for the menu, the idle time and the
sleep. From the moment it is asked for no window has the keyboard or gets a click: what is typed waits for the lock screen and goes
to its password. When the lock screen fails, or is not there after ten seconds, a notification that stays says that the screen is
not locked. What was typed is dropped, and the keyboard and the mouse work again once nobody has typed for two seconds.
Alt+Tab cycles through visible windows; while it is open, A, W and O choose all of them, the desktop's or the display's. Show desktop hides all visible windows,
then brings back all minimized windows when used on an empty desktop.

| Shortcut | Action |
| --- | --- |
| Super+Space or Ctrl+Esc | Toggle Start and search |
| Super+A | Toggle quick settings: sound, network, Bluetooth, appearance |
| Super+V | Toggle notifications and the calendar |
| Super+1 to Super+9 | Open or switch to that pinned app |
| Super+L | Lock the screen |
| Print, Ctrl+Print, Alt+Print | Picture of an area, the screen or the window |
| Super+Return | Open the terminal |
| Super+E | Open Files |
| Super+N | Toggle Notepad |
| Ctrl+Shift+Escape | Open Monitor |
| Super+I or Super+Comma | Open Settings |
| Super+Tab or Alt+Tab | Switch windows |
| Super+Left or Super+Right, or a drag to that edge | Fit the window to half of the desktop |
| Super+Up or Super+F | Maximize or restore |
| Super+Down | Minimize |
| Super+D | Show desktop or restore windows |
| Arrows, a letter, Enter, Menu or Shift+F10 on the desktop | Choose a file, open it, open its menu |
| Super+Shift+F | Toggle fullscreen |
| Super+Shift+/ | Show shortcuts |
| Alt+F4 or Super+Shift+Q | Close the focused window |
| Super+Shift+E or Ctrl+Alt+Delete | Lock, log out, suspend, restart or shut down. Without a panel Ctrl+Alt+Delete asks to end the session |
