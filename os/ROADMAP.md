# Varco OS

The target is an installable Linux system for everyday use on declared hardware, with Varco's
desktop, applications, installer and update tools written in Rust. Keep the Linux kernel, drivers
and mature system services. Debian 13 is the initial base used to assemble the system image.

The [architecture](ARCHITECTURE.md) defines ownership, image/state boundaries and the update contract.
The [release requirements](RELEASE.md) cover installation, atomic updates, rollback, recovery and
physical hardware qualification. No everyday-use OS release is complete until all those gates pass.
The [browser and engine](../ROADMAP.md) continue to ship independently.

## What runs now

The [launcher](../desktop/shell/src/main.rs) uses [Varco UI](../crates/ui) and starts a program on
request. The browser command is `varco`, Files opens the home folder with `xdg-open`, and Terminal
uses Debian's `x-terminal-emulator`. A missing executable leaves the launcher open with an error.
Use the arrow keys and Enter, click a row or press Escape to close the launcher.

The [session](sway.conf) starts the launcher under Sway. Super+Space opens it again, Super+Enter
starts a terminal and Super+Shift+E offers to end the session. Sway owns the windows, input and
outputs. There is no custom compositor or persistent panel yet.

There is no bootable Varco image, installer, atomic updater or qualified hardware matrix yet.
The current scripts exercise a development session; passing them does not qualify an installed OS.

## Run and verify

Use the [Linux build dependencies](../README.md#build). To run only the launcher on your current
desktop, use `cargo run --locked -p varco-shell`. For the browser action, put an installed Varco on
`PATH`. No browser is required to build the shell or check the session.

From the repository root, with Sway, swaybg, dbus-run-session, desktop-file-utils and a Mesa Vulkan
driver installed, run the same checks as [desktop CI](../.github/workflows/desktop.yml).

```sh
cargo test --locked -p varco-ui -p varco-shell
cargo build --locked -p varco-shell
python3 -B os/test_packages.py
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

### Record the Debian session packages

[resolve_packages.py](resolve_packages.py) reads the same [package list](varco.list.chroot)
as `prepare`. Run it as an ordinary user with Python 3, APT, CA certificates and a Debian
archive keyring containing the Debian 13 keys. Pass `--keyring PATH` if the keyring is outside
`/usr/share/keyrings/debian-archive-keyring.gpg`. The two runs below fetch indexes from
[Debian Snapshot](https://snapshot.debian.org/) in separate temporary directories.

```sh
mkdir -p target/varco-live &&
os/resolve_packages.py > target/varco-live/session-packages.json &&
os/resolve_packages.py > target/varco-live/rebuild.json &&
cmp target/varco-live/session-packages.json target/varco-live/rebuild.json
```

APT starts with no installed packages and resolves amd64 dependencies without recommendations.
It checks the signatures of the archived `trixie` and `trixie-security` indexes. Only these
historical sources allow expired metadata. When advancing the snapshot, verify both signed
`InRelease` files and update their SHA-256 digests with the timestamp in the script. Review
changes to package versions and sources before using the new manifest.

The JSON records the requested packages, dependency versions, architectures, download URLs,
sizes and expected SHA-256 digests. The resolver downloads no package payloads and installs
nothing. This covers the session only. A complete image build must also record the boot and
base packages, verify downloaded files and compare the actual installed versions.

## Delivery order

All milestones below are pending. They produce parts of one installed product; a development
demonstration does not close a release gate. Work on applications and the compositor can overlap
image work, but the release depends on every milestone. Installation, updates and recovery belong
to the foundation, rather than being deferred until the desktop looks finished.

### 1. Recorded image and deployment layout

Build a bootable x86_64 UEFI image from recorded Debian 13 package snapshots and locked Varco
sources. Include login, an ordinary user, firmware policy, licenses and a package manifest.
Choose the root image format, bootloader integration and disk layout with two system deployments
and persistent state, following the [image contract](ARCHITECTURE.md#system-image-and-state).
Select exact physical qualification models; there are no supported models yet.

**Acceptance:** a clean builder produces the recorded contents; QEMU/OVMF and USB boot on the
candidate hardware reach login and the development session without a browser or network. A
separate recovery boot path works. This is build evidence, not an everyday-use release.

### 2. Installation, atomic updates and recovery

Implement the Rust installer and update coordinator against the deployment layout. Keep the
privileged operations small and authorized. Define persistent-state migrations, signed release
metadata, key recovery, candidate boot counting and the conditions for confirming a healthy boot.
The installer must show disk identity and destructive changes before explicit confirmation.

**Acceptance:** install on disposable disks; upgrade from a retained image to a candidate; interrupt
each activation boundary; recover after failed boot and failed session startup; manually roll back
after a successful update. Verify state compatibility and user files. Pass the
[installation](RELEASE.md#installation-and-user-data) and [update](RELEASE.md#updates-and-rollback) gates.

### 3. Rust compositor, desktop and native applications

Build the compositor with Smithay, nested first and then on DRM/KMS. Keep Sway for reference and
development until the replacement passes the same workloads. Record its focus, latency, idle CPU,
memory and frame-time baseline before switching the default.

Add installed-application discovery, a persistent panel, notifications, Files, Settings and a
terminal in Rust. Honor desktop-entry visibility, locale and activation rules. Verify GPUI's
layer-shell support before relying on it for a panel. Use PipeWire/WirePlumber, NetworkManager,
BlueZ and UPower through their service interfaces. Share adapters only when two programs need them.

**Acceptance:** the [desktop and applications gates](RELEASE.md#desktop-and-applications) pass with
real clients and services, including locking, portals, accessibility, input methods, mixed-scale
outputs, application installation and recovery from failures. Keep browser profiles out of the
shell and the desktop usable when the browser is closed, absent or has crashed.

### 4. Hardware and everyday-use qualification

Run the complete candidate on each selected physical model. Qualify GPU/display, networking,
Bluetooth, audio, power, suspend/resume and recovery. Measure a full workday against the reference
session using budgets fixed before qualification. Publish exact component/firmware combinations
and unsupported configurations; a VM pass is insufficient.

**Acceptance:** every [release requirement](RELEASE.md) has recorded passing evidence tied to the
artifact and hardware. Publish installation, backup, offline recovery, update and support
instructions with the image. Until then, keep artifacts labeled as development images.

Keep a feature in the program that owns it. Introduce a shared library when two callers need the
same behavior, and a service only when something must own state beyond a window's lifetime.
