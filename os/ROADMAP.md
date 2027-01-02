# Varco OS

The target is an installable Linux system for everyday use on declared hardware, with Varco's
desktop, applications, installer and update tools written in Rust. Keep the Linux kernel, drivers
and mature system services. Debian 13 is the initial base used to assemble the system image.

The [architecture](ARCHITECTURE.md) defines ownership, image/state boundaries and the update contract.
The [release requirements](RELEASE.md) cover installation, atomic updates, rollback, recovery and
physical hardware qualification. No everyday-use OS release is complete until all those gates pass.
The [browser and engine](../ROADMAP.md) continue to ship independently.

## What runs now

The [niri session](compositor/README.md) runs a Rust Wayland compositor and the following
Rust applications. It needs no graphics card: without one the processor draws.

The VM starts on a desktop with a panel along the bottom. Click an app's icon in the panel to open
it, or **Start**, the arch at the end of the panel, for all of them. Drag a title bar to move the window, drag a border
to resize it and double-click the title bar to maximize or restore it. Click an app's
icon again to focus its window, minimize it or bring it back; with several windows it lists them, and the right button has its menu. Use Alt+Tab to switch windows,
Super+Left and Super+Right, or a drag to the left or the right edge, to put two windows side by side, and Super+D or the strip in the
corner to show the desktop. See the [complete shortcut list](compositor/README.md#run-and-inspect-the-session).

| Program | Try it |
| --- | --- |
| [Start](../desktop/shell) | Click **Start** or press Super+Space or Ctrl+Esc. It has every app, the files used last, and one search over apps, files of the home folder, pages of Settings, sums and the web. Ctrl+P keeps the chosen app in the panel. |
| [Browser](../browser) | On a disk built with `--with-browser`. Ctrl+L to type an address or words to search for, Alt+Left to go back. [What works in it](../browser/README.md#what-works-and-what-does-not). |
| [Files](../desktop/files) | Super+E opens the home folder. Copy, move, rename and throw away files; what is thrown away waits in the trash and Ctrl+Z undoes the last action. Space looks at a file without opening it. [All its keys](../desktop/README.md#files). |
| [Notepad](../desktop/notepad) | Super+N toggles quick notes. Open files in tabs, preview Markdown, tables or notebooks and see what changed. A text that was not saved is offered again. |
| [Viewer](../desktop/viewer) | Open a picture and walk its folder, read a PDF page after page, play video and audio. Media uses FFmpeg. |
| [Monitor](../desktop/monitor) | Ctrl+Shift+Escape shows processor, memory, disk and network, and ends the program that uses too much of them. |
| [Mail](../desktop/mail) | Search Start for Mail. [Sign in with an address and a password](../desktop/README.md#mail). |
| [Terminal](../desktop/terminal) | Super+Enter starts Bash on a pseudoterminal using [Alacritty's Rust terminal library](https://github.com/alacritty/alacritty/tree/master/alacritty_terminal). Tabs, search and links. Drag to select and use Ctrl+Shift+C or Ctrl+Shift+V to copy or paste. |
| [Settings](../desktop/settings) | Super+I. Light, dark or automatic colours for every app, backgrounds, panel, the order of its apps, clock, notifications, sound, network, Bluetooth, [displays](../desktop/README.md#settings), lock screen, default apps, keyboard layout, time zone. Ctrl+F searches the pages; in a narrow window the first icon opens them. Preferences are saved in `$XDG_CONFIG_HOME/varco/desktop.json` or `~/.config/varco/desktop.json`. |
| [Panel](../desktop/panel) | On every display: apps, windows, the state of the computer and the clock. Super+A or the icons at the right open quick settings; Super+V or the clock the notifications and the month. |
| [Lock screen](../desktop/lock) | Super+L. Choose its password in Settings: it then also locks after some minutes away. |

Files does not search inside files yet, nor open archives with a password.
Terminal programs that ask for the mouse receive its events. Hold Shift to select text over them.
Mail and Chat keep their accounts in the [secret storage](#what-the-secret-storage-protects) of the session and open without asking again.
Sound goes through WirePlumber, Wi-Fi and cables through NetworkManager, Bluetooth through BlueZ: the session shows
those controls where they answer, and a VM has neither radio. Suspend, restart
and shut down appear where logind allows them without an administrator. A Bluetooth
keyboard is paired by typing on it the code that Settings shows. Pairing with codes was tried with a stand-in for BlueZ, not yet with real devices.
NVIDIA cards use the free drivers, nouveau with NVK: games run slower than with the maker's own, and CUDA is not there.

![Settings, on the page for colours and backgrounds](../docs/varco-settings.png)

A development disk boots in QEMU from UEFI to this session. By default, all changes disappear
at shutdown. You can [keep the guest home](#keep-the-guest-home-between-boots) on a separate
virtual disk. Login, installation, updates, recovery and hardware qualification remain open.

## Boot the development disk

Use an x86-64 Linux builder with the [native build dependencies](../README.md#build).
Install the [compositor build dependencies](compositor/README.md#build) too. On Debian 13 install the
following VM tools as well.

```sh
sudo apt install python3 apt ca-certificates debian-archive-keyring curl dpkg kmod cpio zstd \
  squashfs-tools fdisk mtools qemu-system-x86 qemu-system-gui ovmf e2fsprogs
```

As an ordinary user, run these commands at the repository root. The builder includes the entire
`target/varco-live/config/includes.chroot` tree prepared by `os/prepare`.
Use a release build to keep the boot image small.

```sh
cargo build --locked --release -p varco-shell -p varco-panel -p varco-lock -p varco-files -p varco-terminal -p varco-settings -p varco-pkg -p varco-mail -p varco-monitor -p varco-viewer -p varco-notepad -p varco-chat
os/prepare
os/compositor/build --release
os/build-live --with-browser varco_*_amd64.deb
os/run-live
```

`--with-browser` takes the browser's Debian package: that of a [release](https://github.com/faultzonsol/varco/releases)
or of [your own build](../CONTRIBUTING.md#publishing-a-version), with its FFmpeg, its licenses and the Debian packages it
names. Remove the option to build a desktop without a browser. The Rust compositor comes from a pinned GitHub revision and builds in its
own Cargo workspace under `target/rust-compositor`.

[build-live](build-live) resolves the session and [boot packages](live.list) together using
the [pinned Debian indexes](#record-the-debian-session-packages). It needs Python 3.11 or newer
and network access. The same `--keyring PATH` option applies here. Each downloaded package must
match its recorded SHA-256 digest. The cache is in `target/debs`. The builder extracts packages
without running maintainer scripts and creates the partition and FAT filesystem in a regular
file without mounting anything.

The number of the system is in [VERSION](VERSION) and what each version brought in [notes](notes). Settings shows both on its page
About. [How a version is published](../CONTRIBUTING.md#publishing-a-version-of-varco-os). The disk can be written to a USB stick;
`os/run-live --usb` starts it as one.

[run-live](run-live) boots `target/varco-vm/varco.img` with QEMU and OVMF, four virtual CPUs,
4 GiB of RAM, a virtual display and a virtio network adapter. It uses KVM when available and otherwise
requests software emulation. Pass `--ovmf DIRECTORY` if `OVMF_CODE_4M.fd` and `OVMF_VARS_4M.fd`
are outside `/usr/share/OVMF`. Each boot uses a fresh variable store and a temporary disk overlay.

Ordinary interactive boots, including `--persistent`, use QEMU user networking with IPv4 NAT and
no forwarded ports. The guest uses NetworkManager for DHCP and DNS, and the Debian CA bundle for TLS. Use `--offline` to remove the virtual adapter.
The desktop starts without waiting for connectivity. The guest terminal includes `ip`,
`getent` and `curl` for checking routes, name resolution and HTTPS.

For interactive boots, `--graphics auto` checks for an accessible DRM render node, QEMU's GTK
display and a working VirGL device with EGL. If the check succeeds the desktop uses host OpenGL.
Otherwise QEMU uses the software path. The launcher prints its choice. Use `--graphics software`
if the display driver has problems, or `--graphics virgl` to try the accelerated device directly.
Headless tests use software rendering so QEMU can capture the display.

### Isolate a command

For a disposable offline VM, run `./os/run-live --hardened` on the host. This mode requires
KVM, an unprivileged user and QEMU with seccomp support. It opens the OS disk read-only,
keeps writes in guest RAM, omits the network adapter and uses software graphics. It rejects
`--persistent` and VirGL. QEMU still has the host user's file permissions.

Inside Varco Terminal, use the following commands to try a private home or share one file.

```sh
varco-isolate -- sh -c 'echo "$HOME" && ls -a'
printf 'one line\n' > sample.txt
varco-isolate --input sample.txt -- wc -l /input
```

The [Rust launcher](packages/src/bin/varco-isolate.rs) runs non-interactive commands from
the image. It can also run a standalone executable or script with
`varco-isolate --input ./program -- /input`. Choose a regular file up to 64 MiB.
The program sees a read-only copy at `/input`. It gets no desktop connection, audio,
GPU or external network. Its private files disappear on exit. The launcher combines
stdout and stderr, replaces control and non-ASCII bytes with `?` except for tabs and
newlines, and prints up to 1 MiB after the command exits. It stops a command that
exceeds this limit. A setup failure never retries outside the sandbox.

`./os/run-live --hardened --test` exercises both layers. The [guest checks](live/check-isolation)
also run in `--test-network` so they cover a guest with a network adapter. Normal graphical
apps share the session. See the [isolation limits](ARCHITECTURE.md#process-isolation).

### Browser and desktop tests

Open Varco Browser and press **Ctrl+L**, type `example.com` and press **Enter**.
This is the same browser people install, so [what it sends](../browser/README.md#what-it-sends-and-to-whom) and its
[limits](../SECURITY.md#what-protects-you-and-what-does-not-yet) are the same.

The system stays compressed on the disk and is read as it is used; only what changes is in memory. The disk with
Varco 0.6.1 is 681 MiB, and this is what is left when it has `https://example.com/` open, on 1 January 2027:

| Memory of the machine (`--memory`) | Left for the person |
| --- | --- |
| 4 GiB, what `os/run-live` gives | 2.9 GiB |
| 2 GiB | 1.1 GiB |
| 1 GiB | 0.1 GiB: it opens the page, and little more |

Run `os/run-live --test-network` for a headless test that contacts `https://example.com/`.
It verifies the DHCP route, DNS and HTTPS as user 1000. With the browser installed it also
types the domain into the address bar, checks the resulting window title and captures
`target/varco-vm/network.png`. Check `target/varco-vm/serial.log` for guest diagnostics.
The `--test` and `--test-home` modes always boot offline.

![Varco Terminal and Files showing the same home, in dark](../docs/varco-session.png)

Run `os/run-live --test` for a headless boot. The test opens the optional browser, uses the
terminal to create a folder and a file, searches for Files, then opens Settings.
A [guest probe](live/check-session) checks mapped windows as user 1000, the file in the
guest home, that a sleep would wait for the lock screen, the panel layer and the Show desktop cycle. The password is typed right after
Super+L and the search right after Super+Space, over a terminal that writes down what it gets: it must get nothing. Inspect `workspace.png`, `launcher.png`, `browser.png` (when
included), `lock.png`, `search.png`, `desktop.png`, `settings.png`, `about.png`, `notes.png`, `minimized.png`, `restored.png` and `serial.log` in `target/varco-vm`.
Each test replaces these files and stops QEMU after capturing the desktop.
The [two-boot test](#keep-the-guest-home-between-boots) also checks graceful shutdown.

The adjacent `manifest.json` records the source revision, recipe and lockfile hashes, package
versions, payload digests, staged files and disk digest. The launcher can come from an earlier
build, so its digest identifies the supplied binary independently of the recipe revision.
Keep this manifest and the logs together with the disk. Disk IDs, file timestamps and the
builder's tools can still affect the bytes.

### Install graphical apps in the guest

Open **My Apps** from Start or **Applications** in the Files sidebar. Review a
Linux x86-64 type 2 AppImage and drag the package to the folder or choose **Install**.
The app appears in Start and only runs when opened. Use **My Apps** to remove it.
See the [walkthrough and permissions](../desktop/README.md#my-apps).

The default VM forgets installed apps at shutdown. Start with
`os/run-live --persistent` to [keep the guest home](#keep-the-guest-home-between-boots).
The hardened profile always uses a temporary home.

### Install command-line tools in the guest

Press Super+Enter to open the terminal. Node.js, npm, npx, APT and dpkg are included
in the live image. Run these commands in the guest as the regular desktop user.

```sh
node --version
npm --version
mkdir example && cd example
npm init -y
npm install is-number
node -e 'console.log(require("is-number")(42))'
```

npm installs project dependencies in the current project. Its global prefix defaults
to `~/.local`. The terminal includes `~/.local/bin` at the end of the command search path.
Use a [persistent guest home](#keep-the-guest-home-between-boots) to keep project files
and tools after shutdown.

For standalone Debian commands, refresh the signed Debian 13 indexes after boot. This
example installs, runs and removes GNU Hello.

```sh
apt-get update
apt-cache show hello
varco-pkg install hello
hello
varco-pkg list
varco-pkg remove hello
```

The [Rust installer](packages) checks APT's plan, downloads the requested archive
with APT, extracts it under `~/.local/share/varco/packages` and links regular
executables from its `usr/bin` into `~/.local/bin`. It refuses plans that need
other packages, and leaves existing commands alone. It does not configure services,
run maintainer scripts or relocate absolute data paths. Tools that depend on those
features need integration at image build time.

The [dpkg inventory](package_inventory.py) records the image payloads as unpacked.
The desktop account cannot run system-wide `apt-get install` or upgrades. Rebuild
the image with changes to [live.list](live.list) for additional base packages.
The live session keeps APT indexes and download caches under `/run/varco/apt`.
Interactive queries use current Debian mirrors. Image builds use the recorded snapshot.

Run `os/run-live --test-packages` on the host for a disposable online check. It uses
the npm registry and Debian mirrors, runs a small Node.js project, installs and removes
`hello` as UID 1000 and saves a terminal capture in `target/varco-vm/packages.png`.

### Keep the guest home between boots

Run `os/run-live --persistent` to keep files in `/home/varco`. This works with either build of
the development disk. Rebuild an older disk with `os/build-live` first. The runner needs
`e2fsprogs` on the host. The first run creates a private 1 GiB ext4 disk at
`~/.local/share/varco-os/development/home.img`. An absolute `XDG_DATA_HOME` replaces
`~/.local/share`. Only the guest mounts it. What changes in the rest of the system stays in memory and goes at shutdown. Starting `os/run-live`
without options leaves the data disk detached.

**To shut down, open Start, click the power icon and then Log out.** You can also press Super+Shift+E and
choose **Log out**. Wait for the VM to power off.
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

The boot check creates a fresh temporary data disk. It starts the desktop as user 1000,
writes the first boot ID to a file in the mounted home and exits the session. A second boot
with fresh UEFI variables must read that same file and have a different boot ID. Both guests
must power off. The host checks the filesystem read-only before and after each boot.
The logs are `target/varco-vm/VarcoHomeWrite.log` and `target/varco-vm/VarcoHomeRead.log`.
Neither this test nor `--test` attaches the regular data disk.

## Run and verify

Use the [Linux build dependencies](../README.md#build). To run only the launcher on your current
desktop, use `cargo run --locked -p varco-shell`. For the browser action, put an installed Varco on
`PATH`. No browser is required to build the shell or check the session.

From the repository root, with Sway, grim, gnome-keyring, secret-tool, dbus-run-session, gdbus, python3-dbusmock, desktop-file-utils, a Mesa Vulkan
driver and what [the compositor needs](compositor/README.md#build) installed, run the same checks as [desktop CI](../.github/workflows/desktop.yml).

```sh
cargo test --locked -p varco-documents -p varco-mail-core -p varco-metrics -p varco-player -p varco-system -p varco-lock -p varco-shell -p varco-panel -p varco-settings -p varco-terminal -p varco-files -p varco-preferences -p varco-windows -p varco-ui -p varco-pkg -p varco-mail -p varco-monitor -p varco-viewer -p varco-notepad -p varco-chat
cargo build --locked -p varco-shell -p varco-panel -p varco-lock -p varco-settings -p varco-terminal -p varco-files -p varco-preferences -p varco-windows -p varco-ui -p varco-pkg -p varco-mail -p varco-monitor -p varco-viewer -p varco-notepad -p varco-chat
python3 -B -m unittest discover -s os
os/prepare target/debug/varco-shell
os/compositor/build
dbus-run-session -- os/test-niri
```

[os/prepare](prepare) stages the Rust desktop apps, the package tool, licenses, session entry and compositor configuration in
`target/varco-live/config/includes.chroot` and the [package list](varco.list.chroot) under
`config/package-lists`. With no argument it expects a native release build. It writes only to the
build tree. Run it on the target architecture. The package list covers the session and its tools.
Each run creates a fresh staging tree.
The live VM signs in automatically and stores the home directory without encryption.
Keep personal accounts off this development image.

The [VM builder](#boot-the-development-disk) adds the kernel, system tools and boot configuration.

[os/test-niri](test-niri) uses the session as a person does, on the compositor it is installed with. niri draws in the
window of a headless Sway, and gets the keys and the clicks from it. The check opens Start and the applications, walks the
windows, also from the list of an app in the panel, and the files of the desktop, takes screenshots, changes the keyboard layout, locks the screen, has it lock before a sleep
that a stand-in for logind announces, and waits for it to lock by itself after
`varco-lock` was replaced, as an update does. At the end it opens the ways to leave with Ctrl+Alt+Delete and logs out.
It also validates the desktop entries. It leaves a picture of each step in `target/niri-pictures`; on GitHub they are in the `session-on-niri` file of the run. What niri
does with a graphics card and real displays is not seen there. Use `os/run-live --test` for the separate guest boot test.

### What the secret storage protects

`gnome-keyring` answers for `org.freedesktop.secrets`. The live session opens without a password, so there is none to
unlock a keyring with, and [open-keyring](live/open-keyring) makes one that has no password, in `~/.local/share/keyrings`.
A second question at each start would protect the accounts, and a key kept beside them would only look as if it did.

- It keeps the accounts from other users of the computer: only their owner can read the file. Without
  a data disk it is gone when the session ends.
- It does not keep them from who holds the disk or a copy of the home folder, as the file is not encrypted, nor
  from the programs of the same session, which may ask the storage as Mail does. The lock screen covers an open session and
  does not lock the storage.

When a login manager opens the session with a password, install `libpam-gnome-keyring`: the login unlocks a keyring encrypted
with that password. `open-keyring` belongs to the live session only and never touches a keyring that is there.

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

Qualify the Smithay-based niri session on physical DRM/KMS hardware. Record its focus, latency, idle CPU,
memory and frame-time there.

Extend file operations, notification handling and multiple-display support.
Verify desktop-entry visibility, locale and activation with Flatpak. Use PipeWire/WirePlumber, NetworkManager,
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
