# Contributing

Bug reports and pull requests are welcome. This is all one needs to work on Varco with a clone of this repository;
what there is to do is in [ROADMAP.md](ROADMAP.md).

- [A page looks wrong or does not work](#a-page-looks-wrong-or-does-not-work)
- [The rules that hold](#the-rules-that-hold)
- [The computer it takes](#the-computer-it-takes)
- [Without a computer that can: GitHub's machines](#without-a-computer-that-can-githubs-machines)
- [How the parts talk](#how-the-parts-talk)
- [Tests](#tests)
- [Changing a Servo crate](#changing-a-servo-crate)
- [Moving to a newer Servo](#moving-to-a-newer-servo)
- [Looking for what is wrong](#looking-for-what-is-wrong)
- [Publishing a version](#publishing-a-version)
- [Publishing a version of Varco OS](#publishing-a-version-of-varco-os)

## A page looks wrong or does not work

Open an issue with the address, what you see, what another browser shows (a screenshot of both is best), the version
(`varco --version`), and your system. If you can cut the page down to a few lines that still go wrong, that is most of
the fix.

Try it in [Servo's own browser](https://servo.org/download/) too, if you can. If it goes wrong there, the bug is
Servo's: fixing it there helps everyone, and we take it from there.

Security problems do not go in an issue: see [SECURITY.md](SECURITY.md).

## Where shared code goes

One workspace lets each program choose the smallest set of libraries it needs.
Start a feature in the crate that uses it. When a second caller needs the same behavior, move the
common implementation and its tests to the lowest layer both can use. Keep the callers' policy local.

| Use case | Depend on | Keep outside |
| --- | --- | --- |
| Native application or desktop panel | `varco-ui` and GPUI | Browser profiles, web engine and page state |
| App with a web page | `varco-view` and a host-provided engine | Browser chrome and Linux session |
| Host with its own view | `varco-engine` and its re-exported messages | GPUI and the desktop |
| Message consumer or test double | `varco-api` | Engines, display servers and toolkits |
| Browser | UI, view, extensions and the engine | Desktop shell, compositor and distribution |
| OS image | Packaged programs and session configuration | Copies of application code or vendored system packages |

The [browser package](browser/Cargo.toml) is `varco-browser`. Keep the executable name `varco` for the
launcher, file associations and packaging. The application icon and [Linux desktop entry](browser/assets/varco.desktop)
belong to the browser. The desktop launcher lives in `desktop/shell`. Shared icons
and fonts live once under `crates/ui/assets`, with their licenses. The distribution uses the same
license collector as the browser. A new system control starts as a module in the desktop. Extract an
adapter when another program needs it. Prefer the system service's own protocol when one exists.

For OS work, follow the [architecture](os/ARCHITECTURE.md), [delivery order](os/ROADMAP.md#delivery-order)
and [release requirements](os/RELEASE.md). New Varco desktop applications and installed system tools
are written in Rust; the Linux kernel, drivers and retained services have their own implementations.
Build scripts are tooling, not a claim that the installed system is entirely Rust. Describe any new
retained system dependency, its update source and privilege boundary in the architecture document.
Keep development-session checks separate from image, installation and hardware qualification evidence.

## The rules that hold

- **Varco says its name.** `Varco/` is in every request. No code makes the browser pass for another one, answers a site's
  check for bots, gets around one, or clicks on one by itself. A site that turns us away is a reason to mend the engine
  or to write to the site.
- **Document browser network activity** in the [privacy section](browser/README.md#what-it-sends-and-to-whom)
  and get consent before adding new requests. The browser listens on no port.
- **No test is skipped to get green.** One that fails is telling something: find out what and mend it. If the test was
  wrong, say in the commit why, and measure again what it measured. A page left out on one system
  (`"linux": true`, `"mac": false`) has its reason written beside it.
- **`main` is green, and is never rewritten.** What is not known to pass goes on a branch, and comes to `main` when
  Linux and Windows are green. When `main` turns red, that comes before anything new.
- **The engine is Servo with our patches.** One written from zero was tried and removed, and is not taken up again: a page
  is mended in `crates/engine` or in a crate of `vendor` ([why, and what comes next](ROADMAP.md#the-engine-is-servo-with-our-patches)).
- **A fix for a page comes with a small page** in the tests that goes wrong without it.
- **A change to a crate in `vendor` is marked** `local patch` in the code and has a line in
  [vendor/README.md](vendor/README.md).
- **Nothing is said to work that somebody has not seen work.** In the README, in a commit, in a version's notes: what was
  tried, where, and what was not.
- **English, plain**, in names, comments and commits. A comment says why, not what. A commit's first line says what
  changes for who uses it, as a sentence: `git log` is full of them.
- `cargo fmt` is not used: lines are as wide as they need, and it would rewrite files that nobody touched.

What you send is under the repository's license, [MPL-2.0](LICENSE), or for a crate in `vendor`, that crate's.

## The computer it takes

Much of the work needs no Servo at all, and any computer with Rust will do. The window, with pictures in place of pages:

```sh
cargo run --locked -p varco-browser --no-default-features
cargo test --locked -p varco-view -p varco-browser --no-default-features
```

`VARCO_STANDIN` may name a folder with those pictures, `VARCO_PROFILE` one for the settings, history and tabs, so that
yours are not touched. A bare `cargo build` makes the parts that do without the engine; `crates/media-source` and
`crates/api` have their own tests, `cargo test -p media-source -p varco-api`.

With the engine: what to install is in the [README](README.md#build). 8 GB of memory is the least, with some swap and
`cargo build -j 2`; 16 GB is at ease. What takes the memory is one crate, `servo-script`. A folder `target` for tests and
the browser grows past 20 GB. `cargo check -p varco-engine` asks for less of both and finds most mistakes.

| I want to change | It is enough to have |
| --- | --- |
| The window, its texts, settings, history, updates | Rust, no Servo |
| What a video's container holds (`crates/media-source`) | Rust, no Servo |
| The words between app and engine (`crates/api`) | Rust; then a check of the engine |
| The engine, a page, a crate in `vendor` | 8 GB, or GitHub's machines |
| The packages | GitHub's machines; or what the top of each script in `packaging` lists |

## Without a computer that can: GitHub's machines

They are free for a public repository, and for your fork of it: turn on Actions in the fork, and each workflow with
**Run workflow** can be started on any branch from its page, or with `gh workflow run check.yml --ref my-branch`. Several
of us work this way, and write on a computer that has never built the engine.

| Workflow | What it does | When |
| --- | --- | --- |
| [`desktop`](.github/workflows/desktop.yml) | Checks the native dependency tree, tests UI and shell, and uses the staged desktop on niri, in a headless display. | Desktop, OS, shared UI and build input changes. |
| [`check`](.github/workflows/check.yml) | Builds the engine and runs all of its tests, page tests included, on Linux and Windows; then the example and the browser. | On pull requests outside desktop-only work, and on engine-related changes to `main`. By hand on a branch. |
| [`window`](.github/workflows/window.yml) | The window and the view without the engine, on Linux and Windows. Short. | By itself on pull requests, and on `main` when they changed. |
| [`web-platform-tests`](.github/workflows/web-platform-tests.yml) | The [web platform tests](crates/engine/wpt) on our engine, and the table by area beside Servo's. Red when a test passes less than [known.txt](crates/engine/wpt/known.txt) says. | On changes to the engine, the areas our patches touch most. All of them by hand, and for a version. |
| [`mac`](.github/workflows/mac.yml) | The same as both on a Mac, and pictures of the example and of the browser with a page. | Once a day, and by hand. Machines with a Mac are few: it may wait long for one. |
| [`browser`](.github/workflows/browser.yml) | The packages people download, with our FFmpeg. | By hand to try them; a tag `v1.2.3` also makes a draft release. |
| [`image`](.github/workflows/image.yml) | The disk of Varco OS with the browser's package on it, started in a virtual machine, where the browser opens a page. | Changes to how the disk is made, with the last version's package. By hand, also with the number of a run of `browser`. |
| [`performance`](.github/workflows/performance.yml) | Compares two Linux packages from `browser` on one machine. See [measurements and profiling](perf/README.md). | The runner's unit tests on changes. The comparison by hand with two run IDs. |
| [`try`](.github/workflows/try.yml) | Installs those packages on machines that never had the browser, the Windows one without Microsoft's C++ runtime too, opens a page and takes pictures. | By hand, with the number of a run of `browser` or a version's tag. |

When one goes wrong, the end of its log is on the run's page, under *Annotations*; for the whole log one signs in. The
first run in a fork builds all of Servo; the next ones only what changed, from the cache of the branch or of `main`.

## How the parts talk

```
 varco-browser ── varco-view ─────┐ Command            ┌───────────── Servo ─────────────┐
 (tabs, address,  (a page as a    ├───────► varco-engine ──► constellation ──► script, layout
  bookmarks…)      GPUI view)     │ Event,   (one thread)         │               (a page's thread)
                                  ◄─────── Frame                  ├──► net, storage
                                                                  └──► paint (WebRender, on the card)
                                                       ffmpeg, varco-video: programs of their own
```

- **`crates/api`** has every word between an app and the engine: `Command` goes in, `Event` and `Frame` come out. An app
  never calls Servo.
- **`crates/engine/src/engine.rs`** is one thread that owns Servo. Commands arrive in its queue, in order; Servo's own
  wishes to be run come through the same one. While it paints it hears nothing: on a slow machine that is seconds, so
  nothing may count on being answered at once. What must happen in time (a key that repeats, an arrow that is held) goes
  through the queue too, or a release that is already there comes too late.
- **`Frame`** has the tiles of the picture that changed, as BGRA, or a texture on the card (Linux). The engine sends the
  next one after `Command::FrameShown`.
- **`fn preferences`**, there, is where Servo's features are turned on, each with its reason.
- **Inside Servo**, the *constellation* is who knows all tabs, frames and their history, and passes messages on. *Script*
  runs a page's JavaScript and has its elements; *layout* places them; *paint* draws. An event of the mouse goes engine →
  paint → constellation → script, and script's answer (used, or not) comes back the same way.
- **What plays** is `crates/engine/src/media.rs`: it starts `ffmpeg` for a file and reads pictures and sound from it.
  `mse.rs` does it for a page that feeds the video itself, with `crates/media-source`. On Linux `crates/gpu` asks
  `varco-video` first, a program in C that decodes on the card and closes itself in.
- **The window** (`browser/src/shell.rs` to begin with) keeps its files in one place, `store.rs`, and has all of its
  keys in `actions.rs`. The name, wherever it is said, comes from `brand.rs`.

On Linux and Windows each site of a tab runs in a process of its own, closed by `crates/closed`; on the Mac all pages are
in the browser's. If you work on something that a page and the browser both know:

- no `static` that both sides read or write: say it in a message;
- believe nothing a page's side says of itself, neither its address nor whether it is private;
- files, windows and programs are opened on the browser's side.

## Tests

```sh
cargo test -p varco-api -p media-source -p varco-gpu -p varco-engine
sudo apt install xvfb ffmpeg openssl fonts-dejavu fonts-liberation fonts-symbola
xvfb-run -a cargo test -p varco-engine --test local_page -- --ignored
```

The second is the one that tells: the *page tests*, one test and one process that opens small pages in the engine and
compares what they answer with what Firefox answered. It needs a display and OpenGL (Mesa in software will do), the fonts
above, and an `ffmpeg` that can also encode, as the system's can and ours cannot; it says what it left out for want of
one.

### Writing a page test

Most are a line in [`crates/engine/tests/small_pages.json`](crates/engine/tests/small_pages.json):

```json
{"name": "a soft hyphen is seen only where the line breaks",
 "html": "<p id=a>…</p>",
 "script": "[a.offsetWidth, a.offsetHeight]",
 "firefox": [120, 40]}
```

| Key | What it is |
| --- | --- |
| `name` | What is true of the page, as a sentence. |
| `html` | The page. Before it come `<!doctype html>`, UTF-8, no margins and `font: 16px/20px sans-serif`. |
| `script` | An expression. It is asked again for some seconds until it gives what `firefox` says. |
| `firefox` | What Firefox gave to that same expression, as JSON. |
| `pixels` | `[[x, y, "rrggbb"], …]`: the color at some points, for what a script cannot measure. |
| `mouse`, `wheel`, `keys` | What the person does before the script is asked: `[x, y, x, y, ms]` pressed there, let go there, held so long; `[x, y, dx, dy]`; names of keys. |
| `http` | `true`: from a small server, for what needs an origin. |
| `dark`, `scale` | For who prefers dark; a screen of another density. |
| `busy` | For how many milliseconds the app hears nothing after the page changes its title. |
| `linux`, `mac` | `true`: only on Linux. `false`: not on the Mac. With the reason. |

**The answers are Firefox's, never ours.** Write the page to a file with the same beginning, open it in the current
Firefox on Linux with the three fonts installed, do by hand what the person does, and in the console:
`copy(JSON.stringify([a.offsetWidth, a.offsetHeight]))`. Colors come from a screenshot at 100%. If Firefox and the
standard differ, follow the standard and say so in the name; if the three browsers differ among them, leave it out.

Then see it fail without your fix. A test that passes both ways says nothing.

Measure what the page is, not how fast the machine is: GitHub's draw in software and stop for seconds. Count one thing
against another in the same page (its frames against its own timer) instead of against the clock, and wait for a thing to
happen instead of for a time.

What does not fit in a line (two tabs, a server that is slow, a video) is a function in
[`local_page.rs`](crates/engine/tests/local_page.rs), beside its likes.

## Changing a Servo crate

`vendor` has the crates of Servo as published, those we changed and those between them and the engine, which find each
other by path. `git log -p -- vendor/servo-layout` shows a crate as it came and then each change.

1. Find where: Servo's own [book](https://book.servo.org) and its code are the guide, and the names of a crate's folders
   follow the standards. A web interface is a file in `vendor/servo-script-bindings/webidls` and one in
   `vendor/servo-script/dom`.
2. Change it in as few lines as it takes, near what is there, with a comment that begins `local patch:` and says why.
3. Add or amend a line in [vendor/README.md](vendor/README.md), under the crate: what it does now, and what upstream did.
4. A crate of Servo that is not in `vendor` yet: put it there as published in a commit of its own, point the others to it
   by path (`path = "../servo-…"` in their `Cargo.toml`, as the ones there do), and change it in the next.
5. `cargo metadata --locked --format-version 1 > /dev/null` says whether `Cargo.lock` is up to date; without `--locked` it
   brings it up to date. (With `--no-deps` it says yes to anything.)

### What goes to Servo

What is of use to Servo should get there: it is mended for everybody, and one line less for us to carry. But our
patches are made on the published crates and shaped for this repository, so they do not go to Servo as they are: read
[how it takes contributions](https://book.servo.org/contributing/getting-started.html), then write the change anew on
Servo's own tree, with its tests. A small page that shows the fault is welcome from anybody.

## Moving to a newer Servo

Git can carry our changes over, if it is shown the two versions as they were published. On a branch, for a crate that
goes from 0.9.0 to 0.10.0:

```sh
git switch --detach                       # a place to put the two versions as published
for v in 0.9.0 0.10.0; do
  rm -rf vendor/servo-canvas
  curl -fsSL https://static.crates.io/crates/servo-canvas/servo-canvas-$v.crate | tar -xz -C vendor
  mv vendor/servo-canvas-$v vendor/servo-canvas
  git add -A vendor/servo-canvas && git commit -qm "servo-canvas $v as published"
done
new=$(git rev-parse HEAD)
git switch -                              # back to the branch
git cherry-pick -n "$new"                 # what upstream changed, on top of ours; conflicts where both did
```

Do it for all the crates in one go: they only build together. Then:

1. `Cargo.toml` of each always conflicts, since ours point to each other by path: keep the paths, take the new
   dependencies. `Cargo.toml.orig`, `Cargo.lock` and `.cargo_vcs_info.json` of a crate are not kept.
2. At each conflict ask first whether upstream has mended the same thing: then ours goes, with its line in
   `vendor/README.md`. `grep -rc 'local patch' vendor` before and after says whether one was lost on the way.
3. New crates that stand between a changed one and the engine must be in `vendor` too: `cargo tree -d` must not show a
   Servo crate twice.
4. Servo's preferences: read what is new in `servo-config`, and what `fn preferences` turns on that is now on by itself
   or is gone.
5. Check the [browser user agent example](browser/README.md#if-you-run-a-website) against the new Servo version.
6. `check` on the branch, the packages with `browser`, and an hour with the sites one knows, beside the version before.

`webrender`, `stylo`, `taffy` and `surfman` have versions of their own: the ones that Servo's new `Cargo.toml` asks for.

## Looking for what is wrong

`probe` opens one page in the engine, without a window, and prints what comes back:

```sh
cargo run --release -p varco-engine --example probe -- https://servo.org
EVAL='document.title' SAVE=page.png SECS=5 cargo run --release -p varco-engine --example probe -- file:///tmp/a.html
```

What else it can do is at the top of
[`probe.rs`](crates/engine/examples/probe.rs) and in what it reads from the environment. For the rest:

- With `probe`, `RUST_LOG=script=debug` (or `net`, `layout`, `constellation`) prints Servo's own log, and
  `RUST_LOG=browser::net=debug BROWSER_SITE_LOG=example.com` each request to one site, with its answer and the names of
  its cookies, never their values.
- `HOST_FILE` names a file like `/etc/hosts` that only the engine reads.
- Which side is wrong? Put the page and Firefox side by side, and halve the page until one element differs:
  `getBoundingClientRect()` on every element finds the first quickly.
- A thread that ended says so on the standard error, with where: the page that waits for it is a victim.
- A page that comes out white on a computer and not on another: the fonts, the card's driver (`LIBGL_ALWAYS_SOFTWARE=1`
  takes it away), or `/dev/dri`, which your user must be allowed to open.
- Memory: the sum of `Pss` in `/proc/<pid>/smaps_rollup` for all of the browser's processes.

On Windows: a check from Linux works for the code of ours (`cargo check --target x86_64-pc-windows-gnu`), but tells
nothing of what it does. The `windows` crate alone asks for 3 GB.

## Publishing a version

For who can push tags. A version is never changed after it is public: a fault is a new version.

1. `check` and `window` are green on Linux and Windows for the commit of `main` it is made from, and `mac` was green on
   its last day.
2. `version` in `[workspace.package]` of `Cargo.toml`, then `cargo metadata --format-version 1 > /dev/null` to bring
   `Cargo.lock` along.
3. `packaging/notes/<version>.md`: what a person notices, the table of the downloads with the new names, the problems
   that are still true. It becomes the text of the release. Its links go to the tag, not to `main`.
4. Update the [browser guide](browser/README.md) and [security notes](SECURITY.md) if measurements or limitations changed.
5. `web-platform-tests` by hand on that commit: all of them, two hours. One or two of the tests it then names are often
   pages with windows that pass only at times: run its last job again, which takes minutes and gets another machine. What
   is still named passed before and does not now: it is mended, or named in the notes, with `known.txt`
   [written anew](crates/engine/README.md#test).
6. `browser` by hand on that commit, then `try` with the number of its run. Look at the pictures. Then use the packages
   yourself: the `.deb` on a clean Debian, the `.zip` on a Windows; some real sites, a video with its sound, a private
   window, a restart with tabs open, `varco --version`. `image` with the same number opens a page on Varco OS.
7. `git tag v<version>` on that commit, and push the tag. `browser` builds again, runs the web platform tests, checks that
   tag and version are the same, and makes a **draft** release: the notes with the tests' table by area, the packages,
   the sources of FFmpeg and dav1d, which their license asks for, and `SHA256SUMS`.
8. Download the draft's files, `sha256sum -c SHA256SUMS`, start them. Then
   `gh release edit v<version> --draft=false --latest`. From then on, those who said yes are told that there is a new
   version.

## Publishing a version of Varco OS

The system has its own number, in `os/VERSION`, and its own notes, in `os/notes/<version>.md`. They do not follow the browser's.

1. `desktop` and `image` are green for the commit of `main` it is made from. Look at the pictures of both.
2. `os/VERSION`, and the notes: everything a person notices, and the problems that are still true. About in Settings shows them too.
3. `git tag os-v<version>` on that commit, and push the tag. `image` builds the disk, starts it as a USB stick and makes a
   **draft** release with the disk, the list of its packages and `SHA256SUMS`.
4. Download the files, check the sums, start the disk. Then `gh release edit os-v<version> --draft=false --latest=false`. The
   latest release stays the browser's: that is where it looks for its own new versions.
