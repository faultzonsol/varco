# Built-in extensions and local filter lists

## Volume Booster

The default browser build processes decoded audio and video in Rust, including MediaSource
playback. It uses the same controls for existing players and players created later in the tab.
It needs FFmpeg and makes no network requests. The offline preview and HTTPS reader have no
media playback. This control does not adjust the system volume or implement Web Audio.

- Select the speaker at the right of the address, shown while a page plays sound, or right-click the tab and
  choose **Volume…**. Drag the slider, scroll over it in steps of 5%, or use **−** and
  **+** for 1% steps. Presets select 0%, 100%, 200% or 400%. Double-click the percentage to reset.
- **100%** preserves the player’s volume. The normal limit is 600%. **Extreme mode** unlocks
  1000% for this tab on the current site. Start low. Amplification can sound distorted even
  with soft limiting on peaks. Muting the player or tab still silences it.
- Changing sites resets the level to 100% and turns off Extreme mode. For HTTP and HTTPS the
  browser remembers the last manual level by origin (scheme, hostname and port) in the profile’s
  `settings.json`. Use **Apply last** to recall it or enable **Auto-apply on this site** for
  future visits. Automatic changes never exceed 600%.
- **Sync site tabs** copies the current level to other loaded tabs of the same origin in this
  window. Each tab keeps its own limit. Private windows neither read nor write saved levels.
- **Settings → Extensions → Clear saved levels** removes all stored levels and automatic
  choices. Clearing browsing history also removes them. Disabling the extension restores normal
  volume and keeps the saved levels for later.

## What AdBlock does

Varco enables its [built-in rules](src/adblock.txt) by default. In **Settings → Extensions** each switch
changes filtering for subsequent requests in all windows, including private ones. Reload an open page to
apply the change to its contents. AdBlock also supplies a [user stylesheet](src/adblock.css) to hide a
small set of familiar ad slots.

The [static network filtering in uBlock Origin](https://github.com/gorhill/uBlock/blob/master/src/js/static-net-filtering.js)
is the reference for blocking, exceptions, resource types and first-party versus third-party matches.
Varco compiles the enabled lists together with [adblock-rust](https://github.com/brave/adblock-rust).
It checks each HTTP(S) subresource and redirect target with the initiating origin where available.
Top-level navigation stays available. A list can contain a rule like `||ads.example^$script,third-party`
and an exception like `@@||ads.example/needed.js$script,domain=news.example`. An `$important` block overrides
ordinary exceptions. New local lists start off. An enabled local exception can override a built-in rule.

This is a subset of [static filter syntax](https://github.com/gorhill/uBlock/wiki/Static-filter-syntax).
There are no automatic subscriptions, scriptlets, dynamic firewall, URL rewriting or resource replacements.
The bundled starter list is maintained here. It does not contain uBlock Origin's subscriptions. Ads delivered
inside the site's own media stream can still play. Local lists cannot inject CSS or run code. Their cosmetic
rules are ignored. Chrome and Firefox add-on packages cannot be installed.

## Install a local list

Varco reads declarative network filter lists from the profile's `extensions` folder. This format has no
scripts, remote updates or access to page contents. The browser stores each choice by folder name.

Choose **Open folder** in Settings → Extensions. Create a subfolder named `my-list` and save a
`manifest.json` in it with these contents.

```json
{
  "manifest_version": 1,
  "name": "My list",
  "permissions": ["networkFilter"],
  "filters": "rules.txt"
}
```

Save the rules as UTF-8 in `extensions/my-list/rules.txt`. A simple example follows.

```text
||ads.example.com^
```

Choose **Reload lists** and enable the list. To remove it, disable it, delete its folder and reload the lists.
Only install lists from sources you trust. A filter may stop a site from working.

The folder ID and the filename before `.txt` must each have 1–64 lowercase ASCII letters or digits.
After the first character, hyphens and underscores are also allowed. The ID `adblock` belongs to the built-in
list. Use ordinary directories and files. Paths to other folders, symbolic links and extra manifest fields are rejected.

The loader considers the first 32 candidate folders in ID order. A manifest can be up to 16 KiB, a list up
to 8 MiB and the local lists together up to 16 MiB. Names must have 1–80 characters after trimming.
Unreadable files, invalid manifests, empty lists and lists over the limits are skipped.

## Test

```sh
cargo test --locked -p varco-extensions
cargo build --locked --release -p varco-browser
xvfb-run -a -s "-screen 0 1920x1080x24" python3 crates/extensions/tests/browser.py target/release/varco
```

The Linux browser test starts a temporary server on loopback. It checks which requests actually arrived,
which scripts ran and whether the ad slot was hidden, using separate temporary profiles.
