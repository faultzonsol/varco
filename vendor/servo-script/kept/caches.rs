/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the pages keep with the Cache API. It is in the browser's folder, one file for each
//! response. Of private pages, and of a browser without a folder, it stays in this process until
//! it ends.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use bytes::Bytes;
use http::header::HeaderMap;
use net_traits::CustomResponseHead;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use script_traits::kept::{AskCaches, Body, Item, Keeper, Key, Query};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::GenericSharedMemory;
use servo_url::ServoUrl;
use uuid::Uuid;

use super::{folder, name_of};

/// How much an origin can keep.
const QUOTA_IN_BYTES: usize = 256 * 1024 * 1024;

/// The body of a response.
#[derive(Clone)]
enum Stored {
    Here(Bytes),
    /// In the file of the item, after its description.
    OnDisk(usize),
}

#[derive(Clone)]
struct CachedItem {
    key: Key,
    head: CustomResponseHead,
    body: Option<Stored>,
    file: Option<PathBuf>,
}

/// The description of an item, as it is on the disk: one line, before the body.
#[derive(Deserialize, Serialize)]
struct KeptItem {
    url: ServoUrl,
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    request_headers: HeaderMap,
    head: CustomResponseHead,
    has_body: bool,
}

/// A cache, with the folder it is in.
#[derive(Default)]
struct CacheContents {
    items: Vec<CachedItem>,
    folder: Option<PathBuf>,
}

type CachedItems = Arc<Mutex<CacheContents>>;

/// <https://w3c.github.io/ServiceWorker/#dfn-name-to-cache-map>
type NameToCacheMap = Vec<(String, CachedItems)>;

impl CachedItem {
    fn size(&self) -> usize {
        match &self.body {
            Some(Stored::Here(body)) => body.len(),
            Some(Stored::OnDisk(size)) => *size,
            None => 0,
        }
    }

    /// Nothing when the file is gone.
    fn read(&self) -> Option<Bytes> {
        match self.body.as_ref()? {
            Stored::Here(body) => Some(body.clone()),
            Stored::OnDisk(size) => {
                let mut bytes = Bytes::from(std::fs::read(self.file.as_ref()?).ok()?);
                let start = bytes.len().checked_sub(*size)?;
                Some(bytes.split_off(start))
            },
        }
    }

    /// As the pages get it.
    fn to_send(&self) -> Item {
        let body = match (&self.body, self.read()) {
            (None, _) => Body::None,
            (Some(_), Some(body)) => Body::Whole(GenericSharedMemory::from_bytes(&body)),
            (Some(_), None) => Body::Lost,
        };
        Item {
            key: self.key.clone(),
            head: self.head.clone(),
            body,
        }
    }

    fn is_for(&self, query: Option<&Query>) -> bool {
        query.is_none_or(|query| query.matches(&self.key, &self.head))
    }

    /// Puts the item in the folder of its cache. It stays here if that fails.
    fn write(&mut self, folder: &Path) {
        let kept = KeptItem {
            url: self.key.url.clone(),
            request_headers: self.key.headers.clone(),
            head: self.head.clone(),
            has_body: self.body.is_some(),
        };
        let file = folder.join(new_name());
        let half = file.with_extension("new");
        let written = File::create(&half).and_then(|mut writer| {
            writer.write_all(&serde_json::to_vec(&kept)?)?;
            writer.write_all(b"\n")?;
            if let Some(Stored::Here(body)) = &self.body {
                writer.write_all(body)?;
            }
            drop(writer);
            std::fs::rename(&half, &file)
        });
        if let Err(error) = written {
            warn!("A response was not saved: {error}");
            let _ = std::fs::remove_file(half);
            return;
        }
        self.body = self.body.as_ref().map(|_| Stored::OnDisk(self.size()));
        self.file = Some(file);
    }

