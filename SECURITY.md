# Security

## Report a problem

Please report it in private: on this repository, **Security → Report a vulnerability**
([direct link](https://github.com/faultzonsol/varco/security/advisories/new)). Do not open a public issue for it.

Tell us the version (`varco --version`), the system, and how to make it happen; a small page that shows it helps the
most. You get an answer there, and credit in the notes of the version that fixes it, if you want it.

A problem in Servo itself, which happens in its own browser too, is best reported to
[Servo](https://github.com/servo/servo/security/policy). If you are not sure which it is, report it here.

Fixes go into the latest version only.

## What protects you, and what does not yet

Varco is young. It is fine for trying out and for reading the web; we do not recommend it yet for your bank or your
main accounts.

The experimental `native` backend renders trusted local documents inside the app. The Linux
`reader` build used in the development VM limits HTML and text to 2 MiB. It tokenizes HTML
and decodes images in separate children under the [Linux filter](crates/closed/src/linux.rs).
The browser validates blocks and pixel buffers and escapes text into a fixed template.
Networking, plain text handling, CSS filtering and rendering run in the browser process.

The reader can request eight images (3 MiB each) and two stylesheets (256 KiB each).
Each resource and redirect must match the final page's HTTPS origin. Resource bodies share
an 8 MiB budget after gzip decoding. Decoded images in a page share a 24 MiB budget.
The reader falls back to text when it detects a Content-Security-Policy header or meta tag.
It does not implement individual policy directives. Set `VARCO_TEXT_ONLY=1` to disable
automatic resource requests and site styling. The reader shows the destination of supported
GET forms and sends visible text fields in the URL on manual submission. Avoid sensitive data.

The optional `native::Browser::start_scripted` entry point executes inline JavaScript from
the synchronous resolver in the app process. This API requires trusted application code.
Loading a new document discards the old JavaScript context. Following a fragment link
within that document keeps its context alive. The reader enables the same capability
for built-in documents through `native::Browser::start_with_resources` with `script_local`
enabled. Asynchronous loader results never receive a script context.

The following applies to the default Servo build.

- **Pages run in closed processes, on Linux and Windows.** Each site of a tab has a process of its own. A bug in the
  engine that lets a page run code gives it that process, which can open none of your files, reach no network, start no
  program, and touch no other process: for all it needs it asks the browser. On Linux that is a filter on the calls to
  the kernel (seccomp), on Windows an AppContainer that no other process shares. [A test](crates/closed/tests/closed.rs)
  takes the place of such a page and tries to get out. **On macOS pages still run in the browser's own process.**
- **That does not close everything.** Such a page can still say to the browser what it likes, and the browser believes
  more of it than it should:
  - It could act as another site. It can ask for a page of a site where you are signed in and read it, and read what
    other sites keep in their local storage and databases. It does not get the cookies that are kept from scripts, or
    your files.
  - It could make the whole browser crash, or wait.
  - What draws the page on the screen, plays its videos and draws its WebGL is in the browser's process. A second bug,
    there, would be a way out of the first process.
- Rust rules out many memory errors, but not all of the engine is Rust: JavaScript runs in SpiderMonkey, Firefox's
  engine, which is C++.
- Videos and sounds are decoded in processes of their own. On Linux the pictures of most videos are decoded by
  `varco-video`, on the graphics card, and that one is closed in: before it reads the first byte of a video it gives up
  files, network and other programs, and keeps the video, the card and its way back to the browser. FFmpeg does the
  sounds, and all of it where `varco-video` cannot: that process has no sandbox. Ours is built with only the formats
  the web uses and without network access.
- There is no list of dangerous sites (no "Safe Browsing"), and downloads are not scanned.
- There are no automatic updates. Varco can tell you when there is a new version, if you say yes when it asks; or watch
  this repository's releases.
- The packages are not signed. Each release has a `SHA256SUMS` file to check them against.

What it does: certificates are checked against the authorities your system trusts, HSTS is respected, including the
preload list, and a site with HSTS and a bad certificate cannot be opened at all. Private windows keep cookies and
storage apart from the others, partly in a temporary folder that only you can read, and delete them when the last
private tab closes, in any window. If the browser crashes, that folder stays until you or your system empty it.

What you do in a private window is not written in the history, the list of downloads, the tabs of the next start or the
levels of the volume. **What stays is what you keep yourself**: the files you download, the pages you save, the
bookmarks you add and the settings you change there. Sites, your provider and whoever runs your network still see where you go.

Clearing the browsing history of all time leaves no site named in the profile but those of your bookmarks and
shortcuts, the open tabs, the permissions you gave, and the lists you clear apart: downloads, cookies and site data.

Reading view runs a small script of ours in the page, in the page's own process, and shows what comes back as plain
text and links to `http` and `https` addresses: a page can lie in it, as it can in itself, but gets nothing more by it.
It loads nothing. The ad blocker is a list of addresses and a style sheet, and the lists you add are addresses alone: none
of them runs code. It hides some ads, and is no protection against a page that means harm.
