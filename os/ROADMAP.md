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
On Linux, type to filter applications from XDG desktop entries. Select a row with the
arrow keys and Enter or click it. GIO opens the selected desktop entry. Install
`libglib2.0-bin` on Debian to use this feature outside the VM.

The [session](sway.conf) starts the launcher under Sway. Super+Space shows or closes it, Super+Enter
starts a terminal and Super+Shift+E offers to end the session. Sway owns the windows, input and
outputs. The [status command](../desktop/shell/src/status.rs) provides buttons for Apps,
Files, Terminal and End session in Swaybar, alongside the clock and the guest home mode.
The [live desktop](../docs/varco-live.png) uses the [Arches wallpaper](../docs/arches.md).

A development disk boots in QEMU from UEFI to this session. By default, all changes disappear
at shutdown. You can [keep the guest home](#keep-the-guest-home-between-boots) on a separate
virtual disk. Login, installation, updates, recovery and hardware qualification remain open.

## Boot the development disk

Use an x86-64 Linux builder with the [native build dependencies](../README.md#build).
On Debian 13, the additional build and VM tools are available from the following packages.

```sh
sudo apt install python3 apt ca-certificates debian-archive-keyring curl dpkg kmod cpio zstd \
  fdisk mtools qemu-system-x86 ovmf e2fsprogs
```

As an ordinary user, run these commands at the repository root. Start with a clean staging
directory under `target/varco-live`. The builder includes its entire `config/includes.chroot` tree.
Use a release build to keep the boot image small.

```sh
cargo build --locked --release -p varco-shell
os/prepare
os/build-live
os/run-live
```

[build-live](build-live) resolves the session and [boot packages](live.list) together using
the [pinned Debian indexes](#record-the-debian-session-packages). It needs Python 3.11 or newer
and network access. The same `--keyring PATH` option applies here. Each downloaded package must
match its recorded SHA-256 digest. The cache is in `target/debs`. The builder extracts packages
without running maintainer scripts and creates the partition and FAT filesystem in a regular
file without mounting anything. The disk is for VM development only.

[run-live](run-live) boots `target/varco-vm/varco.img` with QEMU and OVMF, four virtual CPUs,
4 GiB of RAM, a virtual display and no network adapter. It uses KVM when available and otherwise
requests software emulation. Pass `--ovmf DIRECTORY` if `OVMF_CODE_4M.fd` and `OVMF_VARS_4M.fd`
are outside `/usr/share/OVMF`. Each boot uses a fresh variable store and a temporary disk overlay.
The default build omits the browser. Files opens Thunar and Terminal opens Foot.

To try the [native engine preview](../README.md#try-the-native-engine) inside the VM,
run `os/build-live --with-native-browser` in place of `os/build-live`. This builds the
preview in `target/native-preview` and includes its binary and licenses in the guest.
Select Varco Browser in the launcher to open the offline `about:varco` demo.
With this option the boot test also opens the browser and captures `browser.png`.

![Native browser, Foot terminal and Thunar side by side in the live VM](../docs/varco-session.png)

To check the guest without a visible VM window, run `os/run-live --test`. It waits for the
launcher, opens the terminal with Super+Enter, then searches for Thunar and opens its
desktop entry. A [guest probe](live/check-session) reports windows observed by Sway under
user ID 1000. Inspect `launcher.png`, `search.png`, `desktop.png` and `serial.log` in `target/varco-vm` after
the run. Each test replaces these files. The test stops QEMU after capturing the desktop.
It does not check graceful shutdown.

The adjacent `manifest.json` records the source revision, recipe and lockfile hashes, package
versions, payload digests, staged files and disk digest. The launcher can come from an earlier
build, so its digest identifies the supplied binary independently of the recipe revision.
Keep this manifest and the logs together with the disk. Disk IDs, file timestamps and the
builder's tools can still affect the bytes.

### Keep the guest home between boots

Run `os/run-live --persistent` to keep files in `/home/varco`. This works with either build of
the development disk. Rebuild an older disk with `os/build-live` first. The runner needs
`e2fsprogs` on the host. The first run creates a private 1 GiB ext4 disk at
`~/.local/share/varco-os/development/home.img`. An absolute `XDG_DATA_HOME` replaces
`~/.local/share`. Only the guest mounts it. The OS still runs from RAM. Starting `os/run-live`
without options leaves the data disk detached.

**To shut down, click End session or press Super+Shift+E, then select Log out.** Wait for the VM to power off.
Closing QEMU directly can interrupt writes. If the file is unclean, damaged or unexpected,
the runner refuses to boot with it. Keep a copy and inspect it offline. The runner never
repairs or reformats an existing file.

A new `os/build-live` replaces the system disk and manifest and leaves `home.img` in place.
Stop the VM before rebuilding. Only one runner can use the output directory at a time.
All checkouts share this home by default. Back it up while the VM is off.
The guest logs in automatically and this file is unencrypted.
Use it for development data only. There is no migration or rollback of application profiles.

To verify persistence without using any existing home data, run these checks.

```sh
python3 -B os/test_vm_home.py
os/run-live --test-home
```

The boot check creates a fresh temporary data disk. It opens the launcher as user 1000,
writes the first boot ID to a file in the mounted home and exits the session. A second boot
with fresh UEFI variables must read that same file and have a different boot ID. Both guests
must power off. The host checks the filesystem read-only before and after each boot.
The logs are `target/varco-vm/VarcoHomeWrite.log` and `target/varco-vm/VarcoHomeRead.log`.
Neither this test nor `--test` attaches the regular data disk.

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
The [VM builder](#boot-the-development-disk) adds the kernel, system tools and boot configuration.

[os/test-session](test-session) checks the session entry and Sway configuration and waits for a
Wayland surface with the launcher's app ID on a headless output. This exercises the staged
binary on the host. Use `os/run-live --test` for the separate guest boot test.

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

The development disk starts an ordinary user automatically. Extend it with an authenticated
login, a firmware policy, independent rebuild evidence and a recovery boot path.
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

Extend application discovery and build a persistent panel, notifications, Files, Settings and a
terminal in Rust. Verify desktop-entry visibility, locale and activation with Flatpak. Verify GPUI's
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
