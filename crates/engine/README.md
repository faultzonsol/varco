# Varco Engine

`varco-engine` embeds web pages in a Rust program. The default backend uses
[Servo](https://servo.org) with [local patches](../../vendor/README.md). The experimental
[native backend](src/native/mod.rs) renders trusted local documents without Servo. Both
exchange [commands, events and frames](../api/src/lib.rs) with the same view.

## Render a local page without Servo

Use the [native UI dependencies](../../README.md#build) for the two GPUI programs. The
engine tests alone need no window, network or graphics driver once Cargo has the dependencies.

```sh
cargo test --locked -p varco-engine --no-default-features --features native
cargo run --locked -p varco-example --no-default-features --features native
cargo run --locked -p varco-browser --no-default-features --features native
```

Both programs open [the demo](src/native/demo.html) at `about:varco`. Click **How pages work**
to open [Inside the page](src/native/inside.html) at `about:layout`. In the browser, try
Back and Forward. Each tab keeps its own history and restores its scroll position.
The browser accepts only these two built-in documents and keeps its files in the
`native-preview` subdirectory of the profile. The example also accepts one trusted UTF-8
HTML file after `--`, replacing the demo for that run.

Keep both Cargo flags. With the default features enabled, the programs choose Servo at
build time. There is no runtime fallback.

To embed pages, pass a resolver and an event callback to `native::Browser::start` as
in the [example](../example/src/main.rs). The worker calls the resolver when it needs a
document, including on reload. It strips the fragment before calling a resolver or loader.
Links resolve relative to the final document URL. Following a fragment link or moving
between history entries for the same document keeps the DOM, form values and script context.
The [navigation code](src/native/navigation.rs) keeps a separate scroll position per entry.
Return trusted HTML from memory or `None` to reject the address. Rejected destinations
report `Event::Failed` and the user can go back.

For asynchronous documents, `native::Browser::start_with_loader` accepts a second callback.
When the local resolver returns `None`, one of four workers asks this callback for a final
URL and trusted HTML or a displayable error. A new navigation, Stop or closing the tab discards
a late result. The host must set timeouts because an active callback runs to completion.
Both constructors disable scripts. Never return untrusted HTML through either callback.

The renderer implements block and inline layout, single-line flex, wrapping, percentage
sizes, margins, padding, borders and a subset of the CSS cascade. It accepts compound,
descendant and child selectors and simple, non-nested `:has()`. Layout stops at depth 64.
The [media query parser](src/native/document/media.rs) supports `screen`, `all`,
`width`, `min-width` and `max-width` in px, em and rem. Resizing or zooming reevaluates
conditions against the viewport in CSS pixels. Height and orientation queries remain open.
The [page tests](tests/native_page.rs) exercise frames, history, text search, links,
keyboard input, text fields and manual HTTPS GET submission.

### Local scripting and the Linux reader

The `scripting` feature adds `native::Browser::start_scripted`. Only the synchronous resolver
can supply executable pages. It must return trusted application code. Each document gets
its own [Boa](https://github.com/boa-dev/boa) context inside the app. The engine executes
classic inline scripts after parsing. The [DOM bindings](src/native/script/bindings.rs)
support a subset of selectors, mutations, style, geometry and events. Script changes affect
the same nodes used for layout. The [script tests](tests/native_script.rs) include nine
cases from the [shared Firefox fixtures](tests/small_pages.json).

The Linux `reader` feature includes scripting for built-in pages. Call `reader::page_process()`
at the very start of the executable, then `reader::start(out)` to use the same path as the
[standalone example](../example/src/main.rs). The [reader](src/reader) uses HTTPS, system
trust roots, at most five redirects and a 2 MiB limit for HTML or text after gzip decoding.
Restricted child processes tokenize HTML and decode PNG, JPEG and WebP images. The parent
validates the blocks, escapes text and reconstructs links and simple GET forms in a fixed
template. A sentence keeps its inline links. A fragment target inside a paragraph scrolls
to that paragraph. The [CSS filter](src/reader/styles.rs) scopes rules to the content and
accepts selected colors, typography, spacing and alignment. It preserves up to two levels
of supported width conditions from `@media` and stylesheet `media` attributes.
Remote scripts, POST, SVG, CSS imports,
cross-origin subresources and cookies are unsupported.

`reader::start` loads up to eight images and two stylesheets per page from the final HTTPS
origin. Set `VARCO_TEXT_ONLY=1` to skip page styles and resource requests. Embedders can
choose `reader::load` for text or `reader::load_document` for the visual representation.
Pass the latter to `native::Browser::start_with_resources` with a trusted local resolver.
The loader returns a `LoadedDocument` with document-local `Raster` buffers indexed by
`data-varco-image`. Only the synchronous resolver can opt into script execution.

```sh
cargo test --locked -p varco-engine --no-default-features --features reader
cargo run --locked -p varco-example --no-default-features --features reader -- about:interactive
cargo run --locked -p varco-browser --no-default-features --features reader -- https://example.com/
```

The parser uses `html5ever` and `markup5ever_rcdom` together to build an HTML tree.
`ab_glyph` supplies font metrics and coverage for the shared [Inter fonts](../ui/assets/fonts).
Update the parser pair together in [Cargo.toml](Cargo.toml), refresh the workspace lockfile,
then rerun the tests above and the [dependency check](../../ROADMAP.md#moving-from-servo-to-varco-engine)
after changing any of these libraries.

## Choose a starting point

The rest of this guide covers the default Servo backend.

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
varco-engine = { git = "https://github.com/faultzonsol/varco", tag = "v0.4.1" }
varco-view = { git = "https://github.com/faultzonsol/varco", tag = "v0.4.1" }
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
