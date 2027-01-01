# Varco Engine

`varco-engine` embeds web pages in a Rust program. The engine is [Servo](https://servo.org) with
[local patches](../../vendor/README.md); what comes next for it is in the
[roadmap](../../ROADMAP.md#the-engine-is-servo-with-our-patches). Your program and the engine exchange
[commands, events and frames](../api/src/lib.rs).

## Choose a starting point

| Your app | Example | What you provide |
| --- | --- | --- |
| GPUI window | [Minimal app](../example/src/main.rs) | Install the engine with `varco_view::set_engine` and create a `PageView`. The view draws frames, handles input and reports [page events](../view/src/lib.rs). |
| Another UI toolkit | [Frame consumer](examples/probe.rs) | Send commands, draw the returned pixels and acknowledge frames. The engine has no GPUI dependency. |
| Test or host with a fixed entry point | [Page executable](examples/page_process.rs) | Register a separate executable with `page_program` before starting the engine. |
| Message consumer or test double | [API types](../api/src/lib.rs) | Use `varco-api` for commands, events and frames without a renderer. |

Install the [build dependencies](../../README.md#build). From the repository root, try the GPUI window
or the probe. The probe prints events and acknowledges frames for ten seconds. Both need a graphical
environment.

```sh
cargo run --locked --release -p varco-example -- https://servo.org
cargo run --locked --release -p varco-engine --example probe -- https://servo.org
```

## Add the engine to another workspace

Use matching revisions for the Varco crates. This example pins a release. Include `varco-view` and
`gpui-kit` only for the GPUI integration.

```toml
[dependencies]
varco-engine = { git = "https://github.com/faultzonsol/varco", tag = "v0.6.2" }
varco-view = { git = "https://github.com/faultzonsol/varco", tag = "v0.6.2" }
gpui-kit = "=0.7.1"
```

Review the [release notes](../../packaging/notes) and [host compatibility checks](../../ROADMAP.md#check-an-app-with-its-own-view)
before changing the pin.

## Start the engine and handle frames

1. Call `varco_engine::page_process()` as the first statement of `main`, before argument parsing,
   logging or window creation. On Linux and Windows the engine starts the executable again for page
   processes. On macOS pages run inside the application. See [process isolation](../../SECURITY.md).
2. Call [`Browser::start`](src/lib.rs) once per process. Pass the profile directory, FFmpeg path and
   a callback for `Incoming` messages. Use `None` for an ephemeral profile. Use `Browser::start_as`
   to supply your application's user agent. Forward incoming messages from the engine thread to your UI.
3. Send `Command::Open` with a tab ID, URL, device dimensions, scale and private mode. Keep a
   `Picture` per tab. On `Incoming::Frame`, apply the changed BGRA tiles with `Picture::update`.
   Send `Command::FrameShown` for that tab when ready for the next frame.
4. Handle [events](../api/src/lib.rs) including dialogs, permissions and crashes. Distinguish a single
   tab's `Event::Crashed` from `Incoming::Exited`, which means the engine stopped. Drop the browser
   on shutdown so it can flush the profile.

## Platform notes

- **Linux** uses system FreeType. The default view works with CPU tiles. To share GPU pictures,
  enable the view's `card` feature and apply the workspace's
  [GPUI patch](../../vendor/README.md#gpuis-drawing-for-the-browsers-window) in the host workspace.
- **Windows** needs the Microsoft C++ runtime. The [browser packaging script](../../packaging/package.sh)
  bundles `msvcp140.dll`, `vcruntime140.dll` and `vcruntime140_1.dll` beside the executable.
- **Allocator** configuration affects the entire application. Check the [engine manifest](Cargo.toml)
  before selecting a global allocator in your host.

## Test

The local page tests use a display, OpenGL, fonts, FFmpeg and OpenSSL. On Debian or Ubuntu, after
installing the build dependencies, run the following from the repository root.

```sh
sudo apt install xvfb xauth ffmpeg openssl fonts-dejavu fonts-liberation fonts-symbola
cargo build --locked -p varco-engine --examples
xvfb-run -a -s "-screen 0 1920x1080x24" cargo test --locked -p varco-engine --test local_page -- --ignored
```

The [test harness](tests/local_page.rs) checks local pages against recorded expectations.
See the [contributor guide](../../CONTRIBUTING.md) for adding cases and the
[performance runner](../../perf/README.md) for measuring a packaged browser.

The [web platform tests](https://github.com/web-platform-tests/wpt), all or the folders you name, run on
a [program of their own](examples/wpt.rs) with this engine, that their runner drives by WebDriver. The
browser has no WebDriver. The [script](wpt/run) downloads them, more than a gigabyte, at the revision that
Servo's own run has on [wpt.fyi](https://wpt.fyi), and [table.py](wpt/table.py) puts the two side by side.

```sh
cargo build --locked --release -p varco-engine --features webdriver --example wpt
xvfb-run -a -s "-screen 0 1920x1080x24" crates/engine/wpt/run target/release/examples/wpt report.json css/css-grid dom
crates/engine/wpt/table.py report.json
```

[known.txt](wpt/known.txt) has each test that does not pass whole, with how many of its checks do. `table.py --worse`
names those that pass less than that. `--known` writes it anew, from the folders of all the whole runs there are of the
engine as it is now, three at the least: of each test it keeps the worst run.
