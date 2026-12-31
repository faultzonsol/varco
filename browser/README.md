# Varco Browser

A standalone Rust browser with a native GPUI window and a [Servo-based engine](../crates/engine/README.md).
You can use it independently of [Varco Desktop and Varco OS](../os/ROADMAP.md).

[Download for Linux and Windows](https://github.com/faultzonsol/varco/releases/latest) ·
[Features and limitations](#what-works-and-what-does-not) · [Privacy](#what-it-sends-and-to-whom) ·
[Build from source](#build) · [Project overview](../README.md)

**Use your usual browser for banking and primary accounts.** Read the
[security limitations](../SECURITY.md#what-protects-you-and-what-does-not-yet) before using Varco.

![A Wikipedia article open in Varco Browser](../docs/wikipedia.png)

## Install

Choose an archive and the matching `SHA256SUMS` from the same
[release](https://github.com/faultzonsol/varco/releases). The packages are unsigned.
A checksum lets you compare your download with the file listed in that release.

| Platform | Package | Installation |
| --- | --- | --- |
| Debian 13 or Ubuntu 24.04 and later, amd64 | `varco_<version>_amd64.deb` | With one matching file in the folder, run `sudo apt install ./varco_*_amd64.deb`. |
| Linux x86-64 with glibc 2.39 or later, Wayland or X11 | `varco-<version>-linux-x86_64.tar.gz` | Extract the archive and run `./varco` inside its folder. |
| Windows 10 or 11, x64 | `varco-<version>-windows-x86_64.zip` | Extract the entire archive and open `varco.exe`. Leave the bundled DLLs beside it. |

On Linux, run `sha256sum -c --ignore-missing SHA256SUMS` in the download directory and check that
your file reports `OK`. On Windows, use `certutil -hashfile <filename> SHA256` and compare the result
with its entry in `SHA256SUMS`. Windows may warn about the unsigned executable.

macOS builds are for development. The release workflow packages Linux and Windows.
Varco can notify you of a new release if you opt in. You install updates yourself.

## What works, and what does not

The browser supports tabs, multiple windows, private browsing, session restore, history, bookmarks,
downloads, find in page, zoom, themes and site notifications. It can handle links from other programs
and import bookmarks and history from Firefox, Chrome, Edge and Chromium.

**The window** has one bar: the way back, the address in the middle, `…` and the window's buttons. Everything
else is in `…`, with its key beside it. What is needed now and then comes by the address and goes again: the
speaker while a page plays, the arrow while a file arrives or until you look at it. In a window under 640 wide
Forward and Reload are in `…` too.

**Tabs** sit at the left as icons, in a column as high as the window whose names open while the pointer rests on
it. **Settings → Appearance** keeps the names in sight, or puts the tabs across the top. **Ctrl+Shift+A** finds
an open or recently closed tab by a word of its title or address. Right-click **Back** for the pages
visited earlier in a tab.

**The address** is plain text until you click it or press **Ctrl+L**. It opens in its place, on the sites you
visit most. Type an address, words to search for, a sum to work
out, or the name of something Varco does, such as “clear browsing data”. `@tabs`, `@bookmarks` and
`@history` search one place alone, and `@` with a search engine's keyword searches there once.
**Settings → Search** adds engines of your own.

**Bookmarks** go in folders. The star names a page and files it, and the bookmarks page moves, edits and
finds them. Import and export use the HTML file other browsers read. **History** is grouped by day, with
a search, and can be cleared for the last hour, day or week, or all of it. The icon, zoom and volume kept of a
site go with its last visit, unless it is a bookmark or a shortcut. **Downloads** stay listed after a restart, unless
they came from a private window.

**Reading view** (F9) shows an article alone, in a size and width you choose. Varco takes it from the
open page and sends nothing. The book beside the address appears when a page seems to hold one.
**Save page** (Ctrl+S) downloads the page's HTML again, without its images.

Each window works from the keyboard. **Tab** moves through the controls, **F10** opens the menu and
**Ctrl+/** lists the shortcuts.

**Settings → Extensions** controls AdBlock, Volume Booster and [local filter lists](../crates/extensions/README.md).
Both built-in extensions start enabled. The switches also apply to private windows. Reload an open
page after changing its filters.

The **speaker** at the right of the address appears while a page plays sound, or when its volume is not 100%. It sets
that tab’s volume. Right-click a tab and choose **Volume…** at any time. Start at 100% and increase gradually. The [Volume Booster controls](../crates/extensions/README.md#volume-booster)
include presets, per-site preferences and a separate Extreme mode. The speaker on a tab still
toggles mute. Disabling Volume Booster restores 100% in every window immediately.

The tabs at the side, the folders of bookmarks, reading view, saving a page, the extensions and the volume of a tab came
with 0.5.0. The [notes of each release](../packaging/notes) say what is in it.

| ![GitHub](../docs/github.png) | ![A video on YouTube](../docs/youtube.jpg) |
| --- | --- |
| ![OpenStreetMap](../docs/map.jpg) | ![A private window](../docs/private.png) |

The video and the map are shown in earlier builds. *Big Buck Bunny* © Blender Foundation,
[CC BY 3.0](https://creativecommons.org/licenses/by/3.0/). Map ©
[OpenStreetMap contributors](https://www.openstreetmap.org/copyright).

Manual checks have included Wikipedia, GitHub, MDN, docs.rs, The Guardian, OpenStreetMap and YouTube.
Site behavior can change. Some pages render incorrectly, and some sites' verification checks can block access.

- Camera and microphone calls, geolocation, protected video, password storage, sync and printing are incomplete or unavailable.
- The extension loader accepts local network filter lists. Chrome and Firefox add-ons are unsupported.
- Windows builds disable WebGL because of graphics driver crashes. Emoji render in one color.
- Continuous animation can keep the CPU busy even when the page looks mostly still.

### Earlier measurements

The project recorded these figures with a packaged build on a 2015 Intel Core i5-6400 desktop
with integrated graphics, Debian 13, Wayland and a 1440 × 940 window. For a comparison of current
builds, use the [performance runner](../perf/README.md).

| Workload | Recorded result |
| --- | --- |
| First window | 0.14 s warm, 0.35 s cold |
| One MDN tab | 470 MB plus 270 MB for graphics |
| Five tabs on different sites | 770 MB plus 290 MB for graphics |
| Static page | 0–0.1% CPU |

## What it sends, and to whom

The [Linux reader](../crates/engine/src/reader) used by the development VM has a separate network path.
It requests the HTTPS address you open, follows up to five HTTPS redirects and uses the
system trust store. It can also request up to eight images and two stylesheets from the
final HTTPS origin. These requests can tell a site which resources you viewed. Launch with
`VARCO_TEXT_ONLY=1` to skip them and ignore page styles. The browser handles links to a
section of the current page locally. Returning from a different page can fetch the document
again. The reader sends search terms to your selected search provider and uses the HTML
endpoint for DuckDuckGo. Some providers
require scripts for verification. The reader has no cookie jar, remote scripting,
extension filtering or update checks. It shows the destination of supported GET forms.
Pressing Enter or selecting Submit sends the visible fields in the URL. This can put their
values in browsing history. Do not enter sensitive information.

Varco Browser has no telemetry or account service. Network activity includes the following.

- **Websites** receive your requests and can load resources from other sites. Third-party cookies are
  allowed. The built-in AdBlock list ships locally and has no automatic subscription updates.
- **Your search provider** receives a search when you submit words in the address bar. DuckDuckGo is
  the default. Suggestions while typing come from local history and bookmarks.
- **The system resolver** looks up domain names. Windows may also contact a certificate issuer to
  check certificate status.
- **GitHub** receives a request when you choose **Look now** or enable daily update checks. The
  [update checker](src/update.rs) uses a separate request without browser cookies. GitHub sees your IP address.

### Local data

The profile contains unencrypted history, bookmarks, cookies, settings and site data.
Set `VARCO_PROFILE` to choose another folder. The browser uses these [default locations](src/store.rs).

| System | Profile |
| --- | --- |
| Linux | `$XDG_DATA_HOME/varco`, falling back to `~/.local/share/varco` |
| Windows | `%LOCALAPPDATA%\Varco` |
| macOS | `~/Library/Application Support/Varco` |

Import reads temporary copies of the other browser's files and imports bookmarks and up to 50,000
visits. It skips passwords and cookies. Private windows keep site data separate and clear it when you
close your last private tab, in any window. Bookmarks you add there and the files you download remain. A crash can leave private data or media
in temporary storage.

Downloads and graphics driver caches can live outside the profile. Registering Varco as the default
browser can create `~/.local/share/applications/varco.desktop` on Linux or entries under
`HKCU\Software\Clients\StartMenuInternet\Varco`, `HKCU\Software\Classes\VarcoURL` and
`HKCU\Software\RegisteredApplications` on Windows. Windows notifications can also register
`HKCU\Software\Classes\AppUserModelId\varco`.

## If you run a website

Look for `Varco/` in the browser's user agent. The current [engine](../crates/engine/src/engine.rs)
appends the Varco version to Servo's user agent. For example, a Linux build can report
`Mozilla/5.0 (X11; Linux x86_64; rv:153.0) Servo/0.9.0 Firefox/153.0 Varco/0.5.0`.

The browser exposes no remote debugging or WebDriver port. A second launch passes its request to the
running browser through the [local profile](src/single.rs). Other applications embedding Varco Engine
can identify themselves with `Browser::start_as` and mark automated tabs with `Command::Automated`,
which sets `navigator.webdriver`.

[Report a compatibility problem](https://github.com/faultzonsol/varco/issues) or
[report a security problem privately](../SECURITY.md#report-a-problem).

## Build

Follow the [workspace build instructions](../README.md#build). The Cargo package is `varco-browser`
and its executable is `varco`. To work on the window without compiling Servo, see the
[stand-in instructions](../CONTRIBUTING.md#the-computer-it-takes).

Windows builds use Visual Studio C++ tools, [LLVM](https://llvm.org) and Python 3. Point
`LIBCLANG_PATH` at LLVM's `bin` directory. The [Windows CI configuration](../.github/workflows/check.yml)
shows the compiler flags used for the Microsoft headers. macOS builds use Xcode's command line tools.

Varco looks for FFmpeg beside its executable and then on `PATH`. To build the Linux media helpers,
follow the prerequisites in [ffmpeg.sh](../packaging/ffmpeg.sh) and [video.sh](../packaging/video.sh).
From the repository root, run the following after building the release browser.

```sh
packaging/ffmpeg.sh linux target/media
packaging/video.sh target/media
cp target/media/ffmpeg target/media/varco-video target/release/
```

The Linux browser can use `varco-video` for hardware decoding when the graphics card and driver support it.
