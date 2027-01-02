/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: a process that runs pages, as the app's own process knows it. What the pages of
//! a process say of themselves is not to be believed once one has taken it over: whose pages it
//! has is what the app started it for, and where the app's network has brought it since.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use log::warn;
use servo_base::generic_channel;
use servo_base::id::WebViewId;
use servo_url::{Host, ImmutableOrigin, ServoUrl};

use crate::blob_url_store::UrlWithBlobClaim;
use crate::filemanager_thread::FileManagerThreadMsg;
use crate::pub_domains::{reg_suffix, registered_domain_name};
use crate::request::{Origin, RequestBuilder, RequestMode};
use crate::{CookieSource, CoreResourceMsg, ResourceThreads};

#[derive(Debug)]
pub struct PageProcess {
    number: u64,
    /// Everybody's, when the pages are threads of the app's process.
    is_app: bool,
    is_private: bool,
    /// Its pages are nobody's: they are in a sandbox without their origin.
    is_nobodys: bool,
    sites: Mutex<HashSet<Host>>,
    webviews: Mutex<HashSet<WebViewId>>,
    has_files: bool,
    /// The webviews whose page it was given, not a frame alone, and what the network last
    /// answered there. Only of a process that is nobody's, which has no sites to be known by.
    answers: Mutex<HashMap<WebViewId, Option<Answer>>>,
}

/// An answer of the network, as the app's process saw it come.
#[derive(Debug)]
struct Answer {
    /// Who gave it.
    from: ServoUrl,
    /// The certificate that was not good, when that is why there is no page.
    certificate: Option<Vec<u8>>,
}

/// The processes that are nobody's, for the network to tell of its answers.
static NOBODYS: Mutex<Vec<Weak<PageProcess>>> = Mutex::new(Vec::new());

