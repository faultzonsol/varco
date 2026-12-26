# Contributing

Bug reports and pull requests are welcome.

## A page looks wrong or does not work

Open an issue with the address, what you see, what another browser shows (a screenshot of both is best), the version
(`varco --version`), and your system. If you can cut the page down to a few lines that still go wrong, that is most of
the fix.

Try it in [Servo's own browser](https://servo.org/download/) too, if you can. If it goes wrong there, the bug is
Servo's: fixing it there helps everyone, and we take it from there.

Security problems do not go in an issue: see [SECURITY.md](SECURITY.md).

## Code

[README.md](README.md#build) says how to build. You rarely need to build Servo:

- The window without the engine, with pictures in place of pages, builds in minutes:
  `cargo run -p varco-window --no-default-features`.
- Its tests: `cargo test -p varco-view -p varco-window --no-default-features`.
- The page tests need the engine: `cargo test -p varco-engine --test local_page -- --ignored`.

A few rules:

- A change to one of Servo's crates in `vendor` is marked `local patch` in the code and gets a line in
  [vendor/README.md](vendor/README.md). If it is of use to Servo as well, please send it there too.
- Fixes for a page come with a small page in the tests that goes wrong without them.
- No code that makes the browser pass for another one, or that gets around a site's checks for bots.
- Comments and names are in plain English. They say why, not what.

What you send is under the repository's license, [MPL-2.0](LICENSE), or for a crate in `vendor`, that crate's.
