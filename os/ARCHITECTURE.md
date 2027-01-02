# Varco OS architecture

## Decision and scope

Varco OS targets a complete Linux desktop for everyday use on declared hardware: install it,
connect devices, run applications, suspend, update and recover without losing user files.
The Linux kernel runs directly on the hardware. A custom kernel is outside this architecture.

Write new Varco product components in Rust: compositor, shell, native applications, settings,
installer and update coordinator. Reuse maintained system infrastructure where it provides
hardware support, compatibility or a tested privilege boundary. This is a Rust product on Linux,
not a claim that every dependency is Rust. Rust alone does not establish safety or performance.

The [development disk](ROADMAP.md#boot-the-development-disk) starts a temporary session in QEMU.
The [roadmap](ROADMAP.md) describes the work. The [release requirements](RELEASE.md) define
when an installed system can be called ready for everyday use.

## Component ownership

| Layer | Decision | Current implementation |
| --- | --- | --- |
| Kernel, drivers and firmware | Use maintained Linux and redistributable firmware. Record versions and security updates in each image. | Debian amd64 kernel and modules in the live disk. OVMF runs outside the disk. |
| System base | Use Debian 13 packages from a recorded snapshot for the initial image. Keep package resolution in the image build. | `prepare` stages files for Debian live-build. The VM builder assembles the system from verified packages. |
| Boot and service management | Reuse a maintained UEFI bootloader, systemd, udev and D-Bus. Do not write a Rust PID 1 or bootloader for language uniformity. | systemd-boot, systemd, udev and D-Bus run inside the guest. |
| Device and session services | Integrate NetworkManager, BlueZ, PipeWire/WirePlumber, UPower, logind and polkit through their supported interfaces. | The panel and Settings share [varco-system](../desktop/system): PipeWire through `wpctl`, NetworkManager, BlueZ and logind over D-Bus, battery and backlight from the kernel. The live image carries PipeWire, WirePlumber, logind and polkit. polkit asks for the password in a dialog of the panel; the [rules](system/usr/share/polkit-1/rules.d/50-varco.rules) let the person at the computer set the time and use disks that are plugged in without one. UDisks2 mounts those in Files, CUPS prints, `ddcutil` sets the light of external displays. The [list for real computers](hardware.list) has the firmware too: NVIDIA cards use the free drivers. UPower is open. |
| Display server | Build a Rust Wayland compositor with Smithay. | The [niri build](compositor) uses Smithay on DRM/KMS and is the only session. Without a graphics card, Mesa draws on the processor. |
| Desktop and applications | Use Rust and shared Varco UI for the shell, panel, notifications, Files, Settings and terminal. Keep each application's lifetime independent. | The panel, Start, Files, Terminal and Settings use GPUI. The panel serves notifications and the light or dark preference over D-Bus. The [lock screen](../desktop/lock) is a separate program on the session-lock protocol. |
| Installation and updates | Build Rust tools around complete, versioned system images, atomic activation and a recoverable previous deployment. | Not implemented. |
| Application distribution | Keep application installation separate from the OS deployment. Integrate Flatpak and desktop entries; build host system packages into the OS image. | [My Apps](../desktop/README.md#my-apps) installs per-user AppImages and creates desktop entries. [varco-pkg](packages) installs standalone Debian commands in the guest home. npm supports project and user-local installs. My Apps searches Flathub and installs its apps for one person. The panel answers for the [desktop portal](https://flatpak.github.io/xdg-desktop-portal/): files, the screen, light or dark. |
| Browser and engine | Keep independent release and process boundaries. A browser failure must not end the desktop session. | The live image can carry Varco Browser from its own package, the one people download. Its engine is Servo with our patches, and pages run in closed processes. |

polkit is retained: it is the privilege boundary that logind, NetworkManager and BlueZ ask, and a second one in Rust
would have to be trusted as much. The image takes `polkitd` from the Debian snapshot with its default rules, so its
version, license and security updates are those of the other packages in the manifest. Without it logind refuses to wait
and the computer may sleep before the screen is locked. The session has no agent, so nothing that needs a password is allowed.

Keep retained components visible in the image manifest, with versions, licenses and an update
source. Existing C media helpers and build scripts are not converted merely to change the language
count. Replace a retained component only after its Rust replacement meets the same functional,
compatibility and recovery requirements. A library binding does not make its implementation Rust.

Debian is an initial implementation choice, not Varco's product identity. Replacing it requires a
separate base-system decision with working builds, security maintenance and migration evidence.
Do not remove the Debian references from scripts while they still depend on Debian live-build.

## Development disk

The VM disk uses GPT with a FAT32 EFI System Partition and a partition named `varco`. OVMF finds
systemd-boot at the removable-media path. The boot entry loads the Debian kernel and a small initramfs,
whose [first program](live/init) mounts the system from the other partition: a compressed SquashFS, read
as it is used, under an overlay that keeps in memory what changes. Then systemd runs as PID 1, creates the user and home, and starts
udev, D-Bus, logind, the GLib schema cache and seatd. The [session service](live/varco-live.service)
runs the desktop as user `varco`. seatd manages access to the guest display and input devices for
the video group. The panel draws Start itself. The session keeps the panel, the lock screen, the browser and
every application in separate processes.

The [VM packages](live.list) and [desktop packages](varco.list.chroot) come from the same
Debian main and security snapshots. Advance those indexes and rebuild to change package
versions. This development recipe has no signed Varco release, Secure Boot qualification,
login prompt or physical disk installer. The installed-system layout remains a separate decision.

The optional [persistent VM home](ROADMAP.md#keep-the-guest-home-between-boots) uses a second
virtio disk. The host creates a new file using e2fsprogs and checks its ownership, format and
filesystem before attaching it. The same open file descriptor identifies it throughout
validation and QEMU startup. Firmware boots only the OS image. The [guest mount service](live/varco-home.service)
uses the data disk serial to mount it at `/home/varco` with `nosuid,nodev` before the compositor starts.
A failed mount blocks that session. The default VM starts without the data disk.

## Process isolation

The [session service](live/varco-live.service) runs with a private temporary directory,
a restrictive umask and read-only system directories. Its privileged [startup helper](live/app-groups)
sets up cgroup v2 limits before the desktop starts. Start, the panel and application shortcuts
place their children in these groups before execution. Descendants inherit the group.

| Group | Memory limit | Task limit |
| --- | --- | --- |
| All managed apps combined | All but a fifth, and all but 2 GiB from 10 GiB on | 16,384 |
| Each built-in app, all instances together | 70% | 512, Terminal 4,096 |
| Other desktop entries combined | As all managed apps | 12,288 |
| All `varco-isolate` commands combined | 70% | 512 |

There is no ceiling on the processor: one would stop a game in the middle of a frame. When all of it
is asked for, the compositor, the panel and the lock screen come first, ten to one.
Flatpak puts each app in a group of its own of the user manager, outside these.

The compositor, panel and lock screen stay outside the application budget. Under memory pressure a
built-in app loses all of its processes together, and other programs the largest one. The desktop service can continue.
These limits contain accidental resource exhaustion. Ordinary apps run under the same UID
with access to the same files and session sockets. D-Bus activation and launches outside
the managed paths can run elsewhere. The browser retains its [own limitations](../SECURITY.md).

For [explicit command isolation](ROADMAP.md#isolate-a-command), `varco-isolate` requires
its resource group and [bubblewrap](https://manpages.debian.org/trixie/bubblewrap/bwrap.1.en.html).
It creates private mount, PID, user, network, IPC, UTS and cgroup namespaces, drops capabilities,
disables nested user namespaces and sets no-new-privileges. The command sees read-only `/usr`,
private `/proc`, minimal devices and temporary storage. It receives no inherited session
environment, terminal or desktop sockets. This profile shares the guest kernel. Graphical
games would require a separate policy for restricted display, graphics and sound access.

The optional `--hardened` host profile limits QEMU devices and enables its seccomp sandbox.
It does not change how ordinary graphical applications run inside the guest. The process
still runs under the invoking host account. See [QEMU security](https://www.qemu.org/docs/master/system/security.html).

## System image and state

The installed system uses a read-only, versioned system deployment. A deployment identifies the
matching kernel, initramfs, root filesystem and Varco system programs as one release. Users do not
run package upgrades against the active root. Debian's package manager is used to assemble images;
application updates follow their own supported installation path.

Keep user files, secrets and machine configuration outside the replaceable system image. Define
the persistent paths, ownership and migration rules before implementing the installer. Separate
machine identity, system service data and application profiles; not all of `/var` can be assumed
safe to share between two system versions.

Use two bootable system deployments, current and candidate, with a retained known working
deployment after activation. Reserve enough disk space for both and for interrupted downloads.
The image milestone must choose and document the on-disk layout, root image format and bootloader
integration before installation work depends on them. A live-build tree alone does not implement
these deployment semantics.

State migrations must either remain readable by the previous deployment or have a recoverable
snapshot/backup restored with it. Never call switching the root image a successful rollback if the
previous version can no longer read its state. Application profile migrations have the same rule.

## Update and recovery contract

1. Download a complete candidate or verified delta into inactive storage. Verify its authenticated
   release metadata, target architecture, compatibility and payload integrity before activation.
   Use established signing libraries; a checksum beside a download is not release authentication.
2. Stage the matching boot files and root image without changing the running deployment. Recover
   safely from insufficient space, network loss and interruption during staging or boot-file writes.
3. Atomically select the candidate for a bounded boot attempt. Keep the known working deployment
   selectable locally, with no network or graphical session required.
4. Confirm the candidate only after required mounts, services, login and desktop startup succeed.
   Opening the launcher is not a sufficient health check. An unconfirmed or failed candidate must
   return to the known working deployment through the bootloader's documented retry policy.
5. Retain the previous deployment after confirmation for manual rollback. Never erase user files
   as part of automatic recovery. Recovery is not a substitute for a backup of those files.

The privileged helper accepts a fixed set of installation/update operations and validated inputs.
Desktop applications remain unprivileged; use polkit for authorization. Do not expose arbitrary
shell commands through a root service. Document the boot-attempt limit, health checks, deadlines,
state migration and recovery procedures before implementing automatic activation.

Release signing keys, rotation, offline recovery and the boot trust chain must be documented and
tested before release. Signed update metadata and UEFI Secure Boot are separate protections; state
exactly which is supported. Include disk encryption and recovery-key handling in the installer plan.

## Desktop boundary

The Rust compositor owns outputs, input routing, focus, window placement and the session-lock
protocol. The shell owns launcher, panel and desktop interactions; system services own device
state. Shared UI code owns neither browser profiles nor privileged system state.

Develop the compositor nested, then qualify it on DRM/KMS hardware. Smithay is a foundation, not a
finished desktop. Before it becomes the default, verify clipboard, input methods, accessibility,
mixed-scale displays, hotplug, screen sharing/portals, application compatibility, locking and
suspend/resume. Include native Wayland clients and an explicit XWayland compatibility policy.

The everyday-use Varco release requires the Rust compositor and native core applications to meet
the release gates. Retain Mesa, libinput and
other required system dependencies even when accessed through Rust.

## Supported hardware and delivery boundary

Start qualification with x86_64 UEFI, QEMU/OVMF and a small set of physical Intel/AMD integrated-GPU
machines supported by Mesa. This is a target, not a support claim. Select exact models and record
GPU, Wi-Fi, Bluetooth, audio, storage and firmware versions before declaring hardware support.
QEMU results cannot qualify physical GPU behavior, battery use or suspend/resume.

No physical model is qualified yet. Additional architectures, legacy BIOS and discrete-GPU
configurations need their own evidence before entering the supported matrix. The installer must
detect unsupported conditions and explain them before changing a disk.

The OS, desktop applications and browser can have separate source versions. A system release pins
the versions it integrates and qualifies them together. Browser availability and default selection
must respect the existing [browser security limitations](../SECURITY.md). A usable OS must still
provide a maintained browser while Varco Browser is being qualified.

An everyday-use release requires the complete [release record](RELEASE.md), including installation,
updates, recovery and physical hardware results. Development images are useful engineering
artifacts, but never evidence by themselves that the installed product is ready.
