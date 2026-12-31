//! The browser.
//!
//! - `shell.rs`: a window, its tabs and what they do; `strip.rs`, `toolbar.rs`, `panels.rs`,
//!   `start.rs`, `failure.rs`, `switcher.rs` draw its parts; `own.rs` its own pages, with
//!   `history.rs`, `bookmarks.rs` and `settings.rs`.
//! - `reading.rs`, `reading.js`: the reading view.
//! - `store.rs`: what is kept between runs; `address.rs`, `suggest.rs`: the address field;
//!   `bookmarks_file.rs`: bookmarks in and out of a file.
//! - `import.rs`: what other browsers have; `default.rs`: links of other programs; `update.rs`:
//!   newer versions.
//! - `brand.rs`: the name.
//!
//! `varco-view` displays the default Servo backend or an experimental native page.
//! With neither feature the picture stand-in lets us work on the window alone.

// A release build is a window and nothing else: no console behind it on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod address;
mod bookmarks;
mod bookmarks_file;
mod brand;
#[cfg(target_os = "linux")]
mod bus;
mod default;
mod failure;
mod extensions;
mod frame;
mod history;
mod import;
mod notes;
mod own;
mod panels;
mod reading;
mod settings;
mod shell;
mod single;
#[cfg(not(any(feature = "engine", feature = "native")))]
mod standin;
mod start;
mod store;
mod strip;
mod suggest;
mod switcher;
mod theme;
mod toolbar;
mod ui;
mod update;
mod volume;

use gpui_kit::*;
#[cfg(all(feature = "reader", not(feature = "engine"), target_os = "linux"))]
use varco_engine::reader;
use varco_ui::assets;

use crate::shell::Shell;
use crate::single::Request;
use crate::store::{Saved, Session, Store, store};

/// The least a window can be, wide and high.
const LEAST: (f32, f32) = (400.0, 300.0);
/// How it opens the first time, where the screen has the room.
const FIRST: (f32, f32) = (1280.0, 800.0);

fn main() {
    #[cfg(all(feature = "reader", not(feature = "engine"), target_os = "linux"))]
    reader::page_process();
    #[cfg(feature = "engine")]
    varco_engine::page_process();
    let mut urls = Vec::new();
    let mut private = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" => return println!("{} {}", brand::NAME, brand::VERSION),
            "--help" => return println!("{} [--private] [address…]\n\nVARCO_PROFILE sets the folder where its files are kept.", brand::ID),
            "--private" => private = true,
            // A file's name means something only in the folder one is in.
            typed => urls.push(match std::path::Path::new(typed).canonicalize() {
                Ok(path) => url::Url::from_file_path(path).map(|url| url.to_string()).unwrap_or_default(),
                Err(_) => typed.to_owned(),
            }),
        }
    }
    #[cfg(all(feature = "native", not(feature = "engine")))]
    if urls.is_empty() {
        urls.push(varco_engine::native::DEMO_URL.into());
    }
    let request = Request { urls, private };
    let dir = store::data_dir();
    let single::Start::First(lock) = single::start(&dir, &request) else { return };
    let Request { urls, private } = request;
    varco_ui::run(move |cx| {
        actions::bind(cx);
        Store::open(dir.clone(), cx);
        let choices = store(cx).read(cx).choices.clone();
        let style = store(cx).read(cx).ad_style.clone();
        varco_view::set_engine(cx, move |out| engine(out, choices, style));
        // Windows knows by it whose a notification is.
        cx.set_app_identity(brand::ID, brand::NAME);
        notes::listen(cx);
        varco_view::on_download(cx, |now, cx| store(cx).update(cx, |store, cx| store.progress(now, cx)));
        cx.on_action(|_: &actions::Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.on_app_quit(|cx| {
            store(cx).update(cx, |store, _| {
                store.save_windows_due();
                store.quitting = true;
            });
            async {}
        })
        .detach();
        let mut windows = if private { Vec::new() } else { store(cx).read(cx).load_windows() };
        if !store(cx).read(cx).settings.restore {
            let last = std::mem::take(&mut windows);
            store(cx).update(cx, |store, _| store.last = last);
        }
        if windows.is_empty() {
            windows.push(Session::default());
        }
        if let Some(last) = windows.last_mut() {
            add_tabs(last, &urls, cx);
        }
        for session in windows {
            open_window(private, session, cx);
        }
        cx.activate(true);
        listen(dir, lock, cx);
        update::start(cx);
        cx.background_executor().spawn(async { default::refresh() }).detach();
        store(cx).update(cx, |store, cx| {
            if !store.settings.import_offered {
                store.find_others(cx);
            }
        });
    });
}

fn add_tabs(session: &mut Session, urls: &[String], cx: &App) {
    for typed in urls {
        let url = address::resolve(typed, &store(cx).read(cx).settings.engine());
        session.tabs.push(Saved { url, title: String::new(), pinned: false });
        session.active = session.tabs.len() - 1;
    }
}

