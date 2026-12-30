# Varco

Varco brings a **Linux desktop**, a **web browser** and an **embeddable web engine** together in
one Rust workspace. **Varco OS** is the Linux system we're building for everyday use, with
Varco's desktop, applications and system tools written in Rust. Linux supplies the kernel and
drivers; Debian 13 supplies the initial system base. See the [OS architecture](os/ARCHITECTURE.md)
for the boundary between Varco's code and the system components we reuse.

The browser, panel, file manager, terminal and settings window share native GPUI controls
and run as separate programs. The [panel](desktop/panel) holds the taskbar, Start and notifications.
You can run the browser on another desktop or build the whole desktop without a web engine.

The [development disk](os/ROADMAP.md#boot-the-development-disk) boots a live desktop
in QEMU. You can [keep your home folder](os/ROADMAP.md#keep-the-guest-home-between-boots)
on a separate virtual disk. Installation on physical hardware, atomic updates, rollback and recovery remain
[release requirements](os/RELEASE.md).

[Download Varco Browser](https://github.com/faultzonsol/varco/releases/latest) ·
[Run from source](#build) · [Varco OS roadmap](os/ROADMAP.md) · [Engine roadmap](ROADMAP.md#moving-from-servo-to-varco-engine)

![The Varco desktop with Start open: apps, recent files and the search](docs/varco-live.png)

<a id="the-parts"></a>

## What you can run today

| Component | Current state | Start here |
| --- | --- | --- |
| [**Varco OS**](os) | An x86-64 UEFI disk boots Debian 13 into a Wayland session. Use [niri](os/compositor) with VirGL or Sway with software rendering. | [Boot in QEMU](os/ROADMAP.md#boot-the-development-disk) |
| [**Varco Desktop**](desktop/shell) | Use the Start menu, taskbar and overlapping windows for [Files](desktop/files), [Terminal](desktop/terminal) and [Settings](desktop/settings). The panel has quick settings, notifications with a history, a calendar and the session controls; the screen can lock with a password. | [Desktop and shortcuts](os/ROADMAP.md#what-runs-now) |
| [**Desktop apps**](desktop/README.md) | Write quick notes, edit documents, view PDFs and media, see what uses the computer, or keep up with email over IMAP and SMTP. | [Shared components and setup](desktop/README.md) |
| [**Varco Chat**](desktop/chat) | A native client for Telegram: write, send files, search and reply. It is not on the disk image and needs an API ID of your own. | [Setup, limits and where the session is kept](desktop/chat/README.md) |
| [**Varco Browser**](browser) | A standalone browser with tabs, private windows and downloads. Built-in extensions include AdBlock and Volume Booster. | [Install and use the browser](browser/README.md) |
| [**Varco Engine**](crates/engine) | The default backend uses [Servo](https://servo.org) with [local patches](vendor/README.md). The independent Rust backend handles local interactive pages and a Linux HTTPS reader. | [Embed a page in Rust](crates/engine/README.md) |
| **Varco UI** | Every window shares controls, sizes, light and dark palettes, icons and fonts. | [Guide to the look](crates/ui/README.md) |

## Install

The [Linux and Windows downloads](https://github.com/faultzonsol/varco/releases/latest) are for
**Varco Browser**. Check the [installation guide](browser/README.md#install) for package formats and
checksums. Keep your usual browser for banking and primary accounts until the
[security limitations](SECURITY.md#what-protects-you-and-what-does-not-yet) are resolved.

<a id="what-works-and-what-does-not"></a>
<a id="what-it-sends-and-to-whom"></a>
<a id="if-you-run-a-website"></a>

[Browser capabilities and limits](browser/README.md#what-works-and-what-does-not) ·
[Privacy and network requests](browser/README.md#what-it-sends-and-to-whom) ·
[For website operators](browser/README.md#if-you-run-a-website)

## Build

Install Rust with [rustup](https://rustup.rs) and run commands from the repository root.
The [toolchain file](rust-toolchain.toml) selects stable Rust. On Debian or Ubuntu, install the
native UI dependencies first.

```sh
sudo apt install build-essential pkg-config libfontconfig1-dev libfreetype-dev \
  libx11-dev libxcb1-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev mesa-vulkan-drivers libasound2-dev ffmpeg
```

### Native desktop and OS

Follow the [disk build instructions](os/ROADMAP.md#boot-the-development-disk) to include
the Rust compositor and HTTPS reader with `os/build-live --with-niri --with-native-browser`.
Then run `os/run-live` to boot Varco OS. Use `os/run-live --persistent` to save files in the guest home between boots.
Both modes use IPv4 NAT. Pass `--offline` to disable networking or run `os/run-live --test-network`
to check DHCP, DNS and HTTPS against `example.com`.
The terminal includes [Node.js, npm, APT and a user-local package installer](os/ROADMAP.md#install-command-line-tools-in-the-guest).
This development VM logs in automatically and stores the home unencrypted. Select the power icon on the taskbar
and **Log out** to shut it down cleanly.

The commands below start individual applications on your current Linux desktop.
The [Wayland session test](os/ROADMAP.md#run-and-verify) runs separately without replacing your desktop.

```sh
cargo run --locked -p varco-shell
cargo run --locked -p varco-files
cargo run --locked -p varco-terminal
cargo run --locked -p varco-notepad
cargo run --locked -p varco-mail
```

### Browser

Install the additional engine and media dependencies, then run the browser.

```sh
sudo apt install cmake python3 libclang-dev libasound2-dev libegl1 libgles2 ffmpeg
cargo run --locked --release -p varco-browser
```

Cargo builds the [browser package](browser/Cargo.toml) as `target/release/varco`. To launch that
build from the desktop, run `PATH="$PWD/target/release:$PATH" cargo run --locked -p varco-shell`.
See [browser build notes](browser/README.md#build) for Windows, macOS and hardware video decoding.

### Try the native engine

The browser and example can open the same local `about:varco` page. Select **How pages work**
to visit `about:layout`, then try Back and Forward in the browser. Resize the window to
see the text wrap. The example also accepts a trusted HTML file after `--`. The browser
uses a separate preview profile. The `native` feature alone keeps these pages offline
and disables scripts.

```sh
cargo run --locked -p varco-example --no-default-features --features native
cargo run --locked -p varco-browser --no-default-features --features native
cargo test --locked -p varco-engine --no-default-features --features native
```

On Linux, use the same [HTTPS reader](crates/engine/src/reader) as the VM.
Press **Ctrl+L** and type a domain or HTTPS URL. The reader accepts HTML and plain text
up to 2 MiB. It shows links, simple GET forms, PNG, JPEG and WebP images and a subset of
page styles, including rules that respond to window width. Links within a paragraph
stay in the sentence. Following a link to a section of the current page keeps the
document open. Use **Alt+Left** and **Alt+Right** to revisit earlier positions.
Images and stylesheets must share the page's HTTPS origin. Set
`VARCO_TEXT_ONLY=1` before launch to skip these requests and ignore page styles.
Remote scripts remain [future work](ROADMAP.md#moving-from-servo-to-varco-engine).
To try the local JavaScript runtime, open `about:interactive` and click **Count a click** twice.

```sh
cargo run --locked -p varco-browser --no-default-features --features reader
cargo run --locked -p varco-example --no-default-features --features reader -- https://example.com/
cargo test --locked -p varco-engine --no-default-features --features reader
```

## Use it in your app

The [GPUI example](crates/example/src/main.rs) opens one web page in a native window. It uses
`varco-view` for drawing and input. Applications with their own UI can use `varco-engine` directly
and receive frames and events. See the [integration guide](crates/engine/README.md) for startup,
page processes and frame handling.

```sh
cargo run --locked --release -p varco-example -- https://servo.org
```

## Test

A plain `cargo test --locked` runs the [default workspace members](Cargo.toml) without Servo.
For the browser UI, launcher and extensions, run the focused tests below. The browser uses a
[stand-in](browser/src/standin.rs) in this configuration.

```sh
cargo test --locked -p varco-ui -p varco-shell -p varco-view -p varco-browser -p varco-extensions --no-default-features
```

[Wayland session test](os/ROADMAP.md#run-and-verify) · [Engine page tests](crates/engine/README.md#test) ·
[AdBlock test](crates/extensions/README.md#test) · [Performance tests](perf/README.md)

## Contribute

Start with the [project roadmap](ROADMAP.md) or the [OS roadmap](os/ROADMAP.md).
The [contributor guide](CONTRIBUTING.md#where-shared-code-goes) explains where code belongs.
[Report a bug](https://github.com/faultzonsol/varco/issues) or [report a security issue privately](SECURITY.md#report-a-problem).

## License

Varco uses the [Mozilla Public License 2.0](LICENSE). Vendored dependencies retain their own licenses.
Varco is independent of the Servo project.
