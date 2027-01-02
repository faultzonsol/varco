# Servo's crates, with our changes

These are the published crates of [Servo](https://servo.org) 0.9.0 and of what it is built on. Some have changes of
ours that upstream does not have yet, listed below: in the code a change is marked `local patch`, and `git log -p`
shows it against the crate as published. Each crate keeps its own licence.

The crates not listed are here as published but for their `Cargo.toml`. They stand between the changed ones and the
engine, and all of them find each other by path: Cargo ignores the `[patch]` section of a dependency, so an app would
otherwise get the plain ones. This way it depends on `varco-engine` and patches nothing.

What each one changes, after one change that goes through many of them:

## Pages in processes of their own

Servo can run its pages in other processes (`multiprocess`), and closes them on Linux and macOS for x86 alone. Ours run
so on Linux and Windows, closed by `crates/closed`, and what a page did by itself it asks of the app's process, which
knows which site the process is for.

- **How one starts**: servo-constellation/sandboxing.rs, servo/servo.rs (`run_content_process`). Without waiting for it, with little of the app's environment, and closed before the first byte of a page. A page that ends takes down its tab alone (process_manager.rs, constellation.rs, event_loop.rs); the pages end with the app. A SharedWorker is of one process: two tabs of a site have one each.
- **Who a process is, and what it may ask of the network**: servo-net-traits/page_process.rs. A thread for each process stands between it and the network: a request says one of the process's own sites or nobody, a file of the computer is only for a page that is a file, cookies are those of its sites that scripts may see. servo-constellation/event_loop.rs and serviceworker.rs start it. A page in a sandbox is nobody's and its process has no sites: when it tells the app of a certificate that is not good or of a file (`is_its_own` in servo-script-traits/apart.rs), what counts is who last answered the page of that webview, as the app's own network noted it (`note` in servo-net/downloads.rs, `answered` and `was_answered`).
- **What the two say to each other** where upstream used memory they shared: servo-script-traits/apart.rs; servo-script/automation.rs, notifications.rs, date_picker.rs and engine/init.rs hold the two ends.
- **What an origin keeps**, its caches, its registered service workers and its locks, is with the app: servo-script/kept, asked for with servo-script-traits/kept.rs by dom/serviceworker and dom/weblock.
- **Videos and sounds** play in the app's process: servo-media-player/apart.rs is what a page says to its player and hears from it. The pictures go from the player to the screen, and the page has only their number (video.rs, servo-paint/video_images.rs, media_frame_renderer.rs in servo-script).
- **The system's fonts**: a page asks the font service for the file, and has only fonts that the service gave it (servo-fonts-traits/closed.rs and font_identifier.rs, servo-fonts/system_font_service.rs, and servo-base/generic_channel/shared_memory.rs for a file that can only be read).
- The parts of a form that a page reads back (`Response.formData()`) stay in memory (servo-script/fetch/mime_multipart.rs): upstream went through temporary files.

## ipc-channel 0.23.2

- Shared memory that is a file, only to be read (ipc.rs `from_file`, platform/unix).
- On Windows handles go from one process to another through the app's (platform/windows/broker.rs): upstream each process opened the other, which a closed one must not be able to. The size of shared memory is what it is, not what its sender says, and a set of receivers can end while a read of one of them has just ended (platform/windows/mod.rs).
- What a closed process sends is not to be trusted: what is no message, or names a channel that did not come with it, is let go of and the next one is waited for, where upstream panics or ends all the routes (ipc.rs, router.rs, platform/unix). On Linux memory is only taken from who can't make it shorter afterwards.
- Without its tests, benchmarks and programs.

## webrender 0.70.1

- A gradient with more stops than one vertex-texture row holds is sampled down to fit (src/pattern/gradient.rs, `fit_stops`): it panicked the render backend.
- The deprecated std::{i32,u32,u64,u8,usize} module imports and std::f64::NAN-style constants replaced by the associated constants (u32::MAX, f64::NAN), so it builds without warnings.
- A `backdrop-filter` keeps in the page's tiles only the images painted before it, which it reads; those after it can be laid over the page (tile_cache/).
- The same for a `mix-blend-mode` right in the page, which Servo doesn't announce: it found nothing under it where a canvas or a scroller was (scene_building.rs).
- An image shown at less than half its size is first reduced by averaging its pixels, as Firefox does: a big logo in a small place came out jagged (image_reduce.rs).
- Text turned out of the screen's plane, as by `rotateY()`, is drawn whole (prim_store/text_run.rs).
- Each part of the screen that a frame changed is told, not one box around them all (renderer/composite.rs).
- After a frame that a newer one replaces before it is drawn, all of the newer one is drawn (renderer/mod.rs): what the first had changed stayed off the screen, a page white until something else moved.
- What is out of view costs nothing in a frame: a long page is kept in groups of at most 64 things, and a group outside the tiles is passed over whole (picture.rs, visibility.rs, frame_snap.rs). It went over all of the page, sixty times a second, for one dot that moved.
- Where something moves at the edge of what is in a tile, the tile and the rest of the page are not drawn again at each frame (tile_cache/mod.rs).

## servo-net 0.9.0

- The app can cancel HTTP and HTTPS subresources by current URL, initiating origin and resource type before the load, including after redirects (request_interceptor.rs). Top-level documents are left alone.

- With HTTP/2 response headers allowed up to 256 KiB (connector.rs): hyper's 16 KiB default reset the ~19 KiB of headers that some sites send.
- Sec-Fetch-Site "none" and Sec-Fetch-User for an address the user opened, Upgrade-Insecure-Requests on navigations, the language's base in Accept-Language, image/webp in Accept (http_loader.rs, fetch/methods.rs); and at `RUST_LOG=browser::net=debug` a line for each request with its status and its cookies' names, never their values, which its own lines no longer print either (cookie.rs, cookie_storage.rs). With `BROWSER_SITE_LOG=example.com` only that site's, no tokens.
- An SVG goes into its box with its `viewBox` and `preserveAspectRatio`, a small one drawn at once, and any at once for a canvas (image_cache.rs). While a large one that moves is being drawn the page keeps the last picture that is ready, and one is drawn at a time (image_cache.rs here and in servo-net-traits, context.rs in servo-layout): upstream drops each for the next before it is seen. The old picture goes once the page with the new one was sent to be painted (layout_impl.rs): a frame made in between had a hole.
- An SVG file has only the natural sizes it states (image_cache.rs here and in servo-net-traits, replaced.rs and display_list/mod.rs in servo-layout): upstream takes its `viewBox` for the ones missing, and an image that should fill its place came out at that size. In a grid too such an image is as wide as its place, and has no width for the tracks that ask it for one (taffy/layout.rs). On a canvas it is drawn as large as it is shown (htmlimageelement.rs, canvas_state.rs).
- Identical inline SVGs, that share one picture, keep it until the last of them is gone (image_cache.rs): the others vanished when one changed color.
- The protocol, status, type and sizes of a response, for the page's PerformanceResourceTiming (http_loader.rs, fetch/methods.rs).
- SameSite cookies stay with their site, and those Firefox refuses are not kept (cookie.rs, cookie_storage.rs, http_loader.rs): upstream sent them all.
- A file that comes twice at once reaches also who asked for it in the meantime (http_cache.rs), and so does one that who asked first turns down, for an integrity check: a page waited forever for its stylesheet, black.
- A GIF with no colors, or no pixels, is an empty image, not a broken one (image_cache.rs).
- A page's navigation whose answer is a file to keep becomes a download (downloads.rs, resource_thread.rs): the page stays, and what comes goes to a file. Upstream shows it, or nothing.
- A certificate with errors is let pass for one host and never for one with HSTS, and only by the app (connector.rs, resource_thread.rs, http_loader.rs, websocket_loader.rs, fetch/methods.rs): upstream takes it for every host, at the request of a page that knows a secret. A page whose own certificate is good gets nothing from such a host. HSTS sent over such a connection is not kept, and the preload list's whole suffixes ("dev") count (hsts.rs).
- When all cookies are deleted, and when the last private page closes, the connections and TLS sessions go too (resource_thread.rs): a session resumed is the same person for the site, and its certificate is not looked at again. The names and passwords given to servers are not written to the disk.
- A file of this computer is read for the app, and for a page that is a file itself, not for one of a site; on Windows never from another computer (fetch/methods.rs).
- Why a site could not be reached is a sentence for the person (reasons.rs).
- Who asks for a name and a password is the site that will get them, not the one that sent the browser there (http_loader.rs).

## servo-default-resources 0.9.0

- Its pages for what can't be shown say the sentence alone, and the one of a bad certificate has only "Go back" (resources/).

## servo-net-traits 0.9.0

- With those in what goes from one to the other (resource_fetch_timing.rs), and whether another site's page holds the one that asks for its cookies (lib.rs). The times of a page's own load stay for the page, also when others may not read them (resource_fetch_timing.rs).

## servo-media-audio 0.9.0

- With the DynamicsCompressorNode's engine (dynamics_compressor_node.rs), which it only had a name for, and what a BiquadFilterNode does to each frequency (biquad_filter_node.rs); an oscillator's highest partial, and one loudness for all its notes (periodic_wave.rs).

## servo-media-player 0.9.0

- With a player's set_media_source() (lib.rs): the frames a page's MediaSource holds (crates/media-source).
- A picture may be on the graphics card, or in another process (video.rs, crates/gpu).

## servo-layout 0.9.0

- When an image fails to load, its box shows the page's alternative text and follows changes to it (dom_traversal.rs). Only a broken image icon appeared before.

- Pages without list items or generated counter text skip a walk of the whole document when a script changes a box. As soon as a counter is read, it is computed from the root (traversal.rs, counters.rs, layout_impl.rs).

- Painting CSS `mask-image` (display_list/mask.rs and the "local patch" notes in display_list/mod.rs and style_ext.rs): icons drawn as background-color + mask came out as solid squares. Without the UA rule `svg > * { display: none }` (stylesheets/servo.css), which left everything under an <svg>'s children unstyled.
- Where a table cell whose contents a script changes keeps its `vertical-align` (formatting_contexts.rs).
- Text is painted half an em beyond the font's declared ascent and descent, so letters taller than that are not cut (display_list/mod.rs), and `text-overflow: ellipsis` ends a line too long with "…" (flow/inline/mod.rs, display_list, positioning_fragment.rs; stylo has the property on).
- Where the CSS changes how an inline SVG is painted, or a script an attribute of something in it, its copy is made again (traversal.rs, and dom/svg/svgsvgelement.rs and svgelement.rs in servo-script): upstream did so only for the attributes that are CSS too, so the ends of a line, the points of a polygon and the `transform` of a group stayed as they were.
- The background of an inline box broken over lines is laid out in the whole of it, not again on every line (display_list/background.rs, `InlineSlice`): the icon after a link was painted over its words.
- Against the standards: `-webkit-line-clamp` (flow/inline/mod.rs, `line_ellipsis`). A last line that fits, with nothing after it, has no "…" (positioning_fragment.rs, `is_needed`).
- `text-wrap: balance` (flow/inline/mod.rs, `balanced_inline_size`).
- A `<br>` with a `display` of its own is a line break (dom_traversal.rs).
- `overflow-wrap` and `word-break: break-word` (flow/inline/mod.rs).
- `aspect-ratio` with a height and an automatic width (flow/mod.rs, layout_box_base.rs).
- What a flex container gives an item is what its contents are laid out in (sizing.rs, `LazySize::given`).
- A row of flex items is as wide as they are (flexbox/layout.rs).
- Percentages in a table cell with a height (table/layout.rs).
- `subgrid` (taffy/subgrid.rs).
- The copies of inline SVGs asked for again when they are styled again (traversal.rs), their last picture shown meanwhile (context.rs).
- Masks of several layers, gradients in them, and every `clip-path` (display_list/mask.rs).
- `:has()` as the page changes (relative_selectors.rs).
- `contain` and query containers (style_ext.rs, layout_box_base.rs).
- Counters and the numbers of lists (counters.rs, counter_styles.rs).
- The HTML in an inline SVG's `<foreignObject>`, as the labels of diagrams (foreign_object.rs): it is laid out over the picture that resvg makes, which knows no HTML. It is over all of the drawing, also what comes after it, and not cut by the drawing's masks.
- Checkboxes and radio buttons that take a page's style (stylesheets/servo.css).
- getComputedStyle() of a `border-box` gives its border box (query.rs).
- The baseline of a text field and of a button is that of its text (fragment_tree/box_fragment.rs, flexbox/layout.rs, flow/mod.rs).
- The ring around what has the focus (display_list/mod.rs).
- Text painted with a gradient from top to bottom (display_list/mod.rs).
- `text-box-trim` (flow/mod.rs).
- The dots of lists, boxes and not letters of the page's font (lists.rs).
- What has a `mask-image` that is not there yet is not painted (display_list/mod.rs).
- The size of a text field and the font of every field (flow/mod.rs, stylesheets/servo.css).
- A dark page without a background of its own is dark (display_list/mod.rs).
- The "…" of a line follows the block's color (fragment_tree/fragment.rs).
- A canvas is laid over the page and not painted inside it, so that its frames don't paint again what is around it (display_list/mod.rs).
- What moves because something before it got shorter takes along what it adds to its scroller (layout_box_base.rs, traversal.rs).
- A gradient with an old prefix (`-webkit-linear-gradient(top, …)`) starts where it says instead of ending there (display_list/gradient.rs). Where a layer starts, and a point in a box's own space (query.rs), for the mouse events.
- Columns with `flex: 1` share the width that their own borders and paddings leave, as in Firefox and Chromium (flexbox/layout.rs). An `<svg>` hides what comes out of it (servo.css): round corners cut its drawing, and in a tight flex row it shrinks. One with a `viewBox` and a width in percent is 300px wide where its place is as wide as what it holds, not zero (formatting_contexts.rs).
- A flex container's baseline is its first item's, or that item's bottom edge when it has no text, as an icon in a button (flexbox/layout.rs).
- Buttons, fields, checkboxes and sliders are as big and in the colors of Firefox's, on a dark page too; one whose border and background the page leaves alone has a thin round border (stylesheets/servo.css, display_list/mod.rs), which goes when the page sets one of them, also to what it was (servo/restyle_damage.rs in stylo).
- The columns of a grid fill it when its `min-width: fit-content` is more than its `max-width` (taffy/). A link around a card is as big as the card for the scripts that ask, and `offsetWidth` counts all the lines (query.rs).
- The margin under a card in a link stays where the page has a float too (flow/inline/mod.rs).
- What only moves or fades (`transform`, `opacity`) does it in the display list that is already in WebRender, without another one (display_list/moves.rs).
- A layout that leaves every pixel as it was painted is not painted again, as at most ticks of a bar whose width is animated (display_list/picture.rs).
- Text in several columns: `column-count`, `column-width`, `column-fill`, `column-span`, `column-rule` and `break-inside` (flow/multicol.rs, fragment_tree/box_fragment.rs, display_list/mod.rs).
- A slider, a progress bar, a meter and a checkbox beside its text are as Firefox's, with the page's `accent-color` (stylesheets/servo.css, flow/inline/mod.rs).
- A box with `contain: layout` has no baseline (fragment_tree/box_fragment.rs).
- A `<select>` with a `size`, or `multiple`, is a list open in the page (stylesheets/servo.css).
- The title of a `<fieldset>` is on its border (flow/mod.rs, display_list/mod.rs).
- `line-clamp` counts the lines of the blocks inside too (flow/float.rs).
- A soft hyphen is seen only where the line breaks (flow/inline/).
- What a script reads and sets under a `zoom` is in the element's own pixels (query.rs).
- Text at `font-size: 0` has no underline (display_list/stacking_context.rs).
- An underline is a pixel or more below the letters, and only those that cross it cut it, as in Firefox (display_list/mod.rs; platform/freetype/font.rs in servo-fonts).
- `sub` and `super` move by a part of the font's size, not of the line's height (flow/inline/mod.rs).
- An inline box is as high as its letters, without the font's line gap (flow/inline/), and `<sup>` and `<sub>` keep the line's height (stylesheets/user-agent.css).
- `content-visibility: hidden`, and `hidden="until-found"` with it (dom_traversal.rs, style_ext.rs, stylesheets/user-agent.css; stylo has the property on).
- A line breaks before a box with a direction of its own, as a `<bdi>` or an inline `<li>` (flow/inline/line_breaker.rs).
- Around a part that is `nowrap` a line breaks where Firefox's does: after a space, or an image, it is the box that holds it that says so (flow/inline/mod.rs).
- What is in an inline box with `vertical-align: top`, `bottom` or `center` is aligned to that box (flow/inline/).
- A line is not as high as the big letters that begin the next one (flow/inline/mod.rs).
- Vertical text: a box whose lines go down the page in one whose lines go across it, and how they are painted (formatting_contexts.rs, display_list/mod.rs).
- An image or a field with its width in percents does not widen the narrowest a flex row can be (sizing.rs).
- A button with an `overflow` of its own stays on the line of its text (fragment_tree/).
- So does a `<select>`, and without its `appearance` it is as high as the page wants.
- A date field, a number's arrows and a textarea are as Firefox's (stylesheets/servo.css), and a box with `resize` has its handle (display_list/mod.rs).
- Whether something of an element may be seen, through all that scrolls and clips it: `query_is_near_view()` (query.rs).
- Where a click puts the caret, and Up and Down take it: over or under a small text beside a tall one the point is on that line (display_list/hit_test.rs, `collect`).
- What is under the mouse is looked for only in what reaches that point (display_list/hit_test.rs, `reach()` in fragment_tree/): it went over all of the page for each movement of the mouse, and for each frame of an animation.

## taffy 0.16.1

- The grids of servo-layout: a column is as narrow as the `min-width` of what is in it says (src/compute/grid/track_sizing.rs).

## servo-layout-api 0.9.0

- With one more question to the layout: where the characters of a text are (lib.rs), for Range.getClientRects().
- Which elements a `:has()` reaches.
- The size of a query container, and of a text field, and the color schemes a page supports. The two questions of the mouse events.
- Whether an element is in view, or nearly.

## servo-paint 0.9.0

- servo-paint and servo-paint-api 0.9.0 with the message that says what moved in a page, and where it is until the next display list.
- One frame asked from WebRender at a time: those it made while one was being drawn were all drawn too, and the wheel waited for them (painter.rs).
- Only what changed is painted, over the last picture, and the app reads only that (painter.rs, rendering_context.rs).
- Boxes, lines and images begin and end on the pixels of the screen, not on whole CSS pixels, also at 125% or 150% (painter.rs): a thin line was not drawn in some places and too thick in others.
- A hidden page gives back its graphics memory, 100 to 300 MB, when the app asks: `free_hidden_memory()` (painter.rs, paint.rs; webview.rs in servo).
- On Linux a video's picture that is on the graphics card is drawn from there (video_images.rs, painter.rs).
- A screenshot is also taken when the page's answer that it is ready comes before the word that nothing in it changed (painter.rs, `update_epoch`): one in about 400 never came, and a web platform test waited ten seconds for it.

## servo-paint-api 0.9.0

- Its half of the changes above.
- `overscroll-behavior` (display_list.rs, and stacking_context.rs in servo-layout): a scroll that finds a box at its end stays there when the page asks for it.
- The bars of what scrolls (scrollbars.rs), which Servo does not have: over the page, for a moment when a box is scrolled or the pointer comes upon it, with thumbs to drag, and `scrollbar-width` and `scrollbar-color`. Not with a pinch zoom, and `::-webkit-scrollbar` does nothing.

## servo-canvas 0.9.0

- In `auto` mode one Vello renderer serves complete frames of solid shapes. Upstream chose one backend for all canvases and made a device for each GPU canvas. Reads and mixed drawing use the CPU, as does a frame the card failed to draw (canvas_paint_thread.rs, vello_backend/accelerator.rs, vello_cpu_backend.rs).
- servo-canvas and servo-canvas-traits 0.9.0 that draw the text of a canvas at its weight, when its font is a variable one, and shadows, without which what had one was not drawn at all (canvas_data.rs, vello_cpu_backend.rs, canvas.rs). Whether a point is on a path's line (servo-canvas-traits, canvas.rs). Gradients around a point (peniko_conversions.rs).
- `filter` of a canvas: what is drawn is a picture of its own first, blurred, with its colors changed, or with a shadow (vello_cpu_backend.rs, canvas_data.rs, canvas.rs).
- A letter that vello cannot read, of a damaged font or of a kind it does not know, is left out: it ended the thread that draws every canvas (vello_cpu_backend.rs).

## servo-canvas-traits 0.9.0

- Solid shapes omit the default drawing state. Pixel replies up to 4 KiB travel in the message itself. Larger replies still use shared memory (canvas.rs).
- Its half of the changes above.

## servo-fonts 0.9.0

- It takes the `freetype-sys` that the rest of the program uses, from 0.20 to 0.23, and webrender asks for none of its own.
- Asks fontconfig for the equivalent of a family which is not installed (Arial, Helvetica: platform/freetype/font_list.rs).
- Of the machine's fonts it takes the TrueType and OpenType ones, by what fontconfig says they are and not by the file's name: Type 1, PCF and the like are passed over, as in Firefox (platform/freetype/font_list.rs).
- A shaped word can be cut between two characters (glyph.rs), and the Nimbus fonts have the ascent they are drawn with (platform/freetype/font.rs).
- Which fonts of `@font-face` rules came and which did not (font_context.rs).
- The font of a `@font-face` rule is fetched when some text needs it, not when it is declared (font_context.rs, font.rs; layout_impl.rs in servo-layout, dom/css/ in servo-script).
- On Linux a letter is as wide as its font says, and goes where it falls, also between two pixels (platform/freetype/font.rs).
- A line with no `line-height` is a whole number of pixels high, by Firefox's rule on each system (platform/freetype/font.rs, platform/windows/font.rs).
- Text at `font-size: 0` takes no room: FreeType has no size under one pixel (platform/freetype/).
- `size-adjust`, `ascent-override`, `descent-override` and `line-gap-override` of a `@font-face` rule (font.rs).
- `local()` in it is one font by its name, not any of a family (system_font_service.rs).
- The height of an "x", for `ex`, of a font that does not say it (platform/freetype/).
- On Linux a character that none of the usual families has is looked for in every font of the system, as on macOS (platform/freetype/font_list.rs).
- The shapes that commas and brackets have in vertical text (font.rs, shapers/).
- A private character (U+E000 and the like, of the fonts with icons) is looked for only in the families that the page names, as the standard says: not in the generic ones, which Firefox still does, nor in the other fonts of the system (font.rs). Where none has it, it is the first font's, whatever that draws.

## servo-script 0.9.0

- Canvas 2D sends compact solid draws in larger batches, keeps the old limit on images and fonts and passes `willReadFrequently` to the painter (dom/canvas/2d/).
- Changing counter-increment, counter-set or counter-reset triggers renumbering, so a later sibling’s generated text changes too (layout_dom/servo_dangerous_style_element.rs).

- Who may read a sheet depends on that sheet alone, not on what it imports (css/stylesheet_loader.rs).
- Where a page that starts or closes a MessagePort its global no longer tracks gets a warning (dom/globalscope/globalscope.rs, "local patch"): upstream panicked, and the page's script thread died with it. A page that goes is garbage collected at once (event_loop/script_thread.rs), and disentangles the ports it held from their partners in other pages, which otherwise kept sending into the void with a warning each (globalscope.rs). An inline SVG's copy for resvg takes the page's CSS: var() values, the color for currentColor, the blend mode, made again when <html> or <body> change theme (svg/svgsvgelement.rs, element/element.rs), and the fill, stroke and the like that CSS rules give its elements. A file it can't show (a PDF, a document) is handed to the app's viewers rather than "Unknown content type" (dom/servoparser/mod.rs), and the player's bar seeks (resources/media-controls.js).
- What was wrong or missing: a worker's messages from its page have an empty origin, as the spec says (dom/workers/dedicatedworkerglobalscope.rs).
- `performance.timeOrigin` and performance.timing count from 1970, not from the machine's boot (dom/performance/).
- A mouse event's offsetX and, inside an iframe, screenX are right, movementX is there, and click is a PointerEvent; a pointermove lists the moves it stands for (getCoalescedEvents), and a move never takes the place of one from before a button or a key, which made a click on a busy page a selection, and pointer events have detail 0 (dom/event/mouseevent.rs, document/document_event_handler.rs); an IntersectionObserver in an iframe of another site sees its elements (dom/intersectionobserver/); SVG elements and text can be measured, and SVG text takes the page's font (dom/svg/, event_loop/svg_font.rs); navigator.webdriver is true in the tabs an agent drives, which the app names (automation.rs). Two interfaces it lacked: DynamicsCompressorNode (dom/audio/) and screen.orientation (dom/window/screenorientation.rs; a monitor can't be locked, so lock() answers NotSupportedError).
- The mouse and the focus reach the fields inside a shadow tree, a video's own sliders and web components included (dom/event/event.rs).
- Range.getClientRects() and getBoundingClientRect() give the places of the text and elements in the range (dom/range/range.rs); upstream gave the boxes of the rest of the document. navigator.appVersion as the standard wants it (dom/navigator/navigatorinfo.rs).
- Element.checkVisibility() (dom/element/element.rs): without it the menus and search boxes of some sites never closed.
- A reload keeps the Referer the page was opened with, as the HTML standard has it (dom/window/location.rs); upstream sent the page's own address.
- MediaSource, SourceBuffer and SourceBufferList (dom/media/), which the players of most video sites need: URL.createObjectURL() and srcObject take one, and the element's ready state follows what is buffered (dom/html/embedded_content/htmlmediaelement.rs). Its `waiting` event, which upstream sent only to an element in error. A video's new picture is painted without laying out the page again.
- An inline SVG's copy has what it refers to elsewhere in the page or in another file (dom/svg/external_documents.rs), its gradients', clips' and symbols' CSS, and is drawn in the frame that asked for it (dom/window/window.rs).
- The text of an SVG finds its characters in every file of its font, not only in the first (event_loop/svg_font.rs).
- An SVG image is drawn on a canvas (htmlimageelement.rs).
- A canvas says its font with the weight, 500 too, and a text of more pieces keeps its end when it has a shadow (dom/canvas/2d/canvas_state.rs).
- `:has()` when elements come and go (dom/node/node.rs).
- `@container` (dom/document/container_queries.rs) and its CSSOM.
- The numbers of `<ol>` and `<li>` (dom/element/element.rs), @counter-style's CSSOM.
- A placeholder is not shown as selected (text_input.rs).
- `document.all` (dom/html/htmlallcollection.rs).
- CSSScopeRule (dom/css/cssscoperule.rs).
- `element.animate()` (dom/animations/, dom/document/animation_manager.rs).
- `<animate>`, `<set>`, `<animateTransform>` and `<animateMotion>` in an inline SVG, with `beginElement()`, `pauseAnimations()` and the like (dom/svg/svganimationelement.rs, svgsvgelement.rs; smil.rs in servo-net-traits writes the drawing as it is at a time). Their clock goes on also while nothing in the page moves. Not yet: what a click or a key starts (`begin="click"`), their events, and SVG files in an `<img>`, which stay as they start. Scripts and `getComputedStyle()` see the values before.
- `navigator.clipboard.read()` and `write()` (dom/clipboard/): text only, the one kind the app gives and takes; an item without text is refused. `select.showPicker()`, and `document.caretPositionFromPoint()` (dom/document/caretposition.rs), and `document.designMode`.
- `ReadableStream.from()` (dom/stream/iterablesource.rs).
- Scrolls that take their time (dom/window/scrolling.rs): `scroll-behavior` and `behavior: "smooth"`, `scroll-snap-type` with `scroll-snap-align` and `scroll-snap-stop`, and `scrollend`, also of the page. Not yet: a page that changes under a scroll at rest is not taken back to its place, and a wheel moves in steps.
- The color schemes in `<meta name=color-scheme>` (htmlmetaelement.rs).
- The `viewBox` of a copied `<svg>` (svg/svgsvgelement.rs).
- `document.fonts` says which fonts came, and has `check()` (dom/css/fontfaceset.rs).
- `document.open()` leaves the clock of animations alone (dom/document/document.rs).
- A document that a script makes, with DOMParser or createHTMLDocument(), and a `<body>` that comes after the load are not told to the app as a page that loads (dom/document/document.rs, and `set_load_status` in servo's webview.rs): the tab seemed to load forever.
- Service workers and the Cache API, both kept on the disk with the site's other data (dom/serviceworker/, dom/fetch/; service_workers.rs in servo-net, which asks a page's worker before the network; constellation.rs). Upstream's workers never got a request. A manager for each origin starts its workers and stops the idle ones. A private page has none. Not there: workers that are modules, navigation preload, push, notifications from a worker, and `openWindow()`, `focus()` and `navigate()`.
- A canvas drawn before it is in the page (htmlcanvaselement.rs).
- Shared workers end with the engine (dom/workers/sharedworker.rs, engine/handle.rs).
- Mouse events have UI Events' layerX and layerY, and offsetX/offsetY are in the element's own space when it is scaled or rotated (dom/event/mouseevent.rs).
- A frame that comes after its page was left asks that page who holds it, instead of stopping its thread (dom/window/windowproxy.rs, dom/security/csp.rs).
- A new page's thread, not the constellation, takes the namespace installer's lock: a worker starting at that moment held it and the two waited for each other, every page with them (event_loop/script_thread.rs).
- A menu is as wide as its widest option (htmlselectelement.rs, htmloptionelement.rs, document.rs, window.rs); its arrow is of the color of the text, and goes away with `appearance: none` (stylo's servo/selector_parser.rs and style_adjuster.rs).
- A transparent video is premultiplied in a canvas too (htmlvideoelement.rs).
- A video file that ended plays again (htmlmediaelement.rs).
- A mouse event's screenX and screenY say where the page is on the screen, and times come in steps of 100 microseconds, the standard's (automation.rs, dom/performance/performance.rs).
- The events of a mouse say when it was used, enter and leave are sent at a document's edge too, and a page sees the pointer pass to its frame's element (dom/document/document_event_handler.rs).
- The console's text runs none of the page's code (dom/console.rs).
- A frame that comes after its page was left is parsed once the page is back (event_loop/script_thread.rs).
- An observer goes on hearing of a part just removed (dom/mutationobserver/), an XMLHttpRequest says how far it is every 50 ms and gives its headers in order (dom/xmlhttprequest/), an uncaught error has its name (dom/bindings/error.rs), a pen's tilts and angles follow from each other (dom/event/pointerevent.rs), and a resource's timing has what the network knows (dom/performance/).
- What a key does is as in every browser: a keypress has the character's codes, "input" comes before the key is over, "change" with Enter and from a textarea, Enter and space press a control when and as they should, the arrows go round a group of radio buttons, which is one stop for Tab, and text selected with the keyboard fires "select" (dom/document/document_event_handler.rs and focus.rs, dom/html/form_controls/, dom/event/keyboardevent.rs).
- In a frame of another site document.cookie has no SameSite cookies (dom/document/document.rs), nor do they go when it moves within its own site (navigation.rs, event_loop/script_thread.rs), and its request is an "iframe"'s.
- A FontFace gives what its rule left out its initial value (dom/css/fontface.rs).
- Sliders, progress bars and meters (dom/html/form_controls/).
- Lists that are always open (dom/html/form_controls/htmlselectelement.rs).
- Dates and times are typed a part at a time, and the app draws their calendar (date_picker.rs, dom/html/form_controls/input_type/datetime_widget.rs). It draws the panel of a colour field too, and the page hears of each colour (input_type/color_input_type.rs).
- Notifications: the app keeps the person's answers, asks for the ones it lacks and shows what a page sends, with its icon; the page hears what became of it. No push, and none in a private tab, a worker or a frame of another site (notifications.rs, dom/serviceworker/notification.rs, dom/permission/permissions.rs).
- Hours are counted up to 12, with AM and PM, where the language does (datetime_widget.rs).
- A shared worker's BroadcastChannels go on when the page that made it is gone (dom/globalscope/globalscope.rs, dom/workers/sharedworker.rs).
- A number has its arrows, and is stepped as a decimal (number_input_type.rs, htmlinputelement.rs), also again and again while one is held (the embedder says that it still is, `InputEvent::MouseHeld`: a button let go while it paints is heard first); a file field speaks as Firefox's (file_input_type.rs); the handle of a box with `resize` can be dragged (drag/resize_drag.rs).
- The full screen button of a video's own controls works (resources/media-controls.js): nothing listened to it.
- A wait that begins while a longer one ends has its turn, as in an AbortSignal.timeout() that starts another (event_loop/timers.rs).
- The sizes and the scroll of an element under a `zoom` (dom/element/element.rs).
- A page says it is loaded once it is the one in the tab: a script sent to it right then found none (dom/document/document.rs, event_loop/script_thread.rs).
- `insertRule()` in a sheet with `@font-feature-values` (dom/css/cssrule.rs).
- A rule that a script adds to one of two equal `<style>`s is not lost (dom/html/htmlstyleelement.rs).
- A page is told how long its input events took ("event" and "first-input", eventCounts, interactionCount: dom/performance/performanceeventtiming.rs), the times of its own load, also in performance.timing, and of the scripts of its workers (fetch/network_listener.rs); a canvas says whether a point is on a line, and a Path2D there follows the transformation (dom/canvas/2d/canvas_state.rs); the screen is a target of events (dom/window/screen.rs).
- Web Locks, `navigator.locks`: shared by the pages and workers of an origin, the private ones apart (dom/weblock/).
- A page's own sandbox (CSP) ends with it, and the window a sandboxed page opened keeps its sandbox whoever sends it elsewhere (automation.rs, navigation.rs, dom/servoparser/mod.rs). What `'self'` means in a Content-Security-Policy is the address the policy came with, also where the page is nobody's (`csp_self_origin` in policy_container.rs of servo-net-traits). A page that comes from no server (`data:`, `blob:`, `about:blank`) has the policy of the page that sent there, in a frame and in a window: upstream gave it none, but for a frame that starts as `about:blank` or `srcdoc` (`policy_of_who_navigates` in event_loop/script_thread.rs; every navigation by a page carries it in its `LoadData`). Where a frame goes is asked of the page that holds it (`frame-src`), redirects too, also when the frame moves itself or another window moves it: upstream asked only for what the page's own `<iframe>` starts (`holder_policy` in navigation.rs; each page tells the constellation its policy, `tell_policy` in dom/document/document.rs).
- A frame just added has its size (dom/window/window.rs); a sound parameter's defaultValue (dom/audio/audioparam.rs); the length of an SVG shape and the rotation of its letters (dom/svg/); Server-Timing, the cache, what blocks drawing and the paint times in the timeline (dom/performance/).
- IndexedDB's indexes answer, and a cursor on one follows its keys (dom/indexeddb/).
- A SharedWorker ends when the last page that has it goes away, and private pages have their own (dom/workers/sharedworker.rs).
- The SVG DOM (dom/svg/svgdata.rs, svgelements.rs): lengths, angles, numbers, transforms and their lists, `className.baseVal`, `href.baseVal`, `viewBox.baseVal`, and an interface for each element that is drawn, with the filters'. Every value reads and writes its attribute; nothing is animated by SMIL, so `animVal` is `baseVal`.
- What HTML reflects and Servo did not: the older attributes of tables, lists, images, frames and links; `decoding`, `loading`, `fetchPriority`, `x` and `y` of an image; `enterKeyHint`, `spellcheck`, `autocapitalize` and `autocorrect`; `link.sizes`, `output.htmlFor`, `document.linkColor` (dom/html/, `reflect_attributes!` in dom/macros.rs).
- A `<link>` for an icon or a prefetch that has no `href` when its `sizes` or `crossorigin` change no longer stops the page (dom/html/document_metadata/htmllinkelement.rs).
- `scheduler.postTask()` and `scheduler.yield()`, with TaskController and TaskSignal (dom/scheduler/).
- Going back in a page's own history takes it where it was scrolled to, and `history.scrollRestoration` says if it should (dom/window/history.rs).
- `locationbar` and the other bars, `external`, `originAgentCluster`; the ARIA attributes of ElementInternals; `PopStateEvent.hasUAVisualTransition`; `PermissionStatus.name`; `WebSocket.extensions`; `CSSImportRule.href`.
- `createConicGradient()`, `letterSpacing`, `wordSpacing`, `fontKerning`, `fontStretch`, `fontVariantCaps`, `textRendering`, `filter` and `isContextLost()` of a canvas (dom/canvas/2d/). Every small capital is a capital, smaller, as Servo draws them; a filter in the measure of a font (`em`) or that names one of the page (`url()`) is refused.
- `ariaLabelledByElements` and the other seven attributes that name elements, on elements and not yet on ElementInternals (dom/element/attr_elements.rs).
- `getPathData()` and `setPathData()` of a `<path>` (dom/svg/svgpathelement.rs), not `getPathSegmentAtLength()`.
- `requestVideoFrameCallback()` (htmlvideoelement.rs): `mediaTime` is where the video is when the page is told, not the frame's own time.
- An animation that nobody sees, out of view or in a hidden page, asks for no frames (dom/document/animation_manager.rs). Its events come when they should, scripts read the value of the moment, and in view again it is where it would have been. One that changes places is looked at five times a second, since it may come into view by itself. A GIF out of view waits too.
- A video's picture may be on the graphics card, and is brought back only for who reads it (dom/html/embedded_content/media_elements/media_frame_renderer.rs); navigator.mediaCapabilities says what the card decodes (dom/media/mediacapabilities.rs); a video's pictures are shown up to 60 a second, not 50 (event_loop/script_thread.rs).
- A frame out of the view of its page draws once a second, as in Firefox: its animations and requestAnimationFrame; timers and `visibilityState` do not change (dom/document/iframe_collection.rs, dom/window/window.rs; servo-constellation passes it to the frames inside).

## servo-script-bindings 0.9.0

- With the interfaces of the above (webidls/): navigator's webdriver and maxTouchPoints; MouseEvent's movementX/Y.
- Screen.availLeft/availTop; crossOriginIsolated (always false); SVG's getBBox, getCTM, getScreenCTM and text measures. `Atomics` defined in every global, the SharedArrayBuffer constructor still hidden (interface.rs).
- Element's checkVisibility, and the `download` of links.
- CSSContainerRule.
- CSSCounterStyleRule.
- CSSScopeRule.
- `document.all`, an object that counts as `undefined` (codegen.py, wrap.rs).
- A view on a `SharedArrayBuffer` is a TypeError, and not the end of the page's thread (codegen.py, buffer_source.rs).
- The rest of Animation, KeyframeEffect, `document.fonts`, Cache and CacheStorage.
- MouseEvent's layerX and layerY; and without the four webdriver functions that upstream puts on every page's window, for a WebDriver server the engine does not have.
- PerformanceResourceTiming's responseStatus and contentType.
- PerformanceEventTiming, EventCounts, isPointInStroke, BiquadFilterNode's getFrequencyResponse, and Screen as an EventTarget with onchange.
- LockManager and Lock.
- The interfaces of the SVG DOM, Scheduler, TaskController, TaskSignal, TaskPriorityChangeEvent, BarProp and External.
- PerformanceServerTiming, the rest of PerformanceResourceTiming and PerformanceEventTiming, getTotalLength, getPointAtLength and getRotationOfChar; toJSON() without what a preference hides (codegen.py).
- IDBIndex's get, getKey, getAll, getAllKeys and count, and what IDBRequest.source is.
- The media backend can ask whose page a player is for (automation.rs), so that a tab can be muted.
- A page that says why another did not come, or that it is a file, is told to the app as a page that loads (dom/servoparser/mod.rs).
- `<a download>` (dom/html/links/relations.rs): a file, by servo-net's downloads, which the page's Content-Security-Policy doesn't hold back, as in every browser.
- A window that a page opens and the page know of each other whatever process they are in: `closed`, `length` and `close()` of a window of another site, its name, one `opener` that is the `source` of its messages too, `opener = null` for the pages that come after, no opener for `noopener` ones, which are in no group with the page (dissimilaroriginwindow.rs, windowproxy.rs, constellation.rs in servo-constellation). Cross-Origin-Opener-Policy cuts them, also by what a redirect on the way says, and without the reports (`opener_policy` in navigation.rs, `set_opener_policy` in constellation.rs). No window opens while a page is told that it goes (`TERMINATION_NESTING` in dom/document/document.rs). A frame in a window of another origin is not found by its name (`is_familiar_with` in windowproxy.rs).
- A link, a form, `window.open` and `location` send a window or a frame that shows a page of another process elsewhere: upstream did nothing, or threw (`navigate_elsewhere` in navigation.rs, `handle_navigate_window` in constellation.rs in servo-constellation). Only within the windows that have to do with each other, only as far as the sandbox of the page that asks lets it (`may_navigate`), never for a `javascript:` address. A frame of another site sends the whole page to another site only once the person has done something in it, or with `allow-top-navigation` from the page, by Chrome's rules (`may_take_page_away`). The page that is there does not hear where it goes, so its `beforeunload` is not asked; and a frame beside the page's own, in a page of another process, is not found by its name.
- A page at the top of a window has nobody above it: an `http` one that an `https` page opened, or sent there from a frame, has its scripts and pictures (`InProgressLoad::new` in navigation.rs).
- The embedder is told whether a window has no opener, and that one opened with no address is ready; while it thinks about where a page goes, the last address counts (servo/webview_delegate.rs, dom/window/windowproxy.rs, constellation.rs in servo-constellation). A tab begins with an arrow, so that the hand over its first link is told too (servo/webview.rs).
- `htmlFor` of an `<output>` and the classes of a caption are lists, as their readers want (htmloutputelement.rs, dom/webvtt/vttcue.rs).
- A link in an `<svg>`, `xlink:href` too, is followed when a script clicks it or a person does, with the hand over it and its address shown (`as_maybe_activatable` and `link_href` in dom/element/element.rs, dom/html/links/relations.rs). In a drawing the mouse finds the element under it (dom/svg/hit_test.rs, `element_at` in svgsvgelement.rs): the shapes are read the first time it comes over the drawing, and again when the drawing has changed. The attributes `pointer-events` and `cursor` count as the CSS does (dom/svg/svgelement.rs).
- The text that waited for a web font is laid out again before the page hears that the font is here (dom/css/fontfaceset.rs): a page that measured it at once found the width of the system's font.
- A page that could not be loaded is told to the app too (dom/servoparser/mod.rs, automation.rs), with why, in a sentence for the person, and, if that was what is wrong, its certificate with the address that showed it, also after a redirect (http_loader.rs in servo-net, `SslValidation` in servo-net-traits); so is a file that the engine can't show. The page goes on only once the app has heard either (`tell_app_first` in servo-script-traits/apart.rs): the states of its load come by another way, and the app lost what came after the last of them.
- A page of a site does not go to a file of this computer, nor open a window with one (navigation.rs, document_event_handler.rs).
- A page opens a window only when the person has just clicked or pressed a key in it, but in a tab an agent drives (dom/window/windowproxy.rs).
- `MediaCapabilities` (webidls/MediaCapabilities.webidl).

## servo-constellation 0.9.0

- Where a page that is still to come leaves its place to the next address, to a step in the history, to Reload and to Stop, also when it is the first of its WebView or a step in the history itself (constellation.rs, "local patch"): upstream ignored them all, and a site that never answers held the tab. A page's own next navigation replaces only one of its own. The page on screen is not let go of while a far step in the history is on its way.
- That takes the messages of a page's BroadcastChannels by the origin the page has: upstream took the one of the address it was asked at, so none went out of a page reached by a redirect from another origin, nor of `about:blank` and `about:srcdoc` (constellation.rs).

- A private WebView's pages, and those it opens, keep what they store with the private threads that upstream already had but never used; so do they after a crash. Nor do they hear of the others' pages of the same site, or the others of them: BroadcastChannels and changes to the storage (constellation.rs, broadcastchannel.rs). What they kept is deleted also when one is open until the end. Every database is let go of before the folder it is in: on Windows an open one stays.

## servo-storage 0.9.0

- The temporary folder where private pages' IndexedDB goes is for its owner alone, and gone before the program ends; what is deleted does not stay in its index (client_storage.rs).
- Whose private threads write nothing in the folder of the others: upstream gave both the same one. And that delete all that is stored, for every site at once.
- (and what it is asked, servo-storage-traits) whose IndexedDB keeps the records of the indexes, from Servo's pull request #50391 ("Update index data in indexeddb backend", still open): upstream made the indexes and never put anything in them. Ours on top: a cursor reads the records of its step alone, by the keys of its index; and the indexes of a database already on disk are filled when a page next opens their store.

## servo-storage-traits 0.9.0

- Its half of the changes above.

## surfman 0.14.0

- Whose WGL extension loader (src/wgl/context.rs) creates its throwaway window hidden: upstream's was visible, a black window flashing on screen each time the browser started. Its WGL device also opens on drivers without WGL_NV_DX_interop (src/wgl/device.rs, "local patch"): only WebGL needs it, and the engine keeps WebGL off on Windows.

## stylo 0.25.0

- With more of the media features every browser has (servo/media_features.rs): forced-colors, color-gamut, scripting, update, display-mode and the rest, with an ordinary desktop's values; Servo matched neither value of them. stylo_atoms 0.25.0 with their names (static_atoms.txt).
- For Servo too: `-webkit-box` is a flow-root (style_adjuster.rs).
- `@container`, its units and shorthand (stylesheets/, values/specified/length.rs).
- `appearance: none` takes a checkbox's own drawing and size away (style_resolver.rs, style_adjuster.rs); the dots of lists (servo/selector_parser.rs).
- The system's colors are dark only where the page or the element says it supports it (device/servo.rs); the animations that scripts start (servo/animation.rs, matching.rs).
- A stylesheet that comes while something fades in no longer stops it halfway, and an animation added to the list of an element that already has one starts (same files).
- Whether two styles differ only in place and opacity (properties.mako.rs).
- The system's colors for form controls are Firefox's (device/servo.rs).
- `break-inside`, `column-fill` and `column-rule`, for the columns (properties/).
- The parts of sliders, progress bars, meters and number fields, and `accent-color` (servo/selector_parser.rs, style_adjuster.rs).
- `1lh` where the line has its normal height (device/servo.rs, font_metrics.rs).
- `content-visibility` (properties/longhands.toml), `resize`, and `-moz-padding-start` and `-end`, by which some style libraries place the text of a select.
- `::-moz-color-swatch`, by which pages size the color in its field (servo/selector_parser.rs).
- An animation nobody ticked for a while goes over all the iterations it missed at once, and says when its next event is and how far what it changes reaches (servo/animation.rs).

## stylo_atoms 0.25.0

- Its half of the changes above.

## stylo_derive 0.25.0

- Whose ToCss names the error type of an empty function's `Ok(())` (to_css.rs, "local patch"): GPUI turns on log's `kv_unstable_serde`, whose serde_fmt adds a `From<_> for fmt::Error`, and stylo stopped compiling on the ambiguity.

# GPUI's drawing, for the browser's window

`gpui-pre-wgpu` 0.3.8, a snapshot of [Zed](https://zed.dev)'s `gpui_wgpu` under the Apache licence, with a change marked
`local patch`. Here a `[patch]` is what it takes: GPUI is not ours to point elsewhere, and nothing of the engine needs it.
An app that shows pages with `varco-view` works without; with the same `[patch]` and the feature `card`, it has it too.

- An image can be a texture that another part of the app draws into with OpenGL, on the same card (src/shared.rs, new, and where the atlas asks it for an image's texture): on Linux a page that moves is shown from there, and does not pass through memory.