    fn from_file(file: PathBuf) -> Option<Self> {
        let mut reader = BufReader::new(File::open(&file).ok()?);
        let whole = reader.get_ref().metadata().ok()?.len() as usize;
        let mut line = vec![];
        reader.read_until(b'\n', &mut line).ok()?;
        let kept: KeptItem = serde_json::from_slice(&line).ok()?;
        Some(CachedItem {
            key: Key {
                url: kept.url,
                headers: kept.request_headers,
            },
            head: kept.head,
            body: kept.has_body.then(|| Stored::OnDisk(whole - line.len())),
            file: Some(file),
        })
    }
}

impl CacheContents {
    /// Whether there were any.
    fn remove(&mut self, which: impl Fn(&CachedItem) -> bool) -> bool {
        let count = self.items.len();
        self.items.retain(|item| {
            let goes = which(item);
            if goes && let Some(file) = &item.file {
                let _ = std::fs::remove_file(file);
            }
            !goes
        });
        self.items.len() < count
    }

    /// The cache has no name any more. A page that has it open goes on with it.
    fn leave_the_disk(&mut self, is_open: bool) {
        let Some(folder) = self.folder.take() else {
            return;
        };
        if is_open {
            for item in &mut self.items {
                item.body = item.read().map(Stored::Here);
                item.file = None;
            }
        }
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// Files and folders are read back in the order of their names.
fn new_name() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:020}-{}", now.as_micros(), Uuid::new_v4())
}

fn in_order(folder: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_none())
        .collect();
    paths.sort();
    paths
}

fn folder_of(keeper: &Keeper) -> Option<PathBuf> {
    (!keeper.0).then(|| Some(folder("caches")?.join(name_of(&keeper.1))))?
}

/// The file with the name of a cache, next to its items.
const NAME: &str = "name.txt";

fn read_caches(keeper: &Keeper) -> NameToCacheMap {
    folder_of(keeper)
        .into_iter()
        .flat_map(|folder| in_order(&folder))
        .filter_map(|folder| {
            let name = std::fs::read_to_string(folder.join(NAME)).ok()?;
            let items = in_order(&folder)
                .into_iter()
                .filter_map(CachedItem::from_file)
                .collect();
            Some((
                name,
                Arc::new(Mutex::new(CacheContents {
                    items,
                    folder: Some(folder),
                })),
            ))
        })
        .collect()
}

fn new_cache(keeper: &Keeper, name: &str) -> CachedItems {
    let folder = folder_of(keeper).map(|folder| folder.join(new_name()));
    let folder = folder.filter(|folder| {
        std::fs::create_dir_all(folder)
            .and_then(|_| std::fs::write(folder.join(NAME), name))
            .is_ok()
    });
    Arc::new(Mutex::new(CacheContents {
        items: vec![],
        folder,
    }))
}

static CACHES: LazyLock<Mutex<FxHashMap<Keeper, NameToCacheMap>>> =
    LazyLock::new(Default::default);

