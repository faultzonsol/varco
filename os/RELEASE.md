# Varco OS release requirements

These are acceptance requirements for an everyday-use OS release under the
[architecture](ARCHITECTURE.md). They are not descriptions of features available today.
There is no qualified Varco OS image or physical hardware target yet. Every gate below is pending.

## Release record

Keep a record with each candidate's artifacts, outside generated source files. It must identify:

- The source commit, Cargo lockfile, toolchain, build recipe, base snapshot, package versions,
  firmware, licenses, system/application versions and artifact digests.
- The authenticated release metadata and signing identity, with verification and recovery instructions.
- The exact VM configuration and physical models tested, including component and firmware versions.
- The old and new deployments used for update tests, their persistent-state versions and test results.
- Logs and results for each gate, unresolved defects and the reason for any unsupported configuration.
- A maintainer responsible for release/security updates, the support period and the recovery documentation.

Record an actual pass or failure against an artifact. Source review, a screenshot, a mock service,
a headless launcher check or a successful Cargo build cannot replace installed-system evidence.
An everyday-use release remains blocked while any required gate is pending or failing. Do not
hide a required failure by narrowing the test after the run. Scope changes must be documented
before qualification and reflected in the installer and supported-hardware list.

## Image and boot

- Rebuild from recorded inputs on a clean builder. Compare manifests and artifact contents; explain
  any nondeterministic outputs before calling the build reproducible.
- Boot the artifact through UEFI in QEMU/OVMF and from USB on every supported physical model.
  Verify firmware, storage, display, keyboard, login, shutdown and subsequent cold boots.
- Exercise a missing/corrupt deployment and failed candidate boot. Reach the retained deployment
  or recovery environment without relying on the desktop, browser or network.
- Check the documented boot trust policy, image authentication and recovery-key procedure.

## Installation and user data

- Install to a disposable empty disk. Present the target disk, exact destructive changes and an
  explicit confirmation before writing. Verify that other attached disks remain unchanged.
- Reject unsupported firmware, hardware, disk layouts and insufficient capacity before writing.
  Publish the supported installation modes; do not imply dual-boot support without testing it.
- Complete first boot with an ordinary user and no shared default credentials. Verify the selected
  keyboard, locale, time zone and offline login after removing the installation medium.
- Exercise cancellation and interruption at partitioning, image transfer and boot setup. Recover
  or restart installation through documented steps; do not claim a partially written disk is bootable.
- Test disk encryption, unlocking and recovery where offered. Verify user-file and configuration
  persistence across updates and rollback, and restore a backup from the recovery environment.

## Updates and rollback

- Update an installed release to its candidate using authenticated metadata and verified payloads.
  Reject tampered/incomplete payloads, wrong architectures and incompatible state migrations.
- Interrupt downloads, deployment writes, boot-file writes and first boot. Test full disks and
  network loss. The previous working deployment remains recoverable at every activation boundary.
- Confirm a healthy candidate only after the documented system and session health checks pass.
  Exercise a failed login service and failed compositor; they must not confirm the candidate.
- Exhaust the candidate boot-attempt limit and observe fallback. Also perform a manual rollback
  after a confirmed update, without a network or working graphical session.
- Verify rollback of system state and application profiles after migrations. User files remain
  intact. Test the documented signing-key rotation and recovery procedure.

## Desktop and applications

- Use the Rust compositor and native launcher, panel, notifications, Files, Settings and terminal.
  Verify keyboard navigation, focus return, input methods and accessibility with real applications.
- Install, launch, update and remove applications through the supported distribution path. Test
  desktop entries, default handlers, files/URLs with spaces and non-ASCII names, and a missing app.
- Exercise clipboard, drag and drop, portals/screen sharing, multi-monitor scaling and hotplug.
  Run the declared Wayland and XWayland application compatibility set.
- Lock and unlock the session and suspend while locked. On wake and display reconnection, protected
  content must remain hidden until authentication succeeds. Record compositor-crash recovery behavior.
- End the shell, browser and one device service separately. Other applications remain usable where
  their dependencies allow; errors are visible, and the session has a documented recovery path.
- Run a maintained browser meeting its security requirements. Keep Varco Browser's own release
  gates independent; its current [limitations](../SECURITY.md) are not resolved by packaging it in an OS.

## Devices and everyday use

- On every supported model, connect/reconnect Wi-Fi, wired networking where present, and Bluetooth
  peripherals. Exercise audio playback, capture, volume, mute and output switching.
- Exercise brightness, battery reporting, charging, lid close, shutdown, restart, suspend/resume and
  peripheral reconnect through repeated cycles, with logs identifying the hardware and image.
- Test denied permissions and stopped/restarted services. Settings must show observed system state
  after a change made outside Varco, and recover after services return.
- Run a full workday workload on each supported model. Record crashes, idle CPU, memory, frame
  times, input responsiveness and battery use against the same workload on the reference session.
  Set measurable acceptance budgets from that baseline before candidate qualification.

## Security maintenance and release decision

Verify privilege boundaries for installed services, authorization for destructive operations,
session locking, network exposure and secret handling. Keep recovery logs useful without copying
credentials or browser profiles. Confirm upstream security update sources for every retained
system component and a working path to publish, verify and recover a security update.

Publish only the hardware and installation modes with passing results. The release notes must
link the release record, known limitations, update instructions, support policy and offline recovery
steps. A development image can precede this qualification; it must not be presented as the
everyday-use OS release. Use the existing [private reporting path](../SECURITY.md#report-a-problem)
for security findings.
