# Roadmap

Varco Browser, the in-house engine, Varco Desktop and Varco OS can advance in parallel. Each milestone below names
the result to demonstrate. The numbered phases describe the browser's release criteria. The
[contributor guide](CONTRIBUTING.md) covers builds, tests, Servo patches and releases.

- [Parallel work across Varco](#parallel-work-across-varco)
- [Varco OS delivery plan](os/ROADMAP.md) and [OS release requirements](os/RELEASE.md)
- [Moving from Servo to Varco Engine](#moving-from-servo-to-varco-engine)
- [The goal, in things one can measure](#the-goal-in-things-one-can-measure)
- [Where Varco is](#where-varco-is)
- [The order, and what closes each phase](#the-order-and-what-closes-each-phase)
- [Phase 1: know where we stand](#phase-1-know-where-we-stand)
- [Phase 2: safe to use](#phase-2-safe-to-use)
- [Phase 3: sites work](#phase-3-sites-work)
- [Phase 4: everybody can use it](#phase-4-everybody-can-use-it)
- [Phase 5: everyday browsing](#phase-5-everyday-browsing)
- [Phase 6: fast and light](#phase-6-fast-and-light)
- [Phase 7: every system](#phase-7-every-system)
- [Phase 8: an engine others can build on](#phase-8-an-engine-others-can-build-on)
- [What needs money, a contract or a person](#what-needs-money-a-contract-or-a-person)
- [Faults seen once, and not explained](#faults-seen-once-and-not-explained)

## Parallel work across Varco

Use one Cargo workspace and lockfile. Build each product by name. Keep the browser usable on other desktops
and keep the desktop usable with the browser closed or absent. The [OS roadmap](os/ROADMAP.md) tracks the
session, native applications, Linux services, image, installation and recovery. The
[OS architecture](os/ARCHITECTURE.md) keeps the Linux kernel and mature system services while
Varco's product components are written in Rust. A working session alone does not qualify as an OS release.

| Product | What exists | Next acceptance check |
| --- | --- | --- |
| Browser | The [browser](browser) owns tabs, history, private mode, extensions and browser settings. | Run the packaged browser independently of Varco Desktop on each supported platform. |
| Engine | The [native preview](crates/engine/README.md#render-a-local-page-without-servo) follows links between trusted local pages and restores scroll position when revisiting a page. | Compare more [page fixtures](crates/engine/tests/small_pages.json) with both backends and isolate pages before accepting untrusted content. |
| Shared UI | [Varco UI](crates/ui) supplies GPUI controls, palettes, typography and icons to the browser and desktop apps. | Test shared controls in the browser and launcher, including appearance changes. Keep private window styling in the browser. |
| Desktop | [The launcher](desktop/shell) searches installed applications and opens their XDG desktop entries through GIO. The [Rust taskbar](desktop/panel) manages floating windows, shortcuts, settings, notifications and logout. | Check Flatpak activation and build the Rust desktop against the [session requirements](os/RELEASE.md#desktop-and-applications), including focus, locking and recovery. |
| Varco OS | The [development disk](os/ROADMAP.md#boot-the-development-disk) boots in QEMU via UEFI with an optional persistent home and a [niri session](os/compositor) for VirGL hosts. | Add login, a deployment layout and recovery, then test on candidate hardware through the [ordered milestones](os/ROADMAP.md#delivery-order). |

## Moving from Servo to Varco Engine

**Goal.** Varco owns page loading, document state, layout, rendering and process coordination. The browser,
example app and embeddable engine build and run without Servo. Independently maintained libraries such as
SpiderMonkey, Stylo and WebRender can stay where they work independently of the Servo runtime. Record
each retained library, its interface and how to update it.

**Starting point.** At `a3d297c`, the Linux build of `varco-engine` has 56 distinct packages named `servo`
or starting with `servo-` in its normal and build dependencies. [The API](crates/api/src/lib.rs) and
[the view](crates/view/src/host.rs) already exchange commands, events and frames without Servo.
The window's [stand-in](browser/src/standin.rs) displays saved pictures. It cannot verify that an
engine parsed or rendered a document.

**Local page preview.** The [native build](crates/engine/README.md#render-a-local-page-without-servo)
uses the existing GPUI view and a separate [Rust renderer](crates/engine/src/native).
The [native tests](crates/engine/tests/native_page.rs) change the document and viewport,
inspect boxes and reconstruct the BGRA tiles at two scales. A [browser test](crates/engine/tests/native_window.py)
follows both demo links and checks Back and Forward in an X11 window. The default remains Servo.
On Linux, the optional [reader](crates/engine/src/reader) uses background workers to fetch HTTPS
documents. Restricted children extract HTML blocks and decode PNG, JPEG and WebP images.
The renderer receives a local template with validated inline links, simple GET forms, scoped
styles and page-local pixels. The [CSS parser](crates/engine/src/native/document/sheet.rs)
keeps width conditions for later layout passes. Resizing or following a section link reuses
the current document. Automatic image and stylesheet requests stay on the page's HTTPS
origin. The engine uses standalone Rust libraries such as html5ever and cssparser from the
Servo project for parsing. Trusted local documents
can use [Boa](https://github.com/boa-dev/boa) through the [Rust DOM bindings](crates/engine/src/native/script).
The [script tests](crates/engine/tests/native_script.rs) compare nine selected fixtures against
the same Firefox results as the Servo tests. The rest of the corpus remains unqualified.
Remote scripting, full CSS layout, general page isolation, storage, audio, video and extensions
remain open for the independent backend.

### Work that can start together

Use the existing `varco-api` messages at the window boundary. Agree on a small sample document, the expected
styled nodes, layout boxes and drawing commands. Each group can work from those fixtures until its producer
is ready. Keep the fixtures in tests and run the same checks with real inputs at integration.

| Work | Independent first task | Evidence to merge |
| --- | --- | --- |
| Engine adapter | Keep `Browser`, page-process startup and shutdown in `crates/engine` stable. Isolate Servo behind an optional backend and give the in-house backend a separate build target. | The same view opens, resizes, hides and closes a tab with either backend. Only one frame per tab awaits `FrameShown`. |
| HTML and DOM | Parse a supplied HTML string into nodes with stable IDs. Handle text, attributes and mutations. | Tests check tree order, title changes and the affected nodes after an edit without a window or network. |
| CSS and layout | Start with a hand-built tree. Resolve inheritance and the cascade, lay out blocks and wrap text in CSS pixels. | A change to one row gives the same geometry as a full layout. Unaffected subtrees retain their layout. |
| Rendering | Rasterize a supplied display list into clipped BGRA tiles using `varco_api::TILE`. Start with CPU drawing and `moving: None`. | `Picture::update` reconstructs the expected pixels at 1× and 2×, including partial tiles, scroll and resize. |
| JavaScript and Web APIs | Connect an independent JavaScript runtime to a test DOM and event loop. Replace Servo's bindings by API family. | A script can handle an event, change text and schedule a frame. The resulting document matches the expected tree. |
| Network, storage and extensions | Move the resource filter interface out of `servo-net`. Test navigation, redirects, cookies, user styles and private storage against a loopback server. | The [extension test](crates/extensions/tests/browser.py) observes the expected server requests. Private data disappears when the last private tab closes. |
| Process isolation and media | Use `crates/closed` with a test page process. Define how it requests resources, fonts and media from the browser. | A page has no direct file or network access. Ending a page leaves the other tabs working. Media playback and GPU transfer have separate tests. |
| Compatibility and performance | Separate the fixture runner in [local_page.rs](crates/engine/tests/local_page.rs) from Servo setup. Record results for each backend. | Report passes, failures and unsupported cases against the same [page fixtures](crates/engine/tests/small_pages.json). Preserve existing platform conditions and regression checks. |

### Integration and release decisions

1. **Render a local page.** Connect the adapter, HTML, layout and rendering through
   `varco_view::set_engine`. Feed the engine trusted HTML and CSS in memory. Change the text and viewport
   and verify title, geometry and pixels. This milestone can pass while networking and scripting are still
   under development.
2. **Run interactive pages.** Add scripting, input, resource loading, storage, media and extensions. Run
   isolated local tests first. Require the [process protections](#pages-in-closed-processes) before loading
   untrusted sites. Keep profiles separate and choose the backend at startup so a failed load cannot silently
   fall back to Servo.
3. **Qualify the new default.** Run both release builds against the same page tests, web platform tests and
   [site list](#a-hundred-real-sites-beside-firefox). Meet the safety, compatibility and performance criteria
   in phases 2, 3 and 6. Compare builds with [perf/run](perf/README.md) on the same host and check real GPUs
   separately. [Test an app with its own view](#check-an-app-with-its-own-view) before changing the default.
   Verify upgrades and rollback with copies of existing profiles. Keep a working release available for rollback.
4. **Remove Servo.** Retire the adapter and its vendored sources once the replacement ships on every supported
   target. From a clean checkout, build and test `varco-engine`, `varco-browser` and `varco-example`, then build
   the packages. Check default features, build dependencies, lockfile, licenses and package contents. Verify
   that About, HTTP requests and `navigator.userAgent` identify the engine actually in use.

Track the dependency count alongside working features. Run this for each release target with the same
features as the package. To check the local preview, add `--no-default-features --features native`
to the `cargo tree` command below. The final count must be zero for all three products. A renamed or copied Servo
runtime would still fail the source and package review.

```sh
set -eo pipefail
for package in varco-engine varco-browser varco-example; do
    printf '%s ' "$package"
    cargo tree --locked -p "$package" -e normal,build --prefix none --format '{p}' |
        awk '/^servo[- ]/ {print $1}' | sort -u | wc -l
done
```

## The goal, in things one can measure

A browser somebody can use for everything, their bank included, without keeping another one. That is what people have
from Chrome, Firefox and Safari today, so those three are the measure.

| What | Chrome | Firefox | Safari | Varco | Varco is there when |
| --- | --- | --- | --- | --- | --- |
| Pages closed off from the computer | yes | yes | yes | on Linux and Windows | a page that takes over its process can read no file and start no program, on every system |
| One site closed off from another | [yes](https://www.chromium.org/Home/chromium-security/site-isolation/) | yes | | no | it cannot read another site's cookies either |
| Signed, and updates itself | yes | yes | yes | no | a fix reaches everybody who left updates on, with no warning on the way |
| [Web platform tests](https://wpt.fyi), files wholly passed ¹ | 89.9% | 84.8% | 82.9% | Servo: 72.2% | 83%, the lowest of the three |
| [Interop 2026](https://wpt.fyi/interop-2026) ² | 98.9 | 100 | 99.6 | not in it | 95 |
| Speedometer 3.1, same computer ³ | | 14.3 | | 5.7 | 90% of Firefox |
| MotionMark 1.3.1, same computer ³ | | 1270 | | 780 | 90% of Firefox |
| The window answers at once ³ | | | | not measured | key-to-letter and click-to-tab within a frame of the best of Chrome and Safari, and frames held at the screen's rate while scrolling and opening a tab |
| Works with a screen reader | yes | yes | yes | no | Orca, NVDA and VoiceOver read the window and the page |
| Passwords, form filling, printing, PDF, extensions, sync, translation | yes | yes | yes | no | each is there, or this file says why not |
| Calls, passkeys, protected video | yes | yes | yes | no | a call, a sign-in and a film work as in Firefox |
| Windows, Mac and Linux, on Intel and ARM | yes | yes | Mac | Windows and Linux, Intel | a package for each, from the same commit |

¹ From wpt.fyi: Chrome 159.0.8154.112, Firefox 162.0.1, Safari 27.3 and Servo 0.9.0 (0528e6efb), each one's stable run
(Servo: its last), all tests. By single checks they are 97.2%, 95.4%, 94.8% and 90.9%. The Servo there is Servo's own
build, not ours: see [the first piece](#web-platform-tests-run-on-varco).
² The stable versions, from the project's published scores.
³ Our own measure: [below](#speed). An empty place is one we have not measured, or have no source for.

## Where Varco is

The [browser guide](browser/README.md#what-works-and-what-does-not) covers features and limitations.
[Security](SECURITY.md) explains the protections available on each platform.

### The web platform, by area

Files wholly passed, in percent, from the same four runs as above. The areas are the folders of the
[web platform tests](https://github.com/web-platform-tests/wpt).

| Area | Chrome | Firefox | Safari | Servo |
| --- | --- | --- | --- | --- |
| `css` | 86.9 | 79.6 | 78.7 | 58.1 |
| `html` | 86.4 | 76.3 | 72.6 | 64.4 |
| `dom` | 92.7 | 83.9 | 71.7 | 71.0 |
| `svg` | 83.4 | 85.5 | 69.2 | 25.4 |
| `fetch` | 82.0 | 76.7 | 67.4 | 58.2 |
| `shadow-dom` | 73.2 | 64.1 | 62.2 | 54.2 |
| `workers` | 89.2 | 92.6 | 92.9 | 88.4 |
| `service-workers` | 81.0 | 73.1 | 77.2 | 1.2 ⁴ |
| `IndexedDB` | 99.4 | 98.3 | 99.0 | 52.1 |
| `web-locks` | 93.4 | 92.3 | 79.1 | 5.5 ⁴ |
| `websockets` | 70.3 | 66.4 | 65.4 | 52.2 |
| `web-animations` | 81.3 | 81.1 | 84.1 | 14.5 |
| `navigation-api` | 94.5 | 93.7 | 88.5 | 0.9 |
| `pointerevents` | 86.4 | 66.5 | 59.1 | 40.5 |
| `clipboard-apis` | 88.7 | 64.5 | 50.0 | 19.4 ⁴ |
| `webgl` | 84.4 | 90.3 | 84.4 | 90.6 |
| `webaudio` | 91.4 | 64.9 | 76.5 | 49.3 |
| `media-source` | 68.7 | 63.6 | 74.7 | 1.0 ⁴ |
| `webrtc` | 69.9 | 88.2 | 71.3 | 0.4 |
| `webcodecs` | 83.3 | 64.5 | 35.0 | 1.3 |
| `webauthn` | 94.6 | 62.5 | 25.0 | 1.8 |
| `push-api` | 55.6 | 27.8 | 22.2 | 5.6 |
| `mathml` | 90.9 | 79.7 | 81.9 | 42.8 |
| `html-aam`, what a screen reader is told | 69.3 | 63.3 | 54.1 | 8.1 |
| `accname`, the names of things | 81.8 | 68.2 | 68.2 | 9.1 |

⁴ Varco has these and the Servo that was measured does not, or has less of them: our number is higher, and not known.

### Speed

On the computer in the [browser measurements](browser/README.md#earlier-measurements) — a 2015 desktop with built-in graphics,
Debian 13, Wayland — we ran each benchmark three times in Varco 0.3.0 and in Firefox 162, one after the other, and
took the best of the three: a machine with other work on it lowers every run, so the best is the truest, and ours were
steady (Varco's Speedometer 5.7 twice, Firefox's 14.2 to 14.3). Firefox reached **14.3** on Speedometer 3.1 and about
**1270** on MotionMark 1.3.1; Varco reached **5.7** and about **780** — two-fifths of Firefox on Speedometer,
three-fifths on MotionMark. The gap is not in the JavaScript, which is Firefox's own engine (see Phase 6), but in the
style, layout and drawing the page asks for.

Servo measures itself too: on its developers' laptop, Speedometer 3.1 went from 7.66 with version 0.6.0 to 11.84 with
0.9.0, the one we build on ([its notes](https://servo.org/blog/2026/12/11/servo-0.9.0-release/)).

Memory, the time to the first window and what a page that stands still costs are in the
[browser measurements](browser/README.md#earlier-measurements), taken on the same computer.

## The order, and what closes each phase

A phase closes when the version people download meets its criteria. Work on the
[in-house engine](#moving-from-servo-to-varco-engine) and the desktop proceeds alongside all eight phases.
Each browser phase applies to whichever engine ships.

| Phase | Why there | Its gate |
| --- | --- | --- |
| 1. Know where we stand | Without a number for every version, the other gates cannot be checked, and what breaks is found by the person who uses it. | Each version's notes give its web platform tests by area, its Speedometer and MotionMark, and how many of the sites on the list open; a fall in any of them is explained there. |
| 2. Safe to use | A browser that is fast and complete but lets a page read your files is worse than none. Passwords, passkeys and payments must wait for this. | [SECURITY.md](SECURITY.md) no longer asks people to keep their usual browser for their bank, and every sentence in it that says why is a test or a public record. |
| 3. Sites work | Camera, passkeys and file access depend on the protections in phase 2. | Varco passes at least 83% of web platform test files in full, and 95 of the 100 sites on the list look and work as in Firefox. |
| 4. Everybody can use it | It touches every part of the window: later, there would be more to do again. | A blind person signs in, reads an article and writes a message with a screen reader, on each system; the window speaks ten languages, one from right to left. |
| 5. Everyday browsing | Passwords depend on phase 2 and extensions need service workers from phase 3. | Ten people use only Varco for their own things, and what made them open another browser is a list that is empty or explained. |
| 6. Fast and light | Measured from phase 1 on and never let slip; made better here because the changes are deep, and safer when the tests are many. | The two speed rows of the first table; the window answering within a frame of the best of Chrome and Safari, with frames held at the screen's rate while scrolling and opening a tab; and an hour of video on battery that costs what it costs in Firefox. |
| 7. Every system | Each system multiplies the work of every other piece. | A signed package for each row of the first table's last line, made and tried by the same workflows. |
| 8. An engine others can build on | It is used that way already; promising that it will not change must wait until it has stopped changing. | An app moves from one version to the next by reading the notes, and a published version number says what may break. |

Three things hold in every phase: the name in every request, no check gone around, and no test skipped to get green.
They are [rules](CONTRIBUTING.md#the-rules-that-hold), not pieces.

How a piece is written here: **what you get** is for the person who uses the browser; **now** says what is there and in
which files; **know first** is what we found out, traps included; **done when** is what must be true, and can be tried by
somebody else. A path that starts with `servo-` is in `vendor/`. A preference (`dom_…_enabled`) is one of Servo's, listed
in the crate [`servo-config`](https://docs.rs/servo-config/0.9.0/) (`prefs.rs`) and turned on in `fn preferences` of
`crates/engine/src/engine.rs`: some of the pieces below begin with one line there, and none ends with it.

## Phase 1: know where we stand

### Web platform tests, run on Varco

**What you get.** A number for each version, by area, next to the other browsers', and the list of what broke since the
last one.

**Now.** Nobody has run the suite on Varco. The numbers above are Servo's, and differ from ours both ways: we have
service workers, web locks, media source, more of the clipboard and
[more than two hundred other changes](vendor/README.md); some of them may also have broken something that passes in Servo.

**Know first.** The suite's runner (`wptrunner`) drives a browser from outside, by WebDriver or, for Servo, by starting
it once for each page and reading what it prints. Varco has no WebDriver, on purpose: a browser that programs can drive
is what sites close their door to. So it is a program of its own that uses the engine, as
`crates/engine/examples/probe.rs` does: it opens an address with `Command::Open`, reads the result that
`testharness.js` leaves with `Command::Eval`, and the picture for the tests that compare two pages. The suite also asks
for a set of names that point to this computer: `HOST_FILE`, read in `servo-net/hosts.rs`, gives them to the engine
without touching the system. A test page may hang or end the process: one process for each page, with a limit. All of it
is about 130,000 entries (130,206 in Chrome's run): an entry is one test — most are a file, some a file run
several ways — and the share of them that passes whole is what the tables above count. They run by area, on several of
GitHub's machines at once, and for a pull request only the area a change touches.

**Done when.** A workflow started by hand gives the table above for Varco with the same count of files as wpt.fyi's, it
is in every version's notes, and a file with the known failures makes a pull request red when a test that passed no
longer does.

### A hundred real sites, beside Firefox

**What you get.** The sites people use open and look right, and stay so.

**Now.** The [browser guide](browser/README.md#what-works-and-what-does-not) lists sites checked by hand. The page tests (`crates/engine/tests/small_pages.json`) keep
what we learned there, one small page for each fault.

**Know first.** Open each site once in each browser, as a person would, and never in a row: after a few visits in a few
minutes some of them ask for proof that you are human, in Firefox too, and what you see is no longer the site. An
address in a data center gets that at once; a home's does not. Without signing in you see the lesser half of a site
like Discord or X. Compare the boxes of the same elements (`getBoundingClientRect`), not only pictures: that is what
found an icon 3 pixels too high and a menu 5 too low. The fonts must be the same on both sides, or every line differs.

**Done when.** A list of a hundred addresses, by country and kind, is in the repository; for each version somebody goes
through it, and says for each site whether it opens, looks as in Firefox and can be used.

### Speed, watched over time

**What you get.** A new version is not slower than the one before.

**Now.** The [performance workflow](.github/workflows/performance.yml) compares two Linux builds on the same
machine. The [local tests](perf/README.md) cover time to the first window, memory with ten loaded tabs, changes
to a list of flex rows and drawing to a canvas with readback. They use software rendering. The Speedometer and
MotionMark numbers above were taken by hand.

**Know first.** Runs of one browser on one computer differ by 10 to 15%, and more when something else runs. GitHub's
machines differ from one another more than that and have no graphics card: there, compare two versions on the same machine
in the same run, never with a number kept from before. Memory is the sum of `Pss` over all of the browser's processes
(`/proc/<pid>/smaps_rollup`), since each process counts what they share.

**Done when.** A workflow takes two versions and gives Speedometer, MotionMark, memory with ten pages and the time to
the first window for both, with how sure each difference is; its table is in every version's notes.

### Machines with a graphics card, and a Mac

**What you get.** What only happens with a real card or a real Mac is seen before you see it.

**Now.** GitHub's machines have no card: Mesa draws, in software. So a green check says nothing about WebGL on Windows,
about videos decoded on the card (`crates/gpu`), or about pages shown without leaving it (`vendor/gpui-pre-wgpu`). Those
were tried for Varco on one computer, with Linux and an Intel card of 2015. The Mac is checked once a day, not
at each push, because its machines are few and a run waits long for one.

**Done when.** The page tests, a video and a WebGL page run for each version on Linux and Windows with an Intel, an AMD
and an NVIDIA card, and on a Mac. *It takes the computers, or people who have them and run one command.*

### A crash is told, if you say yes

**What you get.** What makes Varco close is mended without you writing a line.

**Now.** The browser sends no crash reports. See the [network disclosures](browser/README.md#what-it-sends-and-to-whom). When the engine's thread or the window ends badly,
`browser/src/failure.rs` shows a page or a message with what happened. A
page whose own thread ends has a page that says so (`Event::Crashed`).

**Know first.** A panic in Rust has a message and a stack; a fault in C++ (SpiderMonkey, FFmpeg, a card's driver) only
has a memory dump, which holds pieces of the page: take the stack, never the memory. The packages are without symbols
(`strip` in `Cargo.toml`): keep those of each version in the workflow, to read the stacks later. The question must say
what is sent and show it, and "no" must be as easy as "yes".

**Done when.** Without a yes nothing leaves the computer, shown by a test; with it, a crash made on purpose in a page,
in the engine and in the decoder reaches the maintainers with a readable stack and no address of a page. *It takes a
server to receive them, and somebody answerable for that data.*

### An early channel

**What you get.** Those who want can have the next Varco beside this one, and the others get what those have tried.

**Now.** One version for all. `browser.yml` makes the same packages from any commit, as files of a run that only
somebody signed in to GitHub can download.

**Know first.** Two installed side by side need different names for the program, the data folder, the single-instance
lock and what makes it the default browser: they all come from `browser/src/brand.rs`. `update.rs` asks for
GitHub's *latest* release, which a pre-release never is.

**Done when.** A workflow builds a separately named pre-release from `main` after the checks pass. Both versions
can be installed on one computer, and each only hears of its own versions.

## Phase 2: safe to use

### Pages in closed processes

**What you get.** A page that finds a fault in the engine can break itself, not read your files.

**Now.** Done on Linux (a list of allowed kernel calls) and on Windows (an AppContainer in a job), since 0.4.0. What it
closes and what not is in [SECURITY.md](SECURITY.md), how in `vendor/README.md`. The test that takes the place of such a
page is `crates/closed/tests/closed.rs`. The Mac is [further down](#closed-processes-on-the-mac).

**Know first.** Whatever a page and the browser both read from a `static` stops being shared, silently: caches of the
Cache API, web locks and the registrations of service workers were such. A test in one process does not show it. On
Windows a closed process cannot open another, so handles must be given to it by the browser. What a page's process says
of itself (its origin, whether it is private) is not to be believed: the browser must know it by itself. And what the
browser reads from memory a page's process shares it must check before it uses it, and a page must not stop the browser
by it: WebRender, for one, takes an image's size and its bytes from the page, asserts that the bytes are as many as the
size needs, and stops the browser if they are not (`vendor/webrender/src/device/gl.rs`) — a crash, not a read past the end.

**Done when.** It is on main and in a version; a page's process that is taken over in a test can open no file, start no
program and reach no network by itself, on Linux and Windows, and the page tests pass that way.

### A process for each site, and nothing for the others

**What you get.** A page that takes its process over cannot read your mail in the next tab. And two tabs of one site
share a `SharedWorker` again.

**Now.** Each site of a tab has a process. Left open: a page that has taken its process over
can still go to another site and become it, because the navigation it asks for is what tells the browser which site the
process is for; and since a `SharedWorker` lives in one process, two tabs of the same site have one each.

**Know first.** For the first: a navigation to another site must always get a new process, chosen by the browser after
the answer has come, redirects included. For the second, the simplest is probably one process for each site, private or
not, that runs the event loops of several tabs, as the browser's own did: `run_content_process` in `servo/servo.rs`,
`event_loop.rs`, `process_manager.rs` and `sandboxing.rs` in `servo-constellation`. It also saves memory with many tabs
of a site; a crash then takes them all. Frames of other sites in a page need processes of their own too. Once this
holds, `crossOriginIsolated`, `SharedArrayBuffer` and threads in WebAssembly can be given to pages that ask by header
(today they are hidden: `servo-script-bindings/interface.rs`).

**Done when.** A test page whose process says it is another site gets none of its cookies, storage or answers; and the
`SharedWorker` part of `private_tabs`, in `crates/engine/tests/local_page.rs`, holds for two tabs.

### Closed processes on the Mac

**What you get.** The same, on a Mac. The Mac package waits for it.

**Now.** Nothing closes a process there. Chrome and Firefox do it with the system's `sandbox_init` and a profile that
allows only named things; `servo-constellation/sandboxing.rs` has the beginning of one.

**Done when.** The test of the first piece passes on macOS.

### Drawing, WebGL and players out of the browser's process

**What you get.** A fault in a card's driver costs you a blink, not the window.

**Now.** They stay in the browser's process: `servo-paint`, `servo-webgl`, and the players in
`crates/engine/src/media.rs`. `varco-video` (`crates/gpu/video`) shows the way for a program that needs the card and
nothing else: it opens the card, then gives everything else up.

**Know first.** WebGL runs a page's own programs on the card: it is the largest of the three risks. On Windows it is off,
because with one NVIDIA driver a page with WebGL closed the whole browser (the note is in `fn preferences`): in a process
of its own that would be a black square, and it could be on again.

**Done when.** Ending the drawing process by hand leaves the tabs and the window, and the page comes back.

### One fault does not stop everything

**What you get.** A page that goes wrong is one page.

**Now.** Some threads serve every tab and are never started again. The one that draws canvases is an example
(`servo-canvas/canvas_paint_thread.rs`): a font it could not read ended it, and from then on every page that waited for
a canvas waited for ever. That font is mended; the thread is still one. `unwrap()` on a channel to a thread that is gone
then ends the page's own thread too (`servo-script/dom/canvas/2d/canvas_state.rs`).

One thread also hears what the pages' processes say to the constellation, to the canvases and to WebGL
(`vendor/ipc-channel/src/router.rs`), and the network's thread hears them all too. A message too long for one piece is
read to its end before the next one. Each piece has thirty seconds to come, but the whole has no limit (`recv_one` in
`platform/unix/mod.rs` there, `read_raw_sized` in `platform/windows/mod.rs`): a process that was taken over can send one
slowly and keep every tab waiting.

**Know first.** Look for the threads that are born once: canvas, WebGL, the font store, storage, the network. For each,
what a page sees when it ends: an error it can read, never a wait. The rest of a long message can be read outside the
thread that hears the others, or kept as it comes until it is whole.

**Done when.** A test ends each of them on purpose, and another tab goes on; and it goes on too while a page's process
sends half of a long message and stops.

### Signed packages

**What you get.** No warning on Windows, and a way to know that a file is ours.

**Now.** Nothing is signed: `SHA256SUMS` is all there is. `.github/workflows/browser.yml` makes the packages.

**Know first.** Windows wants a signature from an authority it knows on `varco.exe`, `ffmpeg.exe` and the installer; the
warning then goes away with time and downloads, not at once. The keys are no longer files: they stay in a device or in a
service that signs, so the workflow must ask one. For Linux, a key of our own signs the list of checksums and the
repository of packages.

**Done when.** A new Windows computer installs and opens Varco without a warning, and the guide says how anybody checks
a file. *[It takes a certificate](#what-needs-money-a-contract-or-a-person).*

### Updates that install themselves

**What you get.** You are on the latest version without doing anything, and can say no.

**Now.** `browser/src/update.rs` asks GitHub once a day, after your yes, which version is the latest, and shows a
button that opens its page.

**Know first.** The file must be checked with a key that is in the program before anything of it is used; the list of
versions must be signed too and carry its date, or somebody on the network can keep you on an old one. On Windows a
running program can be renamed, not overwritten: write the new one beside, swap at the next start, keep the old one until
the new one has opened a window. On Linux, a `.deb` belongs to the system: there it is a repository for `apt`, and only
the `tar.gz` updates itself. A new version must be able to stop: give it to some first.

**Done when.** From the version before, on Windows and on Linux, Varco is the new one after a restart; a file with one
byte changed, an older version and a cut connection each leave the old one working.

### How fast a fault is mended

**What you get.** A fault that is public somewhere is not open in your browser for long.

**Now.** Fixes go in the latest version. Nobody watches what we are built on: Servo, SpiderMonkey, FFmpeg, dav1d, and
some 1,300 crates. Versions are fixed in `Cargo.lock` and at the top of `packaging/ffmpeg.sh`.

**Know first.** SpiderMonkey comes to us through Servo's `mozjs`: when Firefox mends a fault in it, everybody can read
how. Chrome aims to have a patch for the worst faults on every computer
[in under 30 days](https://chromium.googlesource.com/chromium/src/+/HEAD/docs/security/severity-guidelines.md), and
those already in use by somebody much sooner. `cargo audit` or `cargo deny` reads the public list of faulty crates.

**Done when.** A workflow says every day which of our parts has a public fault; [SECURITY.md](SECURITY.md) says how many
days a fix may take by how bad the fault is; and the notes of each version say how many it took. *It takes a person who
can be reached every day, and a second one.*

### Fuzzing

**What you get.** Faults found by our machines before somebody else's.

**Now.** None in this repository.

**Know first.** Begin with what is ours and reads what a site sends: `crates/media-source` (MP4, WebM and MKV by hand),
`crates/gpu/video` (a program in C), the import of other browsers' files (`browser/src/import.rs`), the changes in
`servo-net/cookie.rs` and `http_loader.rs`, then the messages between a page's process and the browser. Whole pages come
after: generators such as Domato make them. Many of the panics we met were a layout given a size of zero, a font that
was cut, a gradient with too many stops.

**Done when.** Each of those has a target for `cargo fuzz`, a workflow runs them every night, and what they find becomes
a test.

### Dangerous sites and downloads

**What you get.** A warning before a page that steals passwords, and before a program that is known to be bad.

**Now.** Nothing, and [SECURITY.md](SECURITY.md) says so. `browser/src/notes.rs` and `failure.rs` have the bar and
the full page such a warning would use; downloads are in `panels.rs` and `store.rs`.

**Know first.** Google's Safe Browsing gives a list of short pieces of hashes to keep on the computer, so that the
address you visit is not sent; its terms allow only
[non-commercial use](https://developers.google.com/safe-browsing/terms), and a hit may be shown only while the list is
fresh. A list asked for address by address would tell somebody everything you open: not that. Windows can also be asked
to look at a downloaded file, as it does for the other browsers.

**Done when.** The public test pages of the list that is chosen are stopped, the [browser guide](browser/README.md#what-it-sends-and-to-whom) says what is sent and to whom,
and it can be turned off. *It takes a choice, and terms accepted by somebody.*

### Other sites' cookies, and what is kept for them

**What you get.** A company that is on a thousand sites does not follow you from one to the next.

**Now.** Cookies from other sites inside a page are kept and sent (`servo-net/cookie_storage.rs`), but those that ask
for more than `SameSite` allows. The files in memory are kept by address alone (`CacheKey` in
`servo-net/http_cache.rs`), so a page can find out from the time it takes whether you have been elsewhere. `IndexedDB`,
the Cache API and service workers are kept by origin, not by the site you are on. Private windows are already apart
from the others and from each other's past.

**Know first.** Firefox and Safari give each site you visit its own copy of everything; do that rather than block, so
that fewer sites break. The request already carries the key for it (`NetworkPartitionKey` in
`servo-net-traits/request.rs`), and nothing fills it. Signing in with another company's account breaks first:
`document.requestStorageAccess()`, which we do not have, is the way back, with a question. A list of known trackers, for
those who want their requests stopped, comes after.

**Done when.** The same frame on two sites sees two different cookies, stores and caches, in the web platform tests of
`cookies/partitioned-cookies` and `storage-access-api`; and signing in with Google, Apple, Microsoft and GitHub works
on the sites of the list.

## Phase 3: sites work

### What Servo draws differently, by weight

**What you get.** Pages look as their authors saw them in the browser they used.

**Now.** Where Servo is furthest from the others, in `css`: files wholly passed, in percent, from the same four runs.

| Folder of `css` | Chrome | Firefox | Safari | Servo |
| --- | --- | --- | --- | --- |
| `css-anchor-position` | 96.0 | 79.5 | 88.9 | 14.6 |
| `css-break` | 86.3 | 54.3 | 57.5 | 18.0 |
| `css-conditional` | 92.8 | 80.7 | 80.7 | 46.4 |
| `css-contain` | 96.1 | 94.2 | 91.8 | 41.8 |
| `css-grid` | 62.2 | 60.4 | 74.4 | 44.8 |
| `css-highlight-api` | 94.6 | 89.1 | 91.8 | 10.2 |
| `css-masking` | 90.1 | 89.9 | 82.9 | 39.4 |
| `css-multicol` | 97.7 | 84.1 | 71.2 | 43.9 |
| `css-page` | 88.7 | 49.4 | 64.7 | 41.2 |
| `css-ruby` | 72.7 | 69.5 | 42.8 | 37.4 |
| `css-scroll-snap` | 91.5 | 68.8 | 62.4 | 14.5 |
| `css-shapes` | 96.7 | 90.5 | 92.2 | 16.5 |
| `css-text-decor` | 78.1 | 86.9 | 59.2 | 45.5 |
| `css-transforms` | 98.6 | 97.9 | 96.0 | 67.7 |
| `css-view-transitions` | 94.2 | 75.0 | 74.2 | 4.4 |
| `css-writing-modes` | 96.3 | 97.6 | 93.2 | 59.0 |
| `motion` | 94.3 | 94.9 | 84.8 | 10.8 |

What Varco adds to that is in [vendor/README.md](vendor/README.md): columns, scroll snapping, container queries and
vertical writing among others, so in some of these we are further than the last column says.

**Know first.** Do not go down this table from the top. What sites use counts more than what the tests count: on the
front pages of X, YouTube, Discord, Telegram, GitHub, Wikipedia and Reddit we read each rule that we refuse, and found
these: `animation-timeline` (the shades at the edge of what scrolls), `@starting-style` and view
transitions (how a menu opens), anchor positioning (where it opens: the pages we saw were right without),
`-webkit-text-stroke`, `text-underline-position`. No element there used `hyphens: auto`, `text-emphasis`, ruby,
`offset-path`, `text-orientation` or `sideways-lr`: they matter for books, for Japanese and Chinese, and for the tests.

**Done when.** `css` is past 78% on Varco, and nothing on the list of sites is wrong because of a property.

### CSS that is missing whole

**What you get.** The above, one at a time: each is a piece by itself.

**Now.** Refused by the parser or without effect, next to Firefox 162 (each asked with `CSS.supports` or a rule in a
style sheet):

- Moving: `animation-timeline`, `timeline-scope`, `offset-path`, `@starting-style`, `view-transition-name`,
  `@view-transition` and `document.startViewTransition()`.
- Placing: `anchor-name`, `position-anchor`, `@position-try`; `shape-outside`; `clip-path: shape()`; `overflow-anchor`;
  `scrollbar-gutter`.
- Text: `hyphens: auto`, `-webkit-text-stroke`, `text-emphasis`, `text-underline-position`, `ruby-position` and ruby as
  a whole, `text-orientation: upright`, `writing-mode: sideways-lr`, `font-size-adjust`, `font-palette` and
  `@font-palette-values`, `font-variant-emoji`, `math-style`.
- Selectors: `:dir()`, `::first-line`, `::highlight()` with `CSS.highlights`, `::target-text`, `::cue`, `:playing`,
  `:muted`, `:picture-in-picture`.
- The rest: `image-orientation`, `print-color-adjust`, `forced-color-adjust`, `page` and `@page`.

**Know first.** Properties are parsed in `vendor/stylo`, which is shared with Firefox: many of these are there already,
kept for Gecko alone (`engine = "gecko"` in its property lists), and turning one on is the easy half. A property that
parses and does nothing is worse than one that does not, since pages ask with `@supports`. Rules a script can read need
their interface too: `servo-script/dom/css/cssrule.rs` has an `unimplemented!()`, which ends the page, for each kind of
rule that stylo could one day hand to it. `prefers-color-scheme` inside a frame follows the person; it should follow the
`color-scheme` of the element that holds the frame, which `servo-constellation` would have to pass on.

**Done when.** For each: the folder of the web platform tests that has its name passes as in Firefox, and a small page
here says so.

### Text in columns, whole

**What you get.** Long articles in columns break where they should.

**Now.** `servo-layout/flow/multicol.rs` lays the text out once and cuts it. `break-before`, `break-after`, `widows` and
`orphans` are not read; a float that does not fit goes whole into the next column; vertical writing stays in one column;
a table, or a box that scrolls or clips, is never cut.

**Know first.** Printing cuts pages the same way: what is written here is the first half of
[printing](#printing). Firefox has no `widows` and `orphans` either; Chrome and Safari do.

**Done when.** `css/css-multicol` is past 84%.

### Drawings: SVG

**What you get.** Charts, icons and animated drawings behave as in other browsers.

**Now.** The largest gap of all: 25% of `svg`, 4% of `svg/animations`. The interfaces are in `servo-script/dom/svg`, HTML
inside a drawing in `servo-layout/foreign_object.rs`. Servo draws an SVG as a picture, made again when the page changes
it. Missing: animations in a file shown by `<img>` and those that begin with an event;
`getPathSegmentAtLength()`; `<mask>` in the page used by an HTML element; and `getTotalLength()` gives an error on a
`<rect>` without height and on a `<polyline>` of one point, where Firefox gives 0
(`servo-script/dom/svg/svggeometryelement.rs`).

**Know first.** The picture is made by `resvg`, which takes the whole drawing as text: it knows nothing of the page's
fonts that are still to come, of the pointer, or of an attribute that changes, so each of those is made again from
outside. That is why each fix here is small and the area stays low. The way out is to make shapes and text of a drawing
part of the page's own layout, as the other engines do: a large piece, to be begun by itself and compared, before
adding more around the picture.

**Done when.** `svg` is past 69%, and a chart of ten thousand points that changes sixty times a second does so.

### Things a page asks for and does not find

**What you get.** Fewer pages that say your browser is not supported, or stop half way.

**Now.** Firefox 162 has them and we do not, seen by asking for each in both:

- Files: `navigator.storage.getDirectory()` with `FileSystemFileHandle` and `FileSystemDirectoryHandle`.
- The page: `navigation` (the Navigation API), `print()`,
  `Element.requestPointerLock()`, `requestPictureInPicture()`, `Element.computedStyleMap()` and `CSS.px()`,
  `document.hasStorageAccess()` and `requestStorageAccess()`.
- Video and sound: `MediaRecorder`, `captureStream()` of a canvas and of a video, `getVideoPlaybackQuality()`,
  `setSinkId()`, `VideoDecoder` and the rest of WebCodecs, `ImageDecoder`, `speechSynthesis`.
- Measures: `LargestContentfulPaint`; `firstInterimResponseStart`, always 0 because the answer that comes before the
  real one (`103 Early Hints`) is not passed on by hyper.
- Devices: `getGamepads()`, `DeviceMotionEvent`, `DeviceOrientationEvent`, `requestMIDIAccess()`.
- `WebTransport`, `aria…Elements` on `ElementInternals`, animations made by CSS in `getAnimations()`, AVIF pictures.

**Know first.** Something half there is worse than nothing: a page that finds `navigator.serviceWorker` or
`mediaDevices` takes that road and does not come back. Give an interface only when what it promises works, and keep it
behind a preference until then. To choose which is next, count in Firefox what the sites of the list ask for as they
load. Servo has the start of some of these behind a preference
(`dom_canvas_capture_enabled`, `largest_contentful_paint_enabled`, `dom_wakelock_enabled`).

**Done when.** Each is there as in Firefox, with its small page and its folder of the web platform tests, or is written
here with why not.

### Calls: camera, microphone, screen

**What you get.** A video call.

**Now.** Nothing: `navigator.mediaDevices` and `RTCPeerConnection` do not exist, and call sites say so. Servo's
interfaces are off (`dom_webrtc_enabled`) and end in `servo-media-webrtc`, whose one implementation needs GStreamer,
which we do not carry; ours, with FFmpeg, is `crates/engine/src/media.rs`.

**Know first.** Four pieces, each large. The camera, the microphone and the screen, by system (PipeWire and its portal
on Linux, Media Foundation and WASAPI on Windows, AVFoundation on the Mac). The connection: a library such as `webrtc-rs`
or `str0m`, or Google's own in C++, which has what the others lack: the correction of echo and noise, and the
adaptation to a bad line. The encoding, which our FFmpeg is built without. And the questions to the person, with a sign
that stays while the camera is on: permissions today know only notifications (`Event::NotifyAsk`,
`browser/src/panels.rs`). A permission belongs to the site in the address bar, and a frame has it only if the page
gives it.

**Done when.** A call between Varco and Firefox, and one between Varco and Chrome, is seen and heard both ways after a
yes, on each system; `webrtc` and `mediacapture-streams` are past the lowest of the three browsers.

### Passkeys

**What you get.** Signing in with a fingerprint, a phone or a key.

**Now.** `navigator.credentials` does not exist (`dom_credential_management_enabled` is Servo's start of the
interfaces), so sites do not offer it.

**Know first.** On Windows and the Mac the system has a window for it, and its own passkeys come with it; on the Mac the
program needs a right that Apple gives to browsers on request. Linux has keys over USB (the crates `authenticator` and
`webauthn-authenticator-rs`), and the phone by a code to scan wants Bluetooth. The browser, not the page, says for which
site it is: wait for [closed processes](#pages-in-closed-processes).

**Done when.** One can make a passkey and sign in with it on webauthn.io and on the sites of the list that have it, with
a USB key on each system and with the system's own on Windows and the Mac.

### Protected video

**What you get.** Netflix, Spotify, Disney+ and the television of your country.

**Now.** `navigator.requestMediaKeySystemAccess()` does not exist.

**Know first.** The part that opens the film is not free software: Google's Widevine on Windows, Linux and the Mac,
PlayReady on Windows, FairPlay on the Mac. Widevine costs nothing but needs
[a licence agreement](https://developers.google.com/widevine/drm/overview), and Google has said no to
[a small open source browser](https://blog.samuelmaddock.com/posts/google-widevine-blocked-my-browser/) before. The
films in high quality ask for a browser signed by a key they know. The standard's own `clearkey` needs no contract: the
interface, the decoding and the process that holds the key can all be made and tested with it.

**Done when.** The `clearkey` tests of `encrypted-media` pass; then, with a licence, a film plays. *It takes
[an agreement](#what-needs-money-a-contract-or-a-person).*

### Dragging

**What you get.** A file dropped on a page, a picture dragged to the desktop, a link dragged onto the tabs.

**Now.** `servo-script/dom/document/dragging.rs`: only an element with `draggable="true"` onto another of the same page.
Files from the file manager, links, pictures and selected text do not move, and nothing goes to or comes from another
program.

**Know first.** Files are what people miss: sites for mail, pictures and work all have a place to drop them. GPUI tells
the window what comes from outside (`ExternalPaths`); the engine needs a command for it beside `Command::FilesDone` in
`crates/api/src/lib.rs`, and the page must be able to read only the files that were dropped.

**Done when.** A file dropped on the page of a mail site is attached, on each system; a link, a picture and a piece of
text can be dragged to another program; `html/editing/dnd` is past 28%.

### Writing in rich editors

**What you get.** Documents, mail and chats that write as in Firefox.

**Now.** Slate and Lexical, which many sites use, work: writing, deleting, moving, cutting, pasting, accents and
composed letters. `document.execCommand` is on.

**Know first.** After Ctrl+A in an editable list and new text, Firefox keeps the list and we do not; deleting all of
`a<b>c</b>` leaves an empty `<b>` in ours. The web platform tests in `editing` are where the rest shows: 36% beside 69%.
Google Docs draws on a canvas and listens to a hidden field: try it apart.

**Done when.** `editing` is past 62%, and a page of text with a list, a table and a picture is made in three of the
common editors without a difference.

### Form controls, the details

**What you get.** Fields that look and feel finished.

**Now.** Compared with Firefox 162 on a page of ours, still different: a progress bar without a value does not move; the
dot of a radio button that is made larger; the size of a slider's thumb that the page styles; `<legend>` when it is not
the first child of its `<fieldset>`; the height of an empty list; square corners in the shadow of checkboxes and radio
buttons. The lists and the calendar are the window's (`crates/view/src/calendar.rs`, `color.rs`, `menu.rs`), the rest is
`servo-script/dom/html/form_controls` and `servo-layout`.

**Done when.** Each has its small page, or a line that says why it stays.

### Storage: IndexedDB

**What you get.** Apps that keep much on your computer (mail, documents, maps) do not lose their way.

**Now.** `servo-script/dom/indexeddb` and `servo-storage/indexeddb`. `getAllRecords()`, and `getAll()` and
`getAllKeys()` with their options in an object, are not there. Renaming a store or an index in a transaction that is
undone, the order of some events, and the numbers a store makes by itself differ in some cases. A thousand stores in one
database, or two large cursors at once, are slow.

**Know first.** By how many tests each costs, the options in an object come first, then the copies of unusual objects:
`structured-clone.any` never answered when we ran it, though each kind of object we tried by itself came back whole. The
cause was not looked for.

**Done when.** `IndexedDB` is past 98%.

### Service workers and messages from sites

**What you get.** Sites that work without the network, and tell you of a message when their tab is closed.

**Now.** A site can keep a service worker, answer its own requests with it and open without the network
(`servo-script/dom/serviceworker`, `servo-net/service_workers.rs`). Missing: workers of type `module`; the request a
navigation may send ahead (`NavigationPreloadManager` is there and sends nothing); `showNotification()` and
`notificationclick`; `clients.openWindow()`, `WindowClient.focus()` and `navigate()`; a client's `visibilityState` and
`focused`; service workers for the workers of a page. The worker gets a request's body whole, not in pieces, and one
over 64 MB goes to the network. In a private window `register()` is refused; Firefox keeps them in memory, in cipher.

**Know first.** Messages when the site is closed (`PushManager`) come through a server the browser stays connected to:
each browser has its own. Mozilla's is free software ([autopush](https://github.com/mozilla-services/autopush-rs)) and
one could be ours. Whoever runs it knows which computer hears from which sites, not what they say.

**Done when.** Each works as in Firefox with its small page; `service-workers` is past 73%; and a message sent by a site
whose tab is closed arrives. *For the last it takes a server.*

### Sound made by the page, and WebGL

**What you get.** Music programs, games and maps.

**Now.** Sound: `AudioWorklet`, `ScriptProcessorNode` and `WaveShaperNode` are not there; the engine for the last one is
(`servo-media-audio/wave_shaper_node.rs`), and lacks its interface. WebGL is off on Windows. Elsewhere, next to Firefox
on the same Linux: it does not work in a worker (`OffscreenCanvas` gives no WebGL), `drawingBufferColorSpace` is missing,
and so are these extensions: `EXT_clip_control`, `EXT_depth_clamp`, `EXT_float_blend`, `EXT_polygon_offset_clamp`,
`EXT_sRGB`, `EXT_texture_compression_bptc` and `_rgtc`, `EXT_texture_mirror_clamp_to_edge`, `EXT_texture_norm16`,
`OES_draw_buffers_indexed`, `OES_fbo_render_mipmap`, `WEBGL_compressed_texture_astc`, `_etc` and `_s3tc_srgb`,
`WEBGL_debug_shaders`, `WEBGL_depth_texture`, `WEBGL_draw_buffers`, `WEBGL_lose_context`. WebGPU is off
(`dom_webgpu_enabled`), and not built in.

**Know first.** `servo-script/dom/webgl/extensions/ext` has one short file for each extension: most of those above are
one more. A worklet runs on the thread that makes the sound: it may never wait. For WebGL on Windows see
[the drawing process](#drawing-webgl-and-players-out-of-the-browsers-process), and try it on real cards.

**Done when.** A page with an `AudioWorklet` plays without gaps while the page is busy, the list of extensions is
Firefox's on the same computer, and WebGL is on for Windows.

### Colours beyond sRGB, and HDR

**What you get.** Photographs and video show their full colour on a screen that can show it, and a bright screen shows
bright video as bright.

**Now.** Everything is drawn in sRGB. A wide-gamut colour (`color(display-p3 ...)`) is brought back to sRGB,
`drawingBufferColorSpace` is missing (see [the WebGL piece](#sound-made-by-the-page-and-webgl)), and HDR video and
images are shown in the usual range.

**Done when.** A `display-p3` colour beside the same sRGB one differs on a wide-gamut screen, and an HDR film looks as
it does in the system's own player.

### Where you are, and a screen that stays on

**What you get.** "Near me" on a map, and a recipe that does not go dark.

**Now.** Neither. Servo has the interfaces off (`dom_geolocation_enabled`, `dom_wakelock_enabled`);
`servo-wakelock/lib.rs` is the place for the second, and does nothing. Nobody asks the person: see
[calls](#calls-camera-microphone-screen) for the question.

**Know first.** The systems know the place (GeoClue, Windows' own, Core Location), and on Linux GeoClue asks a service
on the network by the names of the Wi-Fi around you; that is a choice to tell the person about. The second is a call to
the system by each: `org.freedesktop.ScreenSaver`, `SetThreadExecutionState`, `IOPMAssertion`.

**Done when.** A map finds you after a yes, on each system; a video or a recipe keeps the screen on while its tab is
seen, and no longer.

### The network: HTTP/3, and names that stay private

**What you get.** Faster first pages on a bad line, and one thing less told to who carries your traffic.

**Now.** TLS 1.3 with the exchange that resists quantum computers, HTTP/2 and stapled answers about certificates.
Missing: HTTP/3, the encrypted name of the site (ECH), and compressed certificates.

**Know first.** The third is a small piece in `rustls`' configuration (`servo-net/connector.rs`). ECH wants the site's
DNS record of type `HTTPS`, which the system's own resolver does not give: it takes one of ours, and with it the choice
of whom to ask. HTTP/3 is another library (`quinn` with `h3`) beside hyper, chosen by the `alt-svc` header and that same
record. They are here because they are good for people: never to look like another browser.

**Done when.** A server that has only HTTP/3 answers; a test page for ECH says yes; and a line that loses one packet in
fifty opens the sites of the list as fast as Firefox does.

### Ask for HTTPS first

**What you get.** A link or an address written `http://` is tried over HTTPS before the browser falls back to plain
HTTP, and a mode can refuse plain HTTP outright, so who carries the line cannot read or change a page the site serves
over HTTPS.

**Now.** A typed name already goes over HTTPS: `as_url` in `browser/src/address.rs` turns `servo.org` into
`https://servo.org/`, and only localhost, an IP, or a bare name with a port go over plain HTTP. What is missing: a link
or an address written `http://` is opened in the clear, not tried over HTTPS first; a typed name whose site has no HTTPS
does not fall back, it fails to open (the "Can't reach" page); and there is no mode that refuses plain HTTP.

**Done when.** An `http://` link opens over HTTPS where the site has it; a typed name whose site has no HTTPS still
opens, over HTTP, after a visible fall back; and a mode that refuses plain HTTP can be turned on.

### Names asked for in private

**What you get.** Who carries your traffic does not see every site you look up by name.

**Now.** The system's resolver is used, in the clear. The network piece above needs a resolver of ours for ECH's
`HTTPS` record; the same resolver, asked over HTTPS (DoH), is what keeps the lookups private, with the choice of whom
to ask.

**Done when.** The person can choose a resolver reached over HTTPS, the lookups go there and nowhere else, and a test
shows nothing asked for in the clear.

### Sites that ask whether you are human

**What you get.** Fewer doors closed because the browser is new.

**Now.** Some sites behind Cloudflare open by themselves and some do not. The stricter kind, which shows everybody a
box, has not let us in. Varco leaves the check alone.

**Know first.** The check runs a page's scripts and looks at many things a browser has: in our tries, each interface
that was missing or answered in an odd way counted, and the name in the request did not. So the honest way is this phase:
a more complete engine. What is out of the question is written in [the rules](CONTRIBUTING.md#the-rules-that-hold): no
other browser's name, nothing that answers or changes the check, no click made by a program. Try with one visit, from a
home's address, and compare with Firefox on the same line: from a data center Firefox is stopped too.

**Done when.** The sites of the list that have a check open in Varco as often as in Firefox. *Asking those companies to
know the browser takes [a person](#what-needs-money-a-contract-or-a-person).*

### Small faults that are known

- **A heading painted with its background can vanish.** `background-clip: text` is drawn only for a linear or radial
  gradient (`build_text_fill` in `servo-layout/display_list/mod.rs`); with a `conic-gradient()` or a `url()` picture the
  text gets only the `background-color`, so with `color: transparent` and none it is not seen at all. `background-size`
  and `background-position` are not read either. Done when a heading with each of the three shows as in Firefox.
- **A mask that is not a simple gradient or picture is ignored in part.** A `conic-gradient()` mask leaves the element
  unmasked; for a picture mask, `mask-repeat`, `mask-mode: luminance`, `mask-clip`, `mask-composite` and the layers past
  the first are not handled (`servo-layout/display_list/mask.rs`). Done when a box masked each way looks as in Firefox.
- **A phone's video looks squashed.** FFmpeg turns the pictures as the file asks, and we go on using the width and
  height from before the turn: `parse_info` in `crates/player/src/lib.rs`, where it meets `Display Matrix`. To see it:
  `ffmpeg -display_rotation 90 -i a.mp4 -c copy turned.mp4`. Look at `crates/media-source` too, which has the size from
  elsewhere. Done when both show it as tall as Firefox does.
- **A video may stop for a moment, or stay black, when the card fails.** Read in the code and never seen: if it fails
  while the site changes quality, the pictures that were on their way are lost (`crates/engine/src/mse.rs`, at "Another
  quality"); if OpenGL cannot draw the picture of a video that is paused, nobody asks for it again until you press play
  (`servo-paint/card_images.rs`, `crates/gpu/src/known.rs`). Waiting for the old decoder before starting the new one is
  not the answer: it takes away the margin at each change of quality, for everybody. Done when a test makes the card fail
  at both moments and the picture is right.
- **Two that wait for the same file.** If the first to ask for a file is a request that stops the page
  (`XMLHttpRequest` without `async`), or its content cannot be unpacked, who asked for the same one in the meantime may
  not be told: read in the code, and not seen on a site (`awaiting_body` in `servo-net/http_cache.rs`, and
  `http_loader.rs`). Done when a test does both at once.
- **Lines a little taller or shorter on the Mac.** Firefox rounds a font's height above and below the line to whole
  pixels; `servo-fonts/platform/macos/font.rs` does not, and the other two systems do. Three pages of the tests are left
  out on the Mac for it (`"mac": false`). Done when they are not.
- **Google's consent window has the wrong font.** Its title is not in the site's own font, which was never asked for. The
  cause is not known, and Google asks for a proof after a few visits: make a small page with the same style sheet.

## Phase 4: everybody can use it

### Screen readers

**What you get.** A person who does not see can use the browser and the pages.

**Now.** Neither the window nor a page describes itself: no element in `browser` or `crates/view` has a role or a
name. This is the largest hole of all for the people it touches. Both halves have their tool waiting. GPUI, which draws
the window, speaks [AccessKit](https://accesskit.dev) on all three systems: an element with an id takes `.role(…)` and
`.aria_label(…)`. Servo makes the same kind of tree of a page (`set_accessibility_active` in `servo/webview.rs`,
`servo-layout/accessibility`, the preference `accessibility_enabled`), and nothing of ours asks for it.

**Know first.** Begin from the window: its buttons and fields come from a few functions (`crates/ui/src/controls.rs`), a
role and a name there reach most of it, and it needs no Servo to build (`--no-default-features`). GPUI can print its tree
(`Window::debug_a11y_tree_json`), so a test can ask that no button is without a name. A page's tree then hangs under the
page's view (`crates/view/src/view.rs`): the comments on `set_accessibility_active` say in what order the two must be
sent. The page's half is far from whole: 8% of `html-aam` and 9% of `accname`. Making a tree costs time at each change:
only while something listens.

**Done when.** With Orca, NVDA and VoiceOver one can open an address, sign in, read an article by headings and links,
fill a form and hear a message appear; `html-aam` and `accname` are past 54% and 68%; and the test of the window fails
when a button has no name.

### Everything from the keyboard, and for every eye

**What you get.** No mouse needed, and a window that follows your system's contrast, size of text and wish for less
motion.

**Now.** Most commands have a key (`browser/src/actions.rs`), and Tab goes through a page. Not looked at whole.
Pages always hear the ordinary values: `forced-colors` and `prefers-contrast` are fixed in
`stylo/servo/media_features.rs`.

**Done when.** Each thing in the window can be reached, seen to be reached, and used from the keyboard; the window and the
pages follow the system's high contrast, text size and reduced motion, while they are open; colors pass WCAG 2.2 AA in
both themes.

### The window in your language

**What you get.** Varco in the language of your computer.

**Now.** English alone, with the words in the code (`browser/src`, `crates/view/src`), and the sentences for a site
that cannot be reached in `servo-net/reasons.rs`. Pages are asked for in the system's language already.

**Know first.** Whole sentences with places for names, never pieces put together, and plurals by each language's rule
(Fluent, by the crate `fluent-bundle`, has both). Arabic and Hebrew turn the whole window around: the tabs, the address
bar, the arrows. German is a third longer than English. People translate where they can do it without Git.

**Done when.** No word is left in the code, shown by a test; ten languages are whole, one from right to left; and a new
word that is not translated shows in English.

### Text written with a composition, touch, and other screens

**What you get.** Chinese, Japanese and Korean writing, fingers, and two screens of different density.

**Now.** Composed text works by the window's own protocol (`Command::Compose`), tried with made-up events, dead keys and
two layouts, and by nobody who writes so every day. Lines are right at 125, 150 and 175%. `browser/src/frame.rs`
has touch for the frame of the window; in a page, touch and the pinch were not tried on a real screen.
`servo-paint/scrollbars.rs` draws our bars.

**Done when.** Somebody who writes Japanese and somebody who writes Chinese use it for their own things with their own keyboard on
each system; two fingers scroll and pinch as in Firefox; a window dragged between two screens is sharp on both.

## Phase 5: everyday browsing

### Passwords

**What you get.** Varco offers to keep a password, fills it in, and suggests a strong one.

**Now.** Nothing: the window fills no page's field. The names and passwords that a server asks for by itself are kept until
the browser closes, and not on the disk. The import leaves the other browser's passwords where they are.

**Know first.** Only after [each site has its process](#a-process-for-each-site-and-nothing-for-the-others): the window
must know by itself which site a page is, never hear it from the page. Kept in cipher with a key the system holds
(Secret Service or its portal, DPAPI, the Keychain), in a file of its own beside `browser/src/store.rs`. Fill only
after a click in a field, and only for that very site; a frame of another site gets nothing. Which fields are the name
and the password is a craft of its own: Firefox's rules are public, and under our licence.

**Done when.** On the sites of the list that have a sign-in: it is offered, kept, filled and changed as in Firefox; the
file is of no use on another computer; passwords come in and go out as a CSV file.

### Names, addresses and cards

**What you get.** A form for a delivery is filled with one click.

**Now.** Nothing. It goes with the piece above, and is made of the same parts: `autocomplete` on a field says what it is.

**Done when.** The forms of ten shops are filled right, and a card is never filled without a question.

### Printing

**What you get.** Ctrl+P, and a page saved as PDF.

**Now.** Nothing anywhere: Ctrl+P does nothing, `window.print()` is commented out in
`servo-script-bindings/webidls/Window.webidl`, and Servo has no way to lay a page out on sheets. A site finds no
`print`, and its button does nothing.

**Know first.** Three parts: the page laid out again at the width of the sheet with `@media print` and cut into sheets
(begin from [columns](#text-in-columns-whole)); drawing the sheets into a PDF, with text as text; the window's preview
and the system's printers. The PDF is worth having by itself, before the printers. A picture of the page in a PDF is not
it: nobody can search or copy it.

**Done when.** An article of Wikipedia, an invoice and a boarding pass print as from Firefox on each system, and the text
of the PDF can be copied.

### PDF in a tab

**What you get.** A PDF opens where you clicked it.

**Now.** The system's program opens it, after a click (`browser/src/panels.rs`).

**Know first.** Two ways. PDF.js, which Firefox has, is a page: nothing new to close off, and it tries our canvas and
fonts hard; it needs to be served from the browser's own address, not a site's. PDFium is faster and is C++: only in a
closed process.

**Done when.** A form is filled and saved, a long document scrolls well, and find and links work.

### Extensions

**What you get.** Your blocker, your password manager, dark pages.

**Now.** [Declarative extensions](crates/extensions/README.md) can supply local network filter lists.
AdBlock is built in, with network rules and a user stylesheet. Settings lists the extensions and remembers which
are enabled. Running published WebExtensions and executing third-party scripts are still open work.

**Know first.** The interface to have is the one Chrome, Firefox and Safari share, now written down as a standard
(WebExtensions, Manifest V3), with the blocking of requests that Firefox kept. The first ten extensions by use tell which
parts matter: `storage`, `tabs`, `scripting`, `declarativeNetRequest` and `webRequest`, messages, a panel. Scripts of an
extension see a page's elements and not its variables: worlds apart inside one page, which Servo gives to its own user
scripts only in part. An extension is a program by a stranger with the person's pages in its hands: its process is
closed, and what it may see is asked. Needs [service workers](#service-workers-and-messages-from-sites) whole.

**Done when.** uBlock Origin, Bitwarden and Dark Reader work from their own published packages for Firefox, and what each
may do is said before it is installed.

### A site as a program of its own

**What you get.** A site you use like an app opens in its own window, without the address bar and the tabs, with its
own icon where programs are started.

**Now.** Every site opens in the browser's window; there is no way to keep one as its own program, and the engine
reads no web app manifest.

**Done when.** A site with a manifest can be kept, opens in a plain window with its name and icon, and stays apart
from the browser's other tabs.

### Bookmarks, tabs and passwords on your other computers

**What you get.** Sync.

**Now.** Nothing leaves the computer. Bookmarks, history and tabs are files (`browser/src/store.rs`).

**Know first.** Put in cipher on the computer, with a key the server never sees. Firefox's is documented and free
software, server included, and its client is in Rust (`application-services`): sync with Firefox itself would also bring
the phones we do not have. Before anything: each thing needs a name of its own and the time of its last change, which the
files do not all have, and a bookmark deleted here must not come back from there.

**Done when.** Two computers changed apart agree after they meet, nothing is lost or doubled, and what the server keeps
is unreadable to who runs it. *It takes a server, or an agreement with who has one.*

### Reading, translating, spelling

**What you get.** An article without its noise, a page in your language, a line under a word that is wrong.

**Now.** The [reading view](browser/src/reading.js) finds an article by short rules of our own and shows it in the
window's own text. It drops tables and forms. Translation and spelling: nothing.

**Know first.** For the first, Mozilla's `Readability.js` has the rules everybody expects, where ours
miss an article. For the
second, the models of Bergamot translate on the computer itself, so nothing of the page is sent; each pair of languages
is a download of some tens of megabytes. For the third, Hunspell's dictionaries are what others use, by the crate
`spellbook`; the engine has to draw the line and say where the word is.

**Done when.** Each works with no network, or says before it uses one.

### Small things of the window

- **Downloads** (`panels.rs`, `store.rs`): pause, and go on after a restart. The list is kept; a download is not.
- **Bookmarks** (`bookmarks.rs`): folders inside folders. There is one level now.
- **Tabs** (`strip.rs`): dragged into another window, where a menu moves them now; in groups; asleep when not used for
  long.
- **Search engines** (`address.rs`): those a site offers. Your own are added by hand in Settings.
- **The page**: save it whole, where now its HTML is downloaded again without images; see its source, a picture of it whole, picture in picture for a video.
- **Several people on one computer**: `VARCO_PROFILE` gives another folder, and nothing in the window does.
- **History** at a hundred thousand rows: the file is written whole each time, and was not measured there.
- **Settings of a site**: what it may do, how much it keeps, all in one place; its data deleted alone.

Each is done when it is there on each system, reached from the menu and from the keyboard, with its test beside those of
`browser/src`.

### Developer tools

**What you get.** F12, for those who make sites; and for those who work on Varco, a look inside a page.

**Now.** Nothing in the window: the only way is `Command::Inspect` in the interface, which says what is under a point.
Servo has a server that Firefox's own tools connect to (`servo-devtools`, built in through `default_tooling`, off with
`devtools_server_enabled`).

**Know first.** The browser promises that it listens on no port. So the first step is for who builds it: the server turned
on by an argument, on this computer alone, in builds that say so in the window. Tools in the window come later: the same
server, spoken to from inside and never through the network.

**Done when.** Elements, styles, the console, the network and the debugger work from F12, on a page and on a worker.

## Phase 6: fast and light

### The window answers at once

**What you get.** Typing, clicking and moving between tabs feel instant; nothing stutters while a page loads, scrolls
or animates; tabs and panels slide rather than jump; and the small things — a new tab, the settings, a page that
failed — are a pleasure, as in the browsers people praise for this (Chrome, Safari, and the newer ones).

**Now.** Nothing of the feel has a number yet: the time from a key to its letter, and from a click to the tab it
opens, is measured and bounded nowhere. By design the window should stay quick under a busy page — the address bar and
the strip are the window's own elements on its thread, the page is on the engine's (`view.rs`) — but this is not
measured. Frames are not tied to the screen: the engine makes them on a fixed 8 ms timer
(`vendor/servo-paint/refresh_driver.rs`), the window draws when something asks it to, and the page's next frame waits
for the window to show the last (`view.rs`), so they do not pile up; how many drop while scrolling or animating is not
measured. Nothing in the window moves but the spinner (`crates/ui/src/controls.rs`): a tab that opens, closes or is dragged past another
jumps to its place. Gestures: none — two fingers do not go back or forward, and there is no pinch to zoom; the mouse's
back and forward buttons work (`shell.rs`), and a wheel or touchpad scroll reaches the page as it comes, with no
momentum of ours. A new tab (`start.rs`) shows up to eight most-visited sites and the last four closed, the mark and
one line before there are any, and offers once to look for updates and to import from another browser; a private one
says what it keeps. Settings (`own.rs`, Ctrl+comma): the look (system, light, dark), the search engine from a list,
reopening the last tabs, the bookmarks bar, where downloads go, the default browser, import, updates, what each site
may do, and deleting browsing data — with no search in it, no changing of shortcuts, and no fonts or default zoom. A
page that failed shows one of the window's own (`failure.rs`): "Can't reach <host>" with the reason and Try again; a
certificate with Go back and the way on behind details, and none when it is fatal; "The browser engine stopped" with
quit and open again; a file the engine can't show offering the system's program. The reasons come from the engine, in
its words, and some are technical.

**Know first.** Measure each from the outside, as a person feels it: the time from a key to its letter in the address
bar, from a click to the tab it opens, and the frames dropped while a page scrolls and while a tab opens — each beside
Chrome and Safari on the same computer. Only then is it known what to mend. Left for later, because pages came first
and not because they are not wanted: motion for tabs and panels, the gestures, touch tried on a screen, and reaching
every one of the window's own controls with the keyboard and a screen reader (that last with [Phase
4](#phase-4-everybody-can-use-it)). Trying again by itself when the network returns, and a guess at a mistyped name,
are not there either.

**Done when.** The time from a key to its letter and from a click to the tab are within a frame of the better of
Chrome and Safari; frames hold the screen's rate while a page scrolls and while a tab opens; two fingers go back and
forward; and the first start, the empty tab, the settings and the pages that say something went wrong stand beside
theirs without looking the poorer.

### Scripts and layout

**What you get.** Sites that answer at once on an old computer.

**Now.** Speedometer 3.1 reaches about two-fifths of Firefox's score on the same computer (5.7 against 14.3).
JavaScript is Firefox's own engine with all of its compilers, so the difference is not there: it is in
what the page asks of us, elements, style and layout.

**Know first.** Look at one part of Speedometer at a time (`?suite=`), and at where the time goes with
`perf record -g` on a release build with `debug = 1`. What we found so far was never the arithmetic: a layout made again
for the whole page when one box changed, a list gone through sixty times a second for one dot that moved, a picture made
again when its place had not changed. Servo lays out boxes side by side on several threads, and small pages lose by it.

**Done when.** Speedometer 3.1 is at 90% of Firefox's on the same computer.

### Drawing

**What you get.** Smooth scrolling and games on a weak card.

**Now.** The last MotionMark 1.3.1 comparison predates GPU canvas drawing (780 against Firefox's 1270).
WebRender draws the page. Canvas 2D can send a full redraw of solid shapes to one shared Vello renderer
(`vendor/servo-canvas/vello_backend/accelerator.rs`). Small draws, pixel reads and frames with text, filters or
shadows stay on the processor. A page batches up to 64 solid draws per message. The canvas thread still serves
all tabs.

**Know first.** The card's picture still comes back to memory for WebRender. Measure that transfer and Vello's
scratch buffers before extending this to more kinds of drawing. Compare `canvas` and `canvas_frames` in
[perf](perf/README.md), then repeat MotionMark on hardware. A page with an animation that never ends keeps us
awake: a quarter of a core for the dot beside a bookmark on Wikipedia.

**Done when.** MotionMark is at 90% of Firefox's on the same computer, and that dot costs less than 5% of a core.

### From the card to the window, on Windows and the Mac

**What you get.** Less battery for the same video.

**Now.** On Linux a page that moves goes from the engine to the window without leaving the card (`crates/gpu`,
`vendor/gpui-pre-wgpu`), and videos are decoded there by `varco-video`: a 1080p H.264 video costs 9% of a core on our
computer of 2015, and 45% in a version without the two. On Windows and the Mac each picture is decoded by the processor,
read back from the card and sent there again.

**Know first.** On Windows: a texture shared between two devices of Direct3D 11, and Media Foundation or D3D11VA to
decode. On the Mac: `IOSurface` and VideoToolbox. A decoder in its own closed process, as on Linux. Decoding on the card
and bringing the picture back to memory gains nothing: we measured it, the way back costs what the card saved. The card
that decodes must be the one that draws. NVIDIA on Linux has no VA-API without another package: Vulkan's own video
decoding is the way there. Ask the card what it can do, how large and how fast, and fall
back to the processor when it cannot.

**Done when.** The same video costs within 20% of what it costs in Firefox on the same computer, on each system.

### Memory, and tabs that sleep

**What you get.** Fifty tabs on 8 GB.

**Now.** Ten real sites take 950 MB, and 390 MB for graphics. Three pages of a tab's history are kept alive
(`session_history_max_length`). Files a site sent are kept in memory alone: `servo-net/disk_cache.rs` is there and off,
since it has no folder (`network_http_disk_cache` in the preferences).

**Know first.** Freed memory does not go back by itself: `crates/engine/src/mac.rs` and the choice of the allocator in
`crates/engine/Cargo.toml` are about that. A cache on the disk is a record of where you have been: apart by site, none
for private windows, and deleted with the rest.

**Done when.** With the ten sites and with fifty tabs, memory is at most what Firefox takes; a tab not seen for long
gives most of its own back and is where you left it when you return.

### Battery

**What you get.** An evening away from the plug.

**Now.** A page that stands still costs nothing, a window nobody sees costs nothing, and a frame out of view draws once a
second. Never measured on battery.

**Done when.** On one laptop, an hour of reading and an hour of video each cost within 10% of Firefox, measured by the
battery itself.

## Phase 7: every system

### A version for the Mac

**What you get.** Varco on a Mac.

**Now.** The engine, the view and the browser build and run there, and the page tests pass once a day
(`.github/workflows/mac.yml`, which also takes pictures of the window). There is no package.

**Know first.** The engine is on the program's own second thread without a window of its own (`crates/engine/src/mac.rs`).
It waits for [closed processes](#closed-processes-on-the-mac), a signature and Apple's own check of each version
("notarisation"). Then the Mac's ways: the menu at the top, its keys, full screen in a space of its own, the default
browser, the pictures of the page through `IOSurface`.

**Done when.** A signed file for Apple's processors opens on a new Mac with no warning, updates itself, and has been
somebody's only browser for a while. *[It takes a membership](#what-needs-money-a-contract-or-a-person).*

### An installer for Windows

**What you get.** A program in the Start menu, that goes away whole.

**Now.** A `zip`. `browser/src/default.rs` writes what makes it the default browser for the folder it is in, and
must be asked again if that folder moves.

**Know first.** For the person alone, without an administrator's password, as the other browsers do: then updates need
none either.

**Done when.** One file installs, opens, updates and removes it, leaving nothing in the registry.

### Linux: packages people have

**What you get.** Varco from your own store.

**Now.** `.deb` and `tar.gz` for Intel, for glibc 2.39 or later (`packaging/package.sh`).

**Know first.** Flatpak reaches the most systems with one file; whether our closed processes work inside its own was
not tried (they ask the kernel for no new user space, so they should). A repository for `apt` and one for RPM bring
updates by the system. FFmpeg and `varco-video` are beside the program in each.

**Done when.** It is on Flathub, and `apt upgrade` and `dnf upgrade` bring the new version.

### ARM

**What you get.** Varco on a Raspberry Pi 5 and on Windows laptops with an ARM processor.

**Now.** Only the Mac's processors are tried. GitHub has free machines with ARM for Linux and Windows.

**Know first.** SpiderMonkey, FFmpeg and dav1d have their fast parts for ARM; `varco-video` lists the kernel calls it may
make by processor (`crates/gpu/video/lock-in.h`): look there first.

**Done when.** The page tests pass on both, and the packages are made with the others.

### The stores

**What you get.** One click, and updates by the store.

**Now.** None. The name of the program, its icon and its texts are in `packaging` and `browser/assets`.

**Know first.** Microsoft's takes browsers with their own engine and signs what it gives out. Apple's store for the Mac
closes programs in a way a browser with its own processes finds hard: a signed file from our own page is the usual road.

**Done when.** It is in Microsoft's, from the same workflow. *It takes an account in somebody's name.*

### Phones

Not now. An engine that answers to fingers, and a window for each system, are a project of their own; Servo runs on
Android and OpenHarmony, so the door is open.

## Phase 8: an engine others can build on

### An interface that stays

**What you get.** An app that shows pages with `varco-engine` or `varco-view`, and moves to the next version without surprises.

**Now.** `crates/api` has the commands and the events, `crates/engine` the engine, `crates/view` the page for GPUI apps,
`crates/example` the smallest app. They change with every version, and only a commit names one: `publish = false` in
`Cargo.toml`.

**Know first.** Adding a variant to `Command` or `Event` breaks exhaustive matches. Adding a field to `Frame`
breaks struct literals, including those in tests. Decide which types need `#[non_exhaustive]` and provide
constructors before promising a stable interface. Since 0.4.0, a host calls `varco_engine::page_process()`
first in `main` or supplies a separate executable with `page_program` before starting the browser.
Check the allocator of the whole program on each target.

**Done when.** `cargo semver-checks` runs on each pull request; each public item has a line of documentation, with an
example that is compiled; a file of changes says for each version what an app must do.

### Check an app with its own view

The [example](crates/example) uses Varco's view. Also test a downstream app that consumes
`varco_engine::Incoming` directly. Keep its released revision pinned while testing an upgrade in a separate
checkout. Record both commits and run the same checks against the pin and the candidate.

| Check | What must pass before switching engines |
| --- | --- |
| Build | Run `cargo check --locked --tests` on the host and its UI with the original lockfile. Change the engine revision, review the lockfile diff and repeat. Check matches on events, frame construction, keyboard input, diagnostics and the media decoder. |
| Display | Exercise a view that uses CPU tiles alone and one that accepts GPU pictures. Resize, hide and restore a tab and acknowledge frames with `FrameShown`. On macOS, verify that the host displays frames and sends `Show` without the former WebKit overlay methods. |
| Startup and recovery | Start the packaged app normally and through a link. On Linux and Windows, stop one test page process. Check `Crashed`, interact with another site and use the host's reload button. Verify that the error disappears, the page responds again and no child remains after exit. Test Windows on a clean installation. |
| Host services | Check the host's forwarded local URLs, agent commands, saved permissions, private tabs and media playback. Verify that a host without extensions loads pages without installing a filter. |

List any required host changes in the upgrade notes. Keep the previous engine available to that host until
the updated build passes on every platform it ships.

### On crates.io

**What you get.** `cargo add varco-engine`.

**Now.** An app takes it from this repository.

**Know first.** The current build uses path dependencies on our modified Servo crates. Publish the independent
Varco libraries in dependency order. Check that the published engine resolves every dependency from the registry
in a project outside this workspace.

**Done when.** An empty app with one line in its `Cargo.toml` shows a page.

### Maintain Servo during the migration

**What you get.** The released browser keeps receiving fixes while the in-house engine is being built.

**Now.** The current backend uses Servo 0.9.0 with [local patches](vendor/README.md).
The [upgrade guide](CONTRIBUTING.md#moving-to-a-newer-servo) applies while it ships.

**Know first.** Keep Servo-specific fixes in the adapter or the vendored crates. Share regression cases across
both backends and [send applicable fixes upstream](CONTRIBUTING.md#what-goes-to-servo). New public interfaces
use Varco types so applications can move between engines without importing Servo.

**Done when.** The in-house engine meets the [release criteria](#integration-and-release-decisions) and
the browser, engine and example build and ship independently of Servo.

## What needs money, a contract or a person

Each of these is the maintainer's to decide. Nothing here has been bought or asked for.

| What | What it takes | Which pieces wait for it |
| --- | --- | --- |
| A certificate for Windows | An authority that signs for a name it has checked, paid by the year. Microsoft's own service, by the month, is for [organisations in some countries, those of the European Union among them, and for single persons only in the United States and Canada](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart). | Signed packages, the installer |
| Apple's developer programme | [99 US dollars a year](https://developer.apple.com/programs/whats-included/), for a person or an organisation. The right to use the Mac's passkeys is asked for apart. | A version for the Mac |
| Widevine | [An agreement with Google](https://developers.google.com/widevine/drm/overview), without a fee; they may say no. PlayReady is Microsoft's, by a licence of its own. | Protected video |
| Patents on H.264 and AAC | The patents behind H.264/AVC are licensed as a pool by [Via LA](https://www.via-la.com/licensing-2/avc-h-264/): the published fees are per codec made or sold — none below a yearly number of units, then a set fee each, to a yearly cap — and streaming is licensed apart. AAC's are a [Via LA pool](https://www.via-la.com/licensing-2/aac/) too, with its own published per-unit and software terms. | The video and sound a page plays |
| A list of dangerous sites | Google's terms accepted by somebody: [free if nothing is sold](https://developers.google.com/safe-browsing/terms), otherwise their paid service. | Dangerous sites |
| Servers | For crash reports, for messages from sites, for sync: each with somebody who answers for the data and pays for the machine. | Those three |
| Where the person is, on Windows and Linux without a chip for it | A service that knows the Wi-Fi around: [beaconDB](https://beacondb.net) is open and says itself that it is young; the others are paid. | Where you are |
| Computers | Windows and Linux with an Intel, an AMD and an NVIDIA card, a Mac, a laptop to measure its battery. | Phase 1, phase 6 |
| Asking to be known | Cloudflare and others like it hear from who makes a browser, by name. A company answers a person, not a repository. | Sites that ask whether you are human |
| A second maintainer | Somebody who can publish a version when the first cannot. | How fast a fault is mended |
| Somebody from outside who tries to break in | A review of the closed processes by people who do this for a living. | The gate of phase 2 |

## Faults seen once, and not explained

- On a new Ubuntu, once, the first page (GitHub) never came: a minute with the wheel turning, an empty page and no
  error. Then 178 starts out of 178 went well on the same system, 16 of them the first on a new machine. From outside it
  looks like a server that does not answer. If it comes back, before closing: the open connections (`ss -tnp`) and what
  each thread is doing (`gdb -p <pid> -batch -ex 'thread apply all bt'`).
- On X11, now and then, a video of 60 pictures a second stays at 30. Seen in another app with this engine, not in Varco.
