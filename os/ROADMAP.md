# Varco OS

The first target is a Debian 13 live system with a Wayland session and native Rust applications.
The kernel, drivers and package manager come from Debian. The same launcher runs as an ordinary
window on a developer's Linux desktop. The [browser and engine](../ROADMAP.md) ship independently.

## What runs now

The [launcher](../desktop/shell/src/main.rs) uses [Varco UI](../crates/ui) and starts a program on
request. The browser command is `varco`, Files opens the home folder with `xdg-open`, and Terminal
uses Debian's `x-terminal-emulator`. A missing executable leaves the launcher open with an error.
Use the arrow keys and Enter, click a row or press Escape to close the launcher.

The [session](sway.conf) starts the launcher under Sway. Super+Space opens it again, Super+Enter
starts a terminal and Super+Shift+E offers to end the session. Sway owns the windows, input and
outputs. There is no custom compositor or persistent panel yet.

## Run and verify

Use the [Linux build dependencies](../README.md#build). To run only the launcher on your current
desktop, use `cargo run --locked -p varco-shell`. For the browser action, put an installed Varco on
`PATH`. No browser is required to build the shell or check the session.

From the repository root, with Sway, swaybg, dbus-run-session, desktop-file-utils and a Mesa Vulkan
driver installed, run the same checks as [desktop CI](../.github/workflows/desktop.yml).

```sh
cargo test --locked -p varco-ui -p varco-shell
cargo build --locked -p varco-shell
os/prepare target/debug/varco-shell
dbus-run-session -- os/test-session
```

[os/prepare](prepare) stages the launcher, licenses, session entry and Sway configuration in
`target/varco-live/config/includes.chroot` and the [package list](varco.list.chroot) under
`config/package-lists`. With no argument it expects a native release build. It writes only to the
build tree. Run it on the target architecture. The package list covers the session and its tools.
A bootable system also needs a base image, a login path and boot configuration.

[os/test-session](test-session) checks the session entry and Sway configuration and waits for a
Wayland surface with the launcher's app ID on a headless output. This exercises the staged
binary on the host. The live image needs a separate boot test.

## Work that can proceed in parallel

| Area | Next change | Evidence to ship |
| --- | --- | --- |
| Desktop | Discover installed applications through desktop entries. Honor hidden entries, locale and activation rules. Keep the launcher useful without a browser. | Launch a native app, a Flatpak and a file manager. Missing or removed apps leave a usable launcher. |
| Panel and notifications | Test a panel on an existing Wayland compositor. Verify layer-shell support in the GPUI backend before adding a dock. | A maximized window respects the panel. Focus returns after a notification or menu. Test two outputs with different scales and disconnect one. |
| System controls | Add one volume control using PipeWire. Use NetworkManager, BlueZ and UPower for subsequent controls. Keep permissions with the existing services. | A change outside the shell updates the control. A stopped service, denied permission or reconnect leaves the rest of the session responsive. |
| Native apps | Start Files and Settings as separate executables when their first features are ready. Keep the current terminal available. | Each runs on another Linux desktop. Files and the launcher use the same file-opening rules. Settings and the panel observe the same service state. |
| Browser | Install the existing browser package optionally. Use the system's URL handler for links. | Change the default browser, open a link, quit the browser and restart it. The desktop stays available and never reads the browser profile. |
| Live image | Build with Debian live-build from a recorded base and package snapshot. Add a login that selects the Varco session. Record package versions and checksums outside the source tree. | Boot the image in QEMU and from USB. Start a terminal without a network or browser, open Files and log out. Rebuild and compare manifests. |
| Compositor | Measure focus, input latency, idle CPU, memory and frame times on Sway. Try Smithay nested only for a documented gap. | The same workload demonstrates the improvement. Verify keyboard navigation, clipboard, screen sharing, locking and recovery before changing the default. |
| Installation and updates | Test installation on disposable disks after the live session works. Define separate update and recovery paths for OS, shell and browser. | An interrupted update can boot a known working system with user files intact. Verify suspend, resume and recovery on real hardware. |

Keep a feature in the program that owns it. Introduce a shared library when two callers need the
same behavior, and a service only when something must own state beyond a window's lifetime.
