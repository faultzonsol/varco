//! A web page as a GPUI view, for the window of any GPUI app.
//!
//! The app says once how the engine starts, then makes a [`PageView`] for each page and
//! puts it in its layout as any other view:
//!
//! ```no_run
//! # use gpui_kit::*;
//! # fn engine(_: varco_view::Incomings) -> std::io::Result<varco_view::Commands> { unimplemented!() }
//! # struct App { page: Entity<varco_view::PageView> }
//! # fn example(window: &mut Window, cx: &mut Context<App>) {
//! varco_view::set_engine(cx, engine);
//! let page = cx.new(|cx| varco_view::PageView::new("https://servo.org", window, cx));
//! cx.subscribe(&page, |_, page, event, cx| match event {
//!     varco_view::PageEvent::Changed => println!("{:?}", page.read(cx).title()),
//!     _ => {}
//! })
//! .detach();
//! # }
//! ```
//!
//! The view draws the page, gives it the pointer, the keys and the text of input methods,
//! and draws what a page asks the app to draw: the menu of a `<select>`, the calendar and
//! the colours of a field, `alert`, `confirm` and `prompt`, a server's sign-in, the menu of
//! the right button. What needs the app's own say comes out as a [`PageEvent`]: a new tab, a
//! download, a permission, a certificate that is not good.
//!
//! Its colours are those of `gpui_kit::component::Theme`, so it looks like the app it is in.

mod calendar;
mod color;
mod dialog;
mod host;
mod menu;
mod page;
mod view;

pub use host::{on_download, send, set_engine, Commands, DownloadProgress, Incomings};
pub use view::{name_end, Failure, PageEvent, PageView};
pub use varco_api as api;
