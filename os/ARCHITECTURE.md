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
| Device and session services | Integrate NetworkManager, BlueZ, PipeWire/WirePlumber, UPower, logind and polkit through their supported interfaces. | The panel and Settings share [varco-system](../desktop/system): PipeWire through `wpctl`, NetworkManager, BlueZ and logind over D-Bus, battery and backlight from the kernel. The live image carries PipeWire, WirePlumber, logind and polkit. polkit is there for logind, which asks it whether a program may hold a sleep: the [lock screen](../desktop/lock) does, until it covers the session. UPower and polkit prompts are open. |
| Display server | Build a Rust Wayland compositor with Smithay. | The [niri build](compositor) uses Smithay on DRM/KMS and is the only session. Without a graphics card, Mesa draws on the processor. |
| Desktop and applications | Use Rust and shared Varco UI for the shell, panel, notifications, Files, Settings and terminal. Keep each application's lifetime independent. | The panel, Start, Files, Terminal and Settings use GPUI. The panel serves notifications and the light or dark preference over D-Bus. The [lock screen](../desktop/lock) is a separate program on the session-lock protocol. |
| Installation and updates | Build Rust tools around complete, versioned system images, atomic activation and a recoverable previous deployment. | [varco-setup](setup) writes the system and its [window](../desktop/install) asks. Updates are not implemented. |
| Application distribution | Keep application installation separate from the OS deployment. Integrate Flatpak and desktop entries; build host system packages into the OS image. | [My Apps](../desktop/README.md#my-apps) installs per-user AppImages and creates desktop entries. [varco-pkg](packages) installs standalone Debian commands in the guest home. npm supports project and user-local installs. Flatpak integration remains open. |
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

## Disk of a version

`os/build-live` makes the four files of a version in `target/varco-vm/version`: the system (a compressed SquashFS), the
kernel, the first part of the start (an initramfs of Debian's own systemd, without a shell prompt) and the entry of the
boot menu. Around them it makes one disk that starts from a USB stick: GPT, a FAT32 partition `varco-live-start` with
systemd-boot at the removable-media path, and the system in `varco-live_<version>`. There systemd puts an overlay over the
system that keeps in memory what changes (`systemd.volatile=overlay`), and the session opens by itself for the user `varco`.

The [VM packages](live.list), the [hardware's](hardware.list), the [programs'](programs.list) and the
[desktop's](varco.list.chroot) come from the same Debian snapshots. Advance those indexes and rebuild to change package
versions. The builder works under fakeroot, so every file has the owner its package gives it.

On a computer greetd opens the session: at once from a stick, after the [login screen](../desktop/lock) on an installed
system. The desktop is a [service](base/usr/lib/systemd/user/varco-session.service) of the person's own systemd, and logind
gives it the display and the input devices. The session keeps the panel, the lock screen, the browser and
every application in separate processes.

The optional [persistent VM home](ROADMAP.md#keep-the-guest-home-between-boots) uses a second
virtio disk. The host creates a new file using e2fsprogs and checks its ownership, format and
filesystem before attaching it. The same open file descriptor identifies it throughout
validation and QEMU startup. Firmware boots only the OS image. The [guest mount service](base/usr/lib/systemd/system/varco-home.service)
uses the data disk serial to mount it at `/home/varco` with `nosuid,nodev` before the compositor starts.
A failed mount blocks that session. The default VM starts without the data disk.

## Process isolation

The [session service](base/usr/lib/systemd/user/varco-session.service) runs with a restrictive umask, over a system that
is read only. Its [startup helper](live/app-groups) sets up cgroup v2 limits before the desktop starts. Start, the panel and application shortcuts
place their children in these groups before execution. Descendants inherit the group.

| Group | Memory limit | Task limit | CPU quota |
| --- | --- | --- | --- |
| All managed apps combined | 80% of guest memory | 1,024 | 80% of all CPUs |
| Each built-in app, all instances together | 70% | 512 | Shared aggregate |
| Other desktop entries combined | 70% | 512 | Shared aggregate |
| All `varco-isolate` commands combined | 70% | 512 | Shared aggregate |

The compositor, panel and lock screen stay outside the application budget. A group can
lose all of its processes together under memory pressure. The desktop service can continue.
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

### On the disk

One ext4 file system has everything, and the versions of the system are files on it:

| Place | What it is |
| --- | --- |
| `/home` | The home folders, mounted at `/home`. |
| `/varco/system/varco-os_<version>.squashfs` | The system in use, and the one before or the next. Mounted read only as `/`. |
| `/varco/var`, `/varco/root` | Mounted at `/var` and `/root`. What the packages bring to `/var` is in the system, and systemd-tmpfiles puts there what is missing. |
| `/varco/etc` | The changes made to `/etc`, over the one of the system (overlayfs). |
| `/varco/room` | Empty and as large as a version: a disk that fills up still has the place of the next one. |
| `/varco/before.json` | The system that was there before, until it is removed. |

The whole file system is at `/data`. The kernel, the first part of the start and the boot menu (systemd-boot, one entry a
version) are on a FAT32 partition of the start, mounted at `/boot` only for who changes it. Beside them `machine.cpio` says
which partitions this computer has and what keyboard types the password of an encrypted disk. Every version is given it, so
the files of a version are the same for everybody and can be signed.

At each start [the first part](initrd/usr/lib/varco/data) opens the disk if it is encrypted, checks the file system before
anything is read from it, and puts the folders together. Damage that e2fsck does not repair by itself stops the start: the
screen says so, and the repair begins only if the person types it.

An empty disk, or free space on one, gets two new partitions: `varco-start` (1 GiB, always our own) and `varco-data`, which can
be encrypted with LUKS2. Until the second has its name the installation is not finished, and the installer may clear what is there.

### In the place of another Linux

A computer with a Linux on one ext4 partition gives its place to Varco OS without moving a file. `/varco` is made on the
file system that is there, its `/home` is used where it is, and its partition of the start gets our boot menu.

Why not shrink it and make partitions of our own: resize2fs moves the blocks of files without a journal, so a power cut in
the middle can cost some of them, and the file it can write to go back would need another disk. New files go through the
journal of ext4. A cut leaves an unfinished folder and nothing else.

What this costs: the versions take their room from the person's, which is why `/varco/room` is there, and the partition of the
start has to hold two versions of ours beside what the old system keeps on it. The installer measures both and refuses if they do not fit.

The order of the writing is what makes it safe to cut:

1. The whole file system is read by `e2fsck -fn`. Not clean, damaged, asleep, on a disk that says it is failing, encrypted, LVM,
   btrfs, with Windows or with home elsewhere: refused, in words.
2. The system goes to `/varco.new`, is read back and compared, and gets the account of the person (name, number, groups and
   password as they were), the host name, language, time zone, keyboard, networks, paired devices and printers. Then the folder becomes `/varco`.
3. The boot menu and the files of the start, with an entry for the old system.
4. The firmware's list. Until here the computer starts the old system, as if nothing had been done, and a new attempt clears
   what the cut one left. From here on it starts Varco OS.

The old system stays and can be started: from the boot menu, or once from Settings. It writes the start too, with its own
updates, so at each start Varco OS [looks](setup/src/before.rs): it puts itself first in the firmware's list again, and says so
in Settings, or says which file of the start is missing.

When the person says that all is well, Settings shows what is to go. The system's own folders are removed. What lies outside
the home folders and may be theirs (`/opt`, `/srv`, `/usr/local`, `/etc`, data in `/var`, folders nobody knows) is listed, and what
they keep moves to a folder in their home. The plan is written first, and a start after a cut goes on from it.

Use two bootable system deployments, current and candidate, with a retained known working
deployment after activation.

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
