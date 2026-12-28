# Varco

A web browser written in Rust, on [Servo](https://servo.org), the independent web engine. The same engine and page view
can be used on their own, to show web pages in any Rust app.

![Varco with a Wikipedia article open](docs/wikipedia.png)

**[Download for Linux and Windows](https://github.com/faultzonsol/varco/releases/latest)** · [What works](#what-works-and-what-does-not) ·
[What it sends](#what-it-sends-and-to-whom) · [For websites](#if-you-run-a-website) · [Use it in your app](#use-it-in-your-app) · [Security](SECURITY.md)

Varco is young. It is good for reading the web and for trying out Servo.
Please keep your usual browser for your bank and your main accounts, and see [why](SECURITY.md#what-protects-you-and-what-does-not-yet).

## Install

| System | File | How |
| --- | --- | --- |
| Debian 13, Ubuntu 24.04, or later | `varco_…_amd64.deb` | `sudo apt install ./varco_*_amd64.deb` |
| Other Linux of 2024 or later (glibc 2.39), Wayland or X11 | `varco-…-linux-x86_64.tar.gz` | Unpack it and run `varco` in the folder. |
| Windows 10 and 11, 64-bit | `varco-…-windows-x86_64.zip` | Extract it all, then open `varco.exe`. |

- **Windows warns you the first time**: "Windows protected your PC". The program is not signed, because a certificate
  costs money. If you trust this page, choose **More info**, then **Run anyway**. You can check the file against
  `SHA256SUMS` first: `certutil -hashfile varco-…-windows-x86_64.zip SHA256`.
- **Linux** does not warn. To check the files: `sha256sum -c --ignore-missing SHA256SUMS`.
- **There is no version for the Mac yet.**
- It does not update itself. The first empty tab asks whether to look for new versions; if you say yes, Varco tells you
  when there is one, and a click opens its page.

## What works, and what does not

| ![GitHub](docs/github.png) | ![A video on YouTube](docs/youtube.jpg) |
| --- | --- |
| ![OpenStreetMap](docs/map.jpg) | ![A private window](docs/private.png) |

<sub>In the pictures: *Big Buck Bunny*, © Blender Foundation, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/); the map, ©
[OpenStreetMap contributors](https://www.openstreetmap.org/copyright).</sub>

**Works:** tabs, several windows, private windows, history, bookmarks, downloads, find in page, zoom, a dark theme, sites'
notifications, tabs that come back after a restart, and bookmarks and history brought from Firefox, Chrome, Edge, or
Chromium. It can be the browser that opens the links of other programs. We used it on Wikipedia, GitHub, MDN, docs.rs,
the Guardian, OpenStreetMap, and YouTube, with sound and full screen.

**AdBlock** is on by default in this source tree. It blocks some advertising requests and hides common ad slots.
In **Settings → Extensions**, turn it off if a page breaks or [add a local filter list](crates/extensions/README.md).
The built-in rules ship with Varco and make no update requests. The switches apply to private windows too.

**Does not work yet:**

- **Some sites behind Cloudflare's check** ("Verify you are human") may not let you in. npm, DexScreener, and pump.fun
  opened by themselves when we tried them, once each and from one connection, on 27 December 2026; but Cloudflare decides
  at each visit, and the stricter kind, which shows a box to everybody, has not opened for us yet. Varco shows the check
  and leaves it alone: its own name is in every request, and nothing in it tries to get around a check.
- Some pages do not look right, or miss something that Chrome and Firefox have. Servo is not finished.
- Calls with a camera or microphone, location, Chrome or Firefox extensions, protected video (Netflix and the like), saved passwords,
  sync, and printing.
- On Windows, WebGL is off because of a crash with some graphics drivers, and emoji are drawn in one color.
- A page where something in view never stops moving, like the dot beside the bookmark on Wikipedia, takes about a quarter
  of one core on the computer below.

Measured with the packaged version on a desktop computer of 2015 (Intel Core i5-6400, built-in graphics, Debian 13,
Wayland), in a window of 1440 × 940:

| | |
| --- | --- |
| First window | 0.14 s, or 0.35 s when the program is not in memory yet |
| Memory, one tab (MDN) | 470 MB, and 270 MB for graphics |
| Memory, five tabs on five real sites | 770 MB, and 290 MB for graphics |
| Processor, on a page that stands still | 0% to 0.1% |

## What it sends, and to whom

Varco has no telemetry, no account, and no server of its own. It opens connections only for what you open:

- **The sites you visit**, and whatever their pages load from others. With an empty new tab it connects to nothing.
- **Your search engine**, when you press Enter on words that are not an address. DuckDuckGo to begin with; you can change
  it in the settings. What you type is not sent while you type: suggestions come from your own history and bookmarks.
- **Your system's DNS**, to find the sites' addresses.
- **GitHub, once a day, only if you say yes**, to know which version of Varco is the latest: the request says "Varco",
  with no cookies and nothing about you. GitHub sees your internet address, as any site does. The same happens when you
  press **Look now** in the settings.
- **On Windows, the authority that issued a site's certificate**: the system may ask it whether the certificate is still
  valid, and keeps the answer in a cache of its own.

Cookies from other sites inside a page are not blocked yet.

When you bring bookmarks and history from another browser, Varco copies that browser's files into a folder of its own,
reads the copies, and deletes them. It takes all the bookmarks and the last 50,000 visits. It does not read passwords or
cookies, and nothing of it leaves your computer.

History, bookmarks, and cookies stay on your computer, unencrypted, in `~/.local/share/varco` or `%LOCALAPPDATA%\Varco`.
Delete that folder and what is left is the files you downloaded; as with any program that draws with the graphics card,
the cache of its driver (`~/.cache/mesa_shader_cache_db`, for example); and on Windows, once a site has shown a
notification, the name "Varco" in the registry (`HKCU\Software\Classes\AppUserModelId\varco`). If you press the button
that makes Varco your default browser, it also writes `~/.local/share/applications/varco.desktop` when no package did
(Linux), or `HKCU\Software\Clients\StartMenuInternet\Varco`, `HKCU\Software\Classes\VarcoURL`, and a line in
`HKCU\Software\RegisteredApplications` (Windows). While Varco is open,
the videos of a page and what sites keep in a private window may be in your system's temporary folder. They are deleted
when you close them, but a crash can leave them there.

## If you run a website

- **How to recognize it.** Look for `Varco/` in the user agent. Every request says `Mozilla/5.0 (X11; Linux x86_64;
  rv:153.0) Servo/0.9.0 Firefox/153.0 Varco/0.4.1`, with the system in the parentheses: Servo's own name whole, then
  ours. The word Firefox is there because some sites give an old page to a name they do not know, and Servo puts it
  there too. Nothing else it sends is made to look like another browser's, and nothing in it answers or gets around a
  check meant to tell people from programs.
- **A person is using it.** The browser has no remote control: no WebDriver, no debugging port, no headless mode. It
  listens on no network port.
- **The engine can also be part of other apps**, under a name of their own or this one. An app that drives a page by
  program is meant to say so (`Command::Automated`): `navigator.webdriver` is then true, as
  [the standard](https://www.w3.org/TR/webdriver2/#interface) asks. Varco itself never does either.
- **If Varco gives you trouble**, or your site or service turns it away and you would like it not to, please
  [open an issue](https://github.com/faultzonsol/varco/issues), or write
  [in private](https://github.com/faultzonsol/varco/security/advisories/new) if it is about security.

## The parts

| Folder | What it is |
| --- | --- |
| `crates/window` | `varco-window`: the browser: tabs, address bar, history, bookmarks, downloads, and settings. |
| `crates/extensions` | `varco-extensions` loads local network rules and supplies the built-in AdBlock filters. |
| `crates/engine` | `varco-engine`: Servo on a thread of its own. Commands go in, events and pictures of the page come out; no GUI toolkit is needed. |
| `crates/view` | `varco-view`: a page as a [GPUI](https://www.gpui.rs) view, for the window of any GPUI app. |
| `crates/example` | `varco-example`: the smallest GPUI app with a page in it. |
| `crates/api` | `varco-api`: those commands, events and pictures, without the engine. |
| `crates/closed` | `varco-closed`: closes the process a page runs in: no files, no network, no other programs. |
| `crates/media-source` | `media-source`: what a page's `MediaSource` holds, for the engine's player. |
| `crates/gpu` | `varco-gpu`: videos that stay on the graphics card (Linux), and `varco-video`, the program in C that decodes them there. |
| `packaging` | How the downloads are made, with our own small build of FFmpeg for videos and sounds. |
| `vendor` | Servo's crates with our changes: [what each one changes](vendor/README.md). |

## Build

The Rust toolchain comes by itself through [rustup](https://rustup.rs) (`rust-toolchain.toml`). On Debian and Ubuntu:

```sh
sudo apt install build-essential cmake pkg-config python3 libclang-dev libfontconfig1-dev libfreetype-dev \
  libasound2-dev libx11-dev libxcb1-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev
cargo run --release -p varco-window
```

Windows wants Visual Studio's C++ tools, [LLVM](https://llvm.org) (`LIBCLANG_PATH` its `bin` folder), Python 3 and, when
the C++ library is newer than that Clang takes, `BINDGEN_EXTRA_CLANG_ARGS=-D_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH`.
macOS wants Xcode's command line tools.

Servo is large: a first build takes up to 6 GB of memory and 4 GB of disk. Have 8 GB of memory. Videos and sounds in pages
play through FFmpeg: the browser looks for `ffmpeg` beside itself, then in the `PATH`. On Linux the graphics card decodes
the videos if `varco-video` is beside that `ffmpeg`: `packaging/ffmpeg.sh linux made && packaging/video.sh made` makes
both in `made`, to copy beside the browser (`target/release`); what they need is at the top of each.
`cargo run --release -p varco-engine --example probe -- https://servo.org` tries the engine by
itself, without a window.

## Use it in your app

```toml
[dependencies]
varco-engine = { git = "https://github.com/faultzonsol/varco" }
```

```rust
use varco_engine::{Browser, Command, Event, Incoming, Picture};

varco_engine::page_process(); // The first line of `main`.

let (tx, incoming) = std::sync::mpsc::channel();
let browser = Browser::start(None, None, move |what| drop(tx.send(what)))?;
browser.send(Command::Open { tab: 1, url: "https://servo.org".into(), width: 1200, height: 800, scale: 1.0, private: false });
let mut page = Picture::default();
for what in incoming {
    match what {
        Incoming::Frame(frame) => {
            page.update(&frame); // BGRA pixels, to draw where you like.
            browser.send(Command::FrameShown { tab: 1 });
        }
        Incoming::Event(Event::Title { title, .. }) => println!("{title:?}"),
        _ => {}
    }
}
```

An app made with GPUI (`gpui-kit` 0.7.1) takes `varco-view` too, which draws the page and gives it the pointer, the keys
and the dialogs: [`crates/example`](crates/example/src/main.rs) is a whole app with it.

An app with a name of its own can give it to sites, with `Browser::start_as` in place of `Browser::start`.

The pages run in processes of their own, closed on Linux and Windows ([SECURITY.md](SECURITY.md)), and those are your app's
program, started again: with `page_process()` as the first line of its `main`, it becomes the process of a page when it
is started for that. `Browser::start` is an error without it. A program that can't have that line, such as a test, says
with `page_program` which one does ([an example](crates/engine/examples/page_process.rs)).

On Windows your app needs Microsoft's C++ runtime, which a new Windows does not have: put `msvcp140.dll`,
`vcruntime140.dll` and `vcruntime140_1.dll` beside its program, as [`packaging/package.sh`](packaging/package.sh) does for
the browser. The engine lets the pages' processes read the libraries that are there.

No `[patch]` is needed. With one, on Linux, `varco-view` shows a page that moves straight from the graphics card, as
the browser does: [`vendor/README.md`](vendor/README.md), at the end. Two things to know: Servo sets the program's
global allocator, so an app can't set another, and on Linux the engine uses the system's FreeType.

## Test

The page tests open small pages in the engine and compare them with what Firefox does. They need a display and OpenGL,
the DejaVu, Liberation and Symbola fonts, `ffmpeg` and `openssl`:

```sh
sudo apt install xvfb ffmpeg openssl fonts-dejavu fonts-liberation fonts-symbola
cargo build -p varco-engine --examples
xvfb-run -a cargo test -p varco-engine --test local_page -- --ignored
```

## Contribute

What there is to do, and where Varco is going, is in [ROADMAP.md](ROADMAP.md). Bug reports and pull requests are welcome:
[CONTRIBUTING.md](CONTRIBUTING.md). Security problems go
[in private](https://github.com/faultzonsol/varco/security/advisories/new).

## License

[MPL-2.0](LICENSE), as Servo. The crates in `vendor` keep their own, and the downloads have the licenses of everything in
them. Varco is not a project of Servo's, nor endorsed by it.
