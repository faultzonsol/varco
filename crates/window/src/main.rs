//! The browser.
//!
//! - `shell.rs`: a window, its tabs and what they do; `strip.rs`, `toolbar.rs`, `panels.rs`,
//!   `start.rs`, `own.rs`, `failure.rs` draw its parts.
//! - `store.rs`: what is kept between runs; `address.rs`, `suggest.rs`: the address field.
//! - `brand.rs`: the name.
//!
//! The page itself is `varco-view`'s, the engine `varco-engine`'s. Without the `engine`
//! feature a stand-in (`standin.rs`) takes its place, to work on the window without building
//! Servo.

// A release build is a window and nothing else: no console behind it on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod address;
mod assets;
mod brand;
mod failure;
mod own;
mod panels;
mod shell;
#[cfg(not(feature = "engine"))]
mod standin;
mod start;
mod store;
mod strip;
mod suggest;
mod theme;
mod toolbar;
mod ui;

use gpui_kit::*;

use crate::shell::Shell;
use crate::store::{Saved, Session, Store, store};

fn main() {
    let mut urls = Vec::new();
    let mut private = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" => return println!("{} {}", brand::NAME, brand::VERSION),
            "--help" => return println!("{} [--private] [address…]\n\nVARCO_PROFILE: the folder of its files, in place of the usual one.", brand::ID),
            "--private" => private = true,
            address => urls.push(address.to_owned()),
        }
    }
    application().with_assets(assets::Assets).run(move |cx| {
        init(cx);
        assets::register_fonts(cx);
        actions::bind(cx);
        Store::open(store::data_dir(), cx);
        varco_view::set_engine(cx, engine);
        varco_view::on_download(cx, |now, cx| store(cx).update(cx, |store, cx| store.progress(now, cx)));
        cx.on_action(|_: &actions::Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let mut session = if !private && store(cx).read(cx).settings.restore { store(cx).read(cx).load_session() } else { Session::default() };
        for typed in &urls {
            let file = std::path::Path::new(typed);
            let url = match file.canonicalize() {
                Ok(path) => url::Url::from_file_path(path).map(|url| url.to_string()).unwrap_or_default(),
                Err(_) => address::resolve(typed, &store(cx).read(cx).settings.search),
            };
            session.tabs.push(Saved { url, title: String::new(), pinned: false });
            session.active = session.tabs.len() - 1;
        }
        open_window(private, session, cx);
        cx.activate(true);
    });
}

#[cfg(not(feature = "engine"))]
use standin::start as engine;

/// Servo, with its cookies and sites' data in the browser's folder.
#[cfg(feature = "engine")]
fn engine(out: varco_view::Incomings) -> std::io::Result<varco_view::Commands> {
    let browser = varco_engine::Browser::start(Some(store::data_dir().join("sites")), ffmpeg(), out)?;
    Ok(Box::new(move |command| browser.send(command)))
}

/// The program that plays the pages' videos and sounds: ours, beside the browser, or the
/// system's.
#[cfg(feature = "engine")]
fn ffmpeg() -> Option<std::path::PathBuf> {
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(&name)));
    let path = std::env::var_os("PATH").unwrap_or_default();
    beside.into_iter().chain(std::env::split_paths(&path).map(|dir| dir.join(&name))).find(|file| file.is_file())
}

pub fn open_window(private: bool, session: Session, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1360.0), px(880.0)), cx))),
        window_min_size: Some(size(px(520.0), px(360.0))),
        titlebar: Some(TitlebarOptions {
            title: Some(brand::NAME.into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(14.0))),
        }),
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some(brand::ID.into()),
        icon: assets::icon(),
        app_owns_titlebar_drag: true,
        ..Default::default()
    };
    if let Err(why) = gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| Shell::new(private, session, window, cx))) {
        eprintln!("the window did not open: {why}");
    }
}