fn without_fragment(url: &ServoUrl) -> ServoUrl {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

/// The app's network answers the page that the process with this number has in `webview`: with
/// what is at `from`, or with the certificate that is not good there.
pub fn answered(number: u64, webview: WebViewId, from: &ServoUrl, certificate: Option<&[u8]>) {
    let process = {
        let nobodys = NOBODYS.lock().unwrap_or_else(PoisonError::into_inner);
        nobodys.iter().filter_map(Weak::upgrade).find(|process| process.number == number)
    };
    let Some(process) = process else {
        return;
    };
    let mut answers = process.answers.lock().unwrap_or_else(PoisonError::into_inner);
    // (The webview is the one that the page said.)
    if let Some(last) = answers.get_mut(&webview) {
        *last = Some(Answer {
            from: without_fragment(from),
            certificate: certificate.map(<[u8]>::to_vec),
        });
    }
}

impl PageProcess {
    /// One that is to be started for a page at `url`.
    pub fn new(url: &ServoUrl, is_private: bool, is_nobodys: bool) -> Arc<Self> {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let process = Self {
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            is_app: false,
            is_private,
            is_nobodys,
            sites: Default::default(),
            webviews: Default::default(),
            has_files: url.scheme() == "file" && !is_nobodys,
            answers: Default::default(),
        };
        process.visits(url);
        let process = Arc::new(process);
        if is_nobodys {
            let mut nobodys = NOBODYS.lock().unwrap_or_else(PoisonError::into_inner);
            nobodys.retain(|process| process.strong_count() > 0);
            nobodys.push(Arc::downgrade(&process));
        }
        process
    }

    /// The app's own.
    pub fn app() -> Arc<Self> {
        Arc::new(Self {
            number: 0,
            is_app: true,
            is_private: false,
            is_nobodys: false,
            sites: Default::default(),
            webviews: Default::default(),
            has_files: true,
            answers: Default::default(),
        })
    }

    /// 0 is the app's own.
    pub fn number(&self) -> u64 {
        self.number
    }

    /// A page from `url` came to it.
    pub fn visits(&self, url: &ServoUrl) {
        if !self.is_nobodys && let Some(site) = registered_domain_name(url) {
            let mut sites = self.sites.lock().unwrap_or_else(PoisonError::into_inner);
            sites.insert(site);
        }
    }

    /// The app gives it a page, or a frame, of `webview`. Whether it is the first one.
    pub fn enters(&self, webview: WebViewId) -> bool {
        let mut webviews = self.webviews.lock().unwrap_or_else(PoisonError::into_inner);
        webviews.insert(webview)
    }

    /// The app gives it the page of `webview`, not a frame in it.
    pub fn leads(&self, webview: WebViewId) {
        if self.is_nobodys {
            let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
            answers.entry(webview).or_default();
        }
    }

    /// Whether it has, or had, a page or a frame of `webview`.
    pub fn is_in(&self, webview: WebViewId) -> bool {
        let webviews = self.webviews.lock().unwrap_or_else(PoisonError::into_inner);
        self.is_app || webviews.contains(&webview)
    }

    /// Whether it may have pages of `origin`.
    pub fn has(&self, origin: &ImmutableOrigin) -> bool {
        if self.is_app {
            return true;
        }
        let ImmutableOrigin::Tuple(_, host, _) = origin else {
            return false;
        };
        let site = match host {
            Host::Domain(domain) => Host::Domain(reg_suffix(domain).to_owned()),
            address => address.clone(),
        };
        let sites = self.sites.lock().unwrap_or_else(PoisonError::into_inner);
        sites.contains(&site)
    }

    /// Whether the network's last answer to its page in `webview` came from `url`, with this
    /// certificate that is not good or with something to show. It gives the process nothing of
    /// the site's: only the app hears of it.
    pub fn was_answered(&self, webview: WebViewId, url: &ServoUrl, certificate: Option<&[u8]>) -> bool {
        let answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        answers.get(&webview).and_then(Option::as_ref).is_some_and(|answer| {
            answer.from == without_fragment(url) && answer.certificate.as_deref() == certificate
        })
    }

    /// Whether what `origin` keeps on private pages (`true`) or on the others is its pages'.
    pub fn keeps(&self, is_private: bool, origin: &ImmutableOrigin) -> bool {
        origin.is_tuple() && (self.is_app || self.is_private == is_private) && self.has(origin)
    }

    /// Whether its pages may read the person's files: those that are files themselves.
    pub fn has_files(&self) -> bool {
        self.has_files
    }
}

/// The network and the files, for a process of pages: what it asks goes to `threads` when its
/// pages can have asked it.
pub fn threads_for(process: Arc<PageProcess>, threads: &ResourceThreads) -> ResourceThreads {
    let (to, asked) = generic_channel::channel().expect("a channel for a page process");
    let core_thread = threads.core_thread.clone();
    std::thread::Builder::new()
        .name(format!("Gate{}", process.number()))
        .spawn(move || {
            while let Ok(message) = asked.recv() {
                if let Some(message) = process.let_through(message) {
                    let _ = core_thread.send(message);
                }
            }
        })
        .expect("a thread for a page process");
    ResourceThreads::new(to)
}

impl PageProcess {
    /// Nobody's things are known to who made them alone.
    fn may_say(&self, origin: &ImmutableOrigin) -> bool {
        !origin.is_tuple() || self.has(origin)
    }

    fn let_through(&self, message: CoreResourceMsg) -> Option<CoreResourceMsg> {
        use CoreResourceMsg::*;
        let has = |url: &ServoUrl| self.has(&url.origin());
        let is_fine = match &message {
            Fetch(..) | FetchRedirect(..) => true,
            // What is given to a page by a number that nobody else knows.
            Cancel(..) |
            GetHistoryState(..) |
            SetHistoryState(..) |
            RemoveHistoryStates(..) |
            RemoveCookieListener(..) |
            TotalSizeOfInFlightKeepAliveRecords(..) => true,
            // What a page's script does with cookies: those for the network alone are not its.
            SetCookieForUrl(url, _, CookieSource::NonHTTP, _) |
            SetCookiesForUrl(url, _, CookieSource::NonHTTP) |
            SetCookieForUrlAsync(_, url, _, CookieSource::NonHTTP) |
            GetCookieStringForUrl(url, _, CookieSource::NonHTTP, _) |
            GetCookiesForUrl(url, _, CookieSource::NonHTTP) |
            GetCookieDataForUrlAsync(_, url, _) |
            GetAllCookieDataForUrlAsync(_, url, _) |
            NewCookieListener(_, _, url) => has(url),
            NetworkMediator(_, origin) => self.has(origin),
            ToFileManager(message) => match message {
                FileManagerThreadMsg::SelectFiles(_, request, _) => self.may_say(&request.origin),
                FileManagerThreadMsg::ReadFile(_, _, origin) |
                FileManagerThreadMsg::PromoteMemory(_, _, _, origin) |
                FileManagerThreadMsg::AddSlicedURLEntry(_, _, _, origin) |
                FileManagerThreadMsg::DecRef(_, origin, _) |
                FileManagerThreadMsg::ActivateBlobURL(_, _, origin) |
                FileManagerThreadMsg::RevokeBlobURL(_, origin, _) => self.may_say(origin),
                FileManagerThreadMsg::GetTokenForFile(..) |
                FileManagerThreadMsg::RevokeTokenForFile(..) => true,
            },
            // The app's own.
            _ => false,
        };
        if !is_fine {
            warn!("A page asked for what is not its own: {message:?}");
            return None;
        }
        Some(match message {
            Fetch(request, channels) => Fetch(self.fetches(request), channels),
            FetchRedirect(request, response, to) => {
                let request = self.fetches(request);
                // The page that asked for it comes from where it is sent on to.
                if request.mode == RequestMode::Navigate && let Some(Ok(url)) = &response.location_url {
                    self.visits(url);
                }
                FetchRedirect(request, response, to)
            },
            message => message,
        })
    }

    /// The request as its pages can have made it.
    fn fetches(&self, mut request: RequestBuilder) -> RequestBuilder {
        // Whatever it says itself.
        request.page_process = Some(self.number);
        let url = request.url.url();
        if url.scheme() == "file" && !self.has_files {
            warn!("A page asked for {url}");
            // Nothing is there: who asked hears that it failed.
            let nothing = ServoUrl::parse("about:nothing").expect("an address");
            request.url = UrlWithBlobClaim::from_url_without_having_claimed_blob(nothing);
        }
        if request.mode == RequestMode::Navigate {
            // (Who sends the person there may be of any origin.)
            self.visits(&url);
        } else if let Origin::Origin(origin) = &request.origin &&
            !self.may_say(origin)
        {
            warn!("A page asked for {url} as {origin:?}");
            request.origin = Origin::Origin(ImmutableOrigin::new_opaque());
        }
        request
    }
}
