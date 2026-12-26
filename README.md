# Varco

A web browser in Rust, on the [Servo](https://servo.org) engine, and the engine by itself, for other Rust apps to show
web pages in.

Work in progress: the engine is here, the browser's own window is on its way.

| Folder | What it is |
| --- | --- |
| `crates/engine` | `varco-engine`: Servo on a thread of its own. Commands go in, events and pictures of the page come out; no GUI toolkit is needed. On macOS it goes through the system's WebKit. |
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

Servo is large: have 8 GB of memory. Videos and sounds in pages play through the `ffmpeg` program, when the app names one.

## Test

The page tests open small pages in the engine and compare them with what Firefox does. They need a display and OpenGL,
the DejaVu and Liberation fonts, and `ffmpeg`:

```sh
sudo apt install xvfb ffmpeg fonts-dejavu fonts-liberation
xvfb-run -a cargo test -p varco-engine --test local_page -- --ignored
```

## Licence

[MPL-2.0](LICENSE), as Servo. The crates in `vendor` keep their own.