/// Deletes what every origin keeps, on private pages or on the others.
pub fn forget_caches(private: bool) {
    CACHES.lock().retain(|(of_private, _), caches| {
        if *of_private == private {
            for (_, items) in caches {
                items.lock().leave_the_disk(false);
                items.lock().items.clear();
            }
        }
        *of_private != private
    });
    if !private && let Some(folder) = folder("caches") {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// The caches that a process of pages has open: they outlive their names, a page can go on with
/// one that was deleted.
#[derive(Default)]
pub(super) struct Open {
    last: u64,
    all: FxHashMap<u64, (Keeper, CachedItems)>,
}

impl Open {
    fn get(&self, keeper: &Keeper, number: u64) -> Option<CachedItems> {
        let (its, items) = self.all.get(&number)?;
        (its == keeper).then(|| items.clone())
    }

    pub(super) fn answer(&mut self, keeper: &Keeper, ask: AskCaches) {
        // (Held only while something is looked up: another's answer waits for it.)
        let mut all = CACHES.lock();
        let caches = all
            .entry(keeper.clone())
            .or_insert_with_key(read_caches);
        match ask {
            AskCaches::Names(to) => {
                let _ = to.send(caches.iter().map(|(name, _)| name.clone()).collect());
            },
            AskCaches::Open(name, to) => {
                let known = caches.iter().find(|(known, _)| *known == name);
                let items = match known {
                    Some((_, items)) => items.clone(),
                    None => {
                        let items = new_cache(keeper, &name);
                        caches.push((name, items.clone()));
                        items
                    },
                };
                self.last += 1;
                self.all.insert(self.last, (keeper.clone(), items));
                let _ = to.send(self.last);
            },
            AskCaches::Delete(name, to) => {
                let index = caches.iter().position(|(known, _)| *known == name);
                if let Some(index) = index {
                    let (_, items) = caches.remove(index);
                    let is_open = Arc::strong_count(&items) > 1;
                    items.lock().leave_the_disk(is_open);
                }
                let _ = to.send(index.is_some());
            },
            AskCaches::Find(only, query, to) => {
                let item = caches
                    .iter()
                    .filter(|(name, _)| only.as_ref().is_none_or(|only| only == name))
                    .find_map(|(_, items)| {
                        let items = items.lock();
                        items.items.iter().find(|item| item.is_for(Some(&query))).cloned()
                    });
                drop(all);
                let _ = to.send(item.map(|item| item.to_send()));
            },
            AskCaches::Items(number, query, most, to) => {
                drop(all);
                let items: Vec<_> = self.get(keeper, number).map_or(vec![], |items| {
                    let items = items.lock();
                    let wanted = items.items.iter().filter(|item| item.is_for(query.as_ref()));
                    wanted.take(most).cloned().collect()
                });
                for item in items {
                    if to.send(Some(item.to_send())).is_err() {
                        return;
                    }
                }
                let _ = to.send(None);
            },
            AskCaches::Keys(number, query, to) => {
                drop(all);
                let keys = self.get(keeper, number).map_or(vec![], |items| {
                    let items = items.lock();
                    let wanted = items.items.iter().filter(|item| item.is_for(query.as_ref()));
                    wanted.map(|item| item.key.clone()).collect()
                });
                let _ = to.send(keys);
            },
            AskCaches::Put(number, item, to) => {
                let used = caches
                    .iter()
                    .map(|(_, items)| items.lock().items.iter().map(CachedItem::size).sum::<usize>())
                    .sum();
                drop(all);
                let is_saved = self
                    .get(keeper, number)
                    .is_some_and(|items| save(&items, item, used));
                let _ = to.send(is_saved);
            },
            AskCaches::Remove(number, query, to) => {
                drop(all);
                let is_removed = self
                    .get(keeper, number)
                    .is_some_and(|items| items.lock().remove(|item| item.is_for(Some(&query))));
                let _ = to.send(is_removed);
            },
            AskCaches::Close(number) => {
                self.all.remove(&number);
            },
        }
    }
}

/// <https://w3c.github.io/ServiceWorker/#batch-cache-operations-algorithm>, "put". `false` when
/// the origin, which has `used` already, would have too much.
fn save(items: &CachedItems, item: Item, used: usize) -> bool {
    let mut item = CachedItem {
        key: item.key,
        head: item.head,
        body: match item.body {
            Body::Whole(body) => Some(Stored::Here(body.to_vec().into())),
            Body::None | Body::Lost => None,
        },
        file: None,
    };
    if used + item.size() > QUOTA_IN_BYTES {
        return false;
    }
    let query = Query {
        is_get: true,
        key: item.key.clone(),
        ignore_search: false,
        ignore_vary: false,
    };
    let mut items = items.lock();
    items.remove(|known| known.is_for(Some(&query)));
    if let Some(folder) = &items.folder {
        item.write(folder);
    }
    items.items.push(item);
    true
}
