# Varco

A web browser in Rust, on the [Servo](https://servo.org) engine, and the engine by itself, for other Rust apps to show
web pages in.

Work in progress: the engine and the browser's window are here, and have not run together yet. There is nothing to download so far.

| Folder | What it is |
| --- | --- |
| `crates/engine` | `varco-engine`: Servo on a thread of its own. Commands go in, events and pictures of the page come out; no GUI toolkit is needed. On macOS it goes through the system's WebKit. |
| `crates/view` | `varco-view`: a page as a [GPUI](https://www.gpui.rs) view, for the window of any GPUI app. |
| `crates/example` | `varco-example`: the smallest GPUI app with a page in it. |
| `crates/window` | `varco-window`: the browser: tabs, address bar, history, bookmarks, downloads, and settings. On macOS it shows no pages yet. |
| `crates/api` | `varco-api`: those commands, events and pictures, without the engine. |
| `crates/media-source` | `media-source`: what a page's `MediaSource` holds, for the engine's player. |
| `vendor` | Servo's crates with our changes: [what each one changes](vendor/README.md). |

## Build

The Rust toolchain comes by itself through [rustup](https://rustup.rs) (`rust-toolchain.toml`). On Debian and Ubuntu:

```sh
sudo apt install build-essential cmake pkg-config python3 libclang-dev libfontconfig1-dev libfreetype-dev \
  libasound2-dev libx11-dev libxcb1-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev
cargo build --release -p varco-engine --example probe
cargo run --release -p varco-engine --example probe -- https://servo.org
```

Windows wants Visual Studio's C++ tools, [LLVM](https://llvm.org) (`LIBCLANG_PATH` its `bin` folder), Python 3 and, when
the C++ library is newer than that Clang takes, `BINDGEN_EXTRA_CLANG_ARGS=-D_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH`.
macOS wants Xcode's command line tools; the engine there is WebKit, which lays its own views over the app's window
instead of giving pictures (`Browser::place`): `probe`, the page tests and, for now, `varco-view` are not for it.

Servo is large: a first build takes up to 6 GB of memory and 4 GB of disk. Have 8 GB of memory. Videos and sounds in pages play through the `ffmpeg` program, when the app names one.

## Use it in your app

```toml
[dependencies]
varco-engine = { git = "https://github.com/faultzonsol/varco" }
```

```rust
use varco_engine::{Browser, Command, Event, Incoming, Picture};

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

No `[patch]` is needed. Two things to know: Servo sets the program's global allocator, so an app can't set another, and
on Linux the engine uses the system's FreeType.

## Test

The page tests open small pages in the engine and compare them with what Firefox does. They need a display and OpenGL,
the DejaVu, Liberation and Symbola fonts, and `ffmpeg`:

```sh
sudo apt install xvfb ffmpeg fonts-dejavu fonts-liberation fonts-symbola
xvfb-run -a cargo test -p varco-engine --test local_page -- --ignored
```

## What it says to sites

Its own name: `Mozilla/5.0 (X11; Linux x86_64) Servo/0.9.0 Varco/0.1.0`. It does not pass for another browser, in that
or in anything else it sends.

An app with a name of its own can put it there, with `Browser::start_as` in place of `Browser::start`.

## Licence

[MPL-2.0](LICENSE), as Servo. The crates in `vendor` keep their own.
