/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what the origins keep, in the app's process: it answers the pages, whose own have
//! no files (`script_traits::kept`). Nothing here runs on a page's thread or with its objects.

mod caches;
mod locks;

use std::path::PathBuf;
use std::sync::Arc;

pub use caches::forget_caches;
use net_traits::page_process::PageProcess;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use script_traits::apart::{self, Answers, ToPages};
use script_traits::kept::{Ask, Keeper};
use servo_config::opts;
use servo_url::{ImmutableOrigin, ServoUrl};

/// From now on the pages are answered: for the app's process.
pub fn answer_pages() {
    apart::answer_with(|process| {
        Box::new(ForProcess {
            caches: Default::default(),
            process,
        })
    });
}

/// What there is for one process of pages.
struct ForProcess {
    process: Arc<PageProcess>,
    caches: caches::Open,
}

impl Answers for ForProcess {
    fn answer(&mut self, ask: Ask) {
        // Of another's things nothing is said: the one who asks is not answered.
        let whose = |keeper: &Keeper| {
            let is_its = self.process.keeps(keeper.0, &keeper.1);
            if !is_its {
                warn!("A page asked for what is not its origin's");
            }
            is_its
        };
        match ask {
            Ask::Caches(keeper, ask) if whose(&keeper) => self.caches.answer(&keeper, ask),
            Ask::Locks(keeper, ask) if whose(&keeper) => {
                locks::answer(self.process.number(), keeper, ask)
            },
            Ask::LocksGone(client) => locks::client_gone(self.process.number(), client),
            Ask::ReadWorkers(keeper, to) if whose(&keeper) => {
                let file = file_of_workers(&keeper).and_then(|file| std::fs::read(file).ok());
                let _ = to.send(file);
            },
            Ask::KeepWorkers(keeper, kept) if whose(&keeper) => keep_workers(&keeper, kept),
            _ => {},
        }
    }
}

impl Drop for ForProcess {
    fn drop(&mut self) {
        locks::process_gone(self.process.number());
    }
}

/// A folder of the browser's, when it has one.
fn folder(name: &str) -> Option<PathBuf> {
    let options = opts::get();
    if options.temporary_storage {
        return None;
    }
    Some(options.config_dir.as_ref()?.join(name))
}

/// The name of an origin's file or folder.
fn name_of(origin: &ImmutableOrigin) -> String {
    utf8_percent_encode(&origin.ascii_serialization(), NON_ALPHANUMERIC).to_string()
}

/// Private pages have no service workers.
fn file_of_workers((is_private, origin): &Keeper) -> Option<PathBuf> {
    if *is_private {
        return None;
    }
    Some(folder("service_workers")?.join(name_of(origin)))
}

fn keep_workers(keeper: &Keeper, kept: Option<Vec<u8>>) {
    let Some(file) = file_of_workers(keeper) else {
        return;
    };
    let Some(kept) = kept else {
        let _ = std::fs::remove_file(file);
        return;
    };
    // Written next to it first: a file cut in half would lose them all.
    let half = file.with_extension("new");
    let written = file
        .parent()
        .ok_or(std::io::ErrorKind::NotFound.into())
        .and_then(std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&half, kept))
        .and_then(|_| std::fs::rename(&half, &file));
    if let Err(error) = written {
        warn!("The service workers were not saved: {error}");
    }
}

/// The origins that have service workers.
pub(crate) fn origins_with_workers() -> Vec<ImmutableOrigin> {
    let Some(files) = folder("service_workers").and_then(|folder| std::fs::read_dir(folder).ok())
    else {
        return vec![];
    };
    files
        .filter_map(|file| {
            let name = file.ok()?.file_name();
            // (One with a dot was being written.)
            let name = name.to_str().filter(|name| !name.contains('.'))?;
            let origin = percent_decode_str(name).decode_utf8().ok()?;
            let origin = ServoUrl::parse(&origin).ok()?.origin();
            origin.is_tuple().then_some(origin)
        })
        .collect()
}

/// Deletes the service workers of every origin.
pub fn forget_service_workers() {
    if let Some(folder) = folder("service_workers") {
        let _ = std::fs::remove_dir_all(folder);
    }
    apart::tell_pages(ToPages::ForgetServiceWorkers);
}
