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

- **Pages are not in a sandbox.** They run in the browser's own process, like in most Servo builds. A bug in the engine
  that lets a page run code would let it do what you can do on your computer. Chrome, Firefox, and Safari have a sandbox
  to stop that.
- Rust rules out many memory errors, but not all of the engine is Rust: JavaScript runs in SpiderMonkey, Firefox's
  engine, which is C++.
- Videos and sounds are decoded in processes of their own. On Linux the pictures of most videos are decoded by
  `varco-video`, on the graphics card, and that one is closed in: before it reads the first byte of a video it gives up
  files, network and other programs, and keeps the video, the card and its way back to the browser. FFmpeg does the
  sounds, and all of it where `varco-video` cannot: that process has no sandbox. Ours is built with only the formats
  the web uses and without network access.
- There is no list of dangerous sites (no "Safe Browsing"), and downloads are not scanned.
- There are no automatic updates: watch this repository's releases.
- The packages are not signed. Each release has a `SHA256SUMS` file to check them against.

What it does: certificates are checked against the authorities your system trusts, HSTS is respected, including the
preload list, and a site with HSTS and a bad certificate cannot be opened at all. Private windows keep cookies and
storage apart from the others, partly in a temporary folder that only you can read, and delete them when the last one
closes. If the browser crashes, that folder stays until you or your system empty it.