/// Opens what the browser is asked for when it is started again. `lock` says it is the one.
fn listen(dir: std::path::PathBuf, lock: Option<std::fs::File>, cx: &mut App) {
    let (tell, told) = async_channel::bounded(1);
    let watcher = single::watch(&dir, move || {
        let _ = tell.try_send(());
    });
    cx.spawn(async move |cx| {
        let _kept = (lock, watcher);
        while told.recv().await.is_ok() {
            for request in single::take(&dir) {
                cx.update(|cx| answer(request, cx));
            }
        }
        // Not watched: it is still the only one.
        std::future::pending::<()>().await
    })
    .detach();
}

fn answer(request: Request, cx: &mut App) {
    let front = store(cx).read(cx).front.clone().filter(|_| !request.private && !request.urls.is_empty());
    let opened = front.is_some_and(|(shell, window)| {
        window
            .update(cx, |_, window, cx| {
                let search = store(cx).read(cx).settings.engine();
                let opened = shell.update(cx, |shell, cx| {
                    for typed in &request.urls {
                        shell.open_tab(&address::resolve(typed, &search), 0, false, window, cx);
                    }
                });
                window.activate_window();
                opened.is_ok()
            })
            .unwrap_or(false)
    });
    if !opened {
        let mut session = Session::default();
        add_tabs(&mut session, &request.urls, cx);
        open_window(request.private, session, cx);
        cx.activate(true);
    }
}

#[cfg(not(any(feature = "engine", feature = "native")))]
fn engine(out: varco_view::Incomings, _: notes::Choices, _: extensions::AdStyle) -> std::io::Result<varco_view::Commands> {
    standin::start(out)
}

#[cfg(all(feature = "native", not(feature = "engine")))]
fn engine(out: varco_view::Incomings, _: notes::Choices, _: extensions::AdStyle) -> std::io::Result<varco_view::Commands> {
    #[cfg(all(feature = "reader", target_os = "linux"))]
    let browser = reader::start(out)?;
    #[cfg(not(all(feature = "reader", target_os = "linux")))]
    let browser = varco_engine::native::Browser::start(varco_engine::native::demo, out)?;
    Ok(Box::new(move |command| browser.send(command)))
}

/// Servo, with its cookies and sites' data in the browser's folder.
#[cfg(feature = "engine")]
fn engine(out: varco_view::Incomings, choices: notes::Choices, style: extensions::AdStyle) -> std::io::Result<varco_view::Commands> {
    let browser = std::rc::Rc::new(varco_engine::Browser::start(Some(store::data_dir().join("sites")), ffmpeg(), out)?);
    style.attach(&browser);
    let told = std::rc::Rc::downgrade(&browser);
    choices.tell(move |answers| {
        if let Some(browser) = told.upgrade() {
            browser.set_notify_choices(answers);
        }
    });
    Ok(Box::new(move |command| browser.send(command)))
}

/// The program that plays the pages' videos and sounds: ours, beside the browser, or the
/// system's.
#[cfg(feature = "engine")]
fn ffmpeg() -> Option<std::path::PathBuf> {
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(&name)));
    let path = std::env::var_os("PATH").unwrap_or_default();
    beside.into_iter().chain(std::env::split_paths(&path).filter(|dir| dir.is_absolute()).map(|dir| dir.join(&name))).find(|file| file.is_file())
}

pub fn open_window(private: bool, session: Session, cx: &mut App) {
    let (width, height) = session.size.unwrap_or_else(|| {
        let room = cx.primary_display().or_else(|| cx.displays().into_iter().next()).map(|display| display.visible_bounds().size);
        room.map_or(FIRST, |room| (FIRST.0.min(room.width.as_f32() - 32.0), FIRST.1.min(room.height.as_f32() - 76.0)))
    });
    let bounds = Bounds::centered(None, size(px(width.max(LEAST.0)), px(height.max(LEAST.1))), cx);
    let options = WindowOptions {
        window_bounds: Some(if session.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        window_min_size: Some(size(px(LEAST.0), px(LEAST.1))),
        titlebar: Some(TitlebarOptions {
            title: Some(brand::NAME.into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(15.0))),
        }),
        window_decorations: Some(varco_ui::titlebar::decorations()),
        app_id: Some(brand::ID.into()),
        icon: brand::icon(),
        app_owns_titlebar_drag: true,
        ..Default::default()
    };
    let framed = move |window: &mut Window, cx: &mut App| {
        let shell = cx.new(|cx| Shell::new(private, session, window, cx));
        cx.new(|_| frame::Frame { shell })
    };
    // The kit's own root draws a square edge on Linux: the window has one of its own there.
    let opened = if cfg!(target_os = "linux") { cx.open_window(options, framed).map(|_| ()) } else { gpui_kit::open_window(options, cx, framed).map(|_| ()) };
    if let Err(why) = opened {
        eprintln!("the window could not be opened: {why}");
    }
}
