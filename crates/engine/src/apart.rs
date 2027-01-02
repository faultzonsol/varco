//! The pages run in processes of their own, one for each site of a tab: a page that breaks the
//! engine takes down its own process, and what it can do there is what the process can.
//! They are the app's own program, started again with an argument that [`page_process`] knows.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether this program can run pages when it is started for them.
static READY: AtomicBool = AtomicBool::new(false);

/// **The first line of `main`**, before the app reads its arguments, opens a window or starts a
/// thread: when the engine has started this program to run a page, this runs it and does not
/// return. [`Browser::start`](crate::Browser::start) is an error without it.
pub fn page_process() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == servo::CONTENT_PROCESS) {
        if let Some(token) = args.next().and_then(|token| token.into_string().ok()) {
            run(token);
        }
        varco_closed::end();
    }
    READY.store(true, Ordering::Relaxed);
}

/// The program to start for the pages, for one that can't call [`page_process`] first: a test,
/// or a library in an app that is not of Rust. It is one whose `main` is that call.
pub fn page_program(program: PathBuf) {
    READY.store(program.is_file(), Ordering::Relaxed);
    servo::set_content_program(program);
}

pub(crate) fn is_ready() -> bool {
    READY.load(Ordering::Relaxed)
}

fn run(token: String) {
    varco_closed::let_go();
    // Its name in the lists of processes, which would be "exe".
    #[cfg(target_os = "linux")]
    if let Some(name) = std::env::current_exe().ok().as_ref().and_then(|app| app.file_name()) {
        let _ = std::fs::write("/proc/self/comm", format!("{} page", name.display()));
    }
    crate::engine::style_prefs();
    crate::distant::install();
    servo::run_content_process(token);
}

#[cfg(test)]
mod tests {
    use net_traits::page_process::{PageProcess, answered, threads_for};
    use net_traits::response::ResponseInit;
    use net_traits::request::{Origin, Referrer, RequestBuilder, RequestMode};
    use net_traits::{CookieSource, CoreResourceMsg, FetchChannels, ResourceThreads, blob_url_store::UrlWithBlobClaim};
    use script_traits::apart::{Failure, NotificationRequest, ToApp, Unshown, is_its_own};
    use servo_base::generic_channel::{GenericCallback, GenericReceiver, channel};
    use servo_base::id::{TEST_BROWSING_CONTEXT_ID, TEST_PAINTER_ID, WebViewId};
    use servo_url::ServoUrl;

    fn url(url: &str) -> ServoUrl {
        ServoUrl::parse(url).unwrap()
    }

    /// The network as a page's process has it, and what comes to the real one.
    fn network(at: &str, sandboxed: bool) -> (ResourceThreads, GenericReceiver<CoreResourceMsg>) {
        let (to, heard) = channel().unwrap();
        let process = PageProcess::new(&url(at), false, sandboxed);
        (threads_for(process, &ResourceThreads::new(to)), heard)
    }

    /// A page of `origin` asks for `at`: the address and the origin that come to the network.
    fn asked(
        (page, heard): &(ResourceThreads, GenericReceiver<CoreResourceMsg>),
        at: &str,
        origin: &str,
        mode: RequestMode,
    ) -> (String, bool) {
        let at = UrlWithBlobClaim::from_url_without_having_claimed_blob(url(at));
        let request = RequestBuilder::new(None, at, Referrer::NoReferrer).origin(url(origin).origin()).mode(mode);
        page.core_thread.send(CoreResourceMsg::Fetch(request, FetchChannels::Prefetch)).unwrap();
        match heard.recv().unwrap() {
            CoreResourceMsg::Fetch(request, _) => {
                let as_itself = request.origin == Origin::Origin(url(origin).origin());
                (request.url.url().to_string(), as_itself)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_process_of_pages_asks_only_for_its_own() {
        let (own, other) = ("https://a.example.com/", "https://example.org/");
        let page = network(own, false);
        assert_eq!(asked(&page, "https://b.example.com/x", own, RequestMode::NoCors), ("https://b.example.com/x".into(), true));

        // The person's files, unless the page is one.
        assert_eq!(asked(&page, "file:///etc/passwd", own, RequestMode::NoCors).0, "about:nothing");
        assert_eq!(asked(&page, "file:///etc/passwd", own, RequestMode::Navigate).0, "about:nothing");
        let file = network("file:///home/me/page.html", false);
        assert_eq!(asked(&file, "file:///home/me/a.png", own, RequestMode::NoCors).0, "file:///home/me/a.png");

        // Cookies: another's, and those that no script sees. What is refused never comes; what comes next does.
        let cookies = |at, source| {
            let (to, _answer) = channel().unwrap();
            page.0.core_thread.send(CoreResourceMsg::GetCookiesForUrl(url(at), to, source)).unwrap();
            asked(&page, own, own, RequestMode::NoCors)
        };
        cookies(other, CookieSource::NonHTTP);
        cookies(own, CookieSource::HTTP);
        page.0.core_thread.send(CoreResourceMsg::ClearCache(None)).unwrap();
        asked(&page, own, own, RequestMode::NoCors);
        let (to, _answer) = channel().unwrap();
        page.0.core_thread.send(CoreResourceMsg::GetCookiesForUrl(url(own), to, CookieSource::NonHTTP)).unwrap();
        assert!(matches!(page.1.recv(), Ok(CoreResourceMsg::GetCookiesForUrl(..))));

        // As another site: only once it was sent there.
        assert!(!asked(&page, other, other, RequestMode::CorsMode).1);
        asked(&page, other, own, RequestMode::Navigate);
        assert!(asked(&page, other, other, RequestMode::CorsMode).1);

        // Or sent on from an address of its own.
        let (from, to) = ("https://a.example.com/go", "https://third.test/");
        let at = UrlWithBlobClaim::from_url_without_having_claimed_blob(url(from));
        let request = RequestBuilder::new(None, at, Referrer::NoReferrer).origin(url(own).origin()).mode(RequestMode::Navigate);
        let sent_on = ResponseInit {
            url: url(from),
            headers: Default::default(),
            status_code: 302,
            referrer: None,
            location_url: Some(Ok(url(to))),
        };
        assert!(!asked(&page, to, to, RequestMode::CorsMode).1);
        let answers = GenericCallback::new(|_| {}).unwrap();
        page.0.core_thread.send(CoreResourceMsg::FetchRedirect(request, sent_on, answers)).unwrap();
        page.1.recv().unwrap();
        assert!(asked(&page, to, to, RequestMode::CorsMode).1);

        // A page in a sandbox is nobody's.
        let nobodys = network(own, true);
        assert!(!asked(&nobodys, own, own, RequestMode::CorsMode).1);
    }

    #[test]
    fn a_process_of_pages_speaks_only_for_its_tabs() {
        let own = WebViewId::mock_for_testing(TEST_BROWSING_CONTEXT_ID);
        servo_base::id::PipelineNamespace::install(servo_base::id::PipelineNamespaceId(7));
        let other = WebViewId::new(TEST_PAINTER_ID);
        let page = PageProcess::new(&url("https://a.example.com/"), false, false);
        page.enters(own);

        let (here, there) = ("https://example.com/x.pdf".to_string(), "https://example.org/x.pdf".to_string());
        let unshown = |tab, url: &String| ToApp::Unshown(tab, Unshown { url: url.clone(), mime: "application/pdf".into() });
        assert!(is_its_own(&page, &unshown(own, &here)));
        assert!(!is_its_own(&page, &unshown(other, &here)));
        assert!(!is_its_own(&page, &unshown(own, &there)));
        assert!(!is_its_own(&page, &unshown(own, &"file:///etc/passwd".to_string())));

        let failed = |tab, url: &String, certificate| {
            ToApp::Failed(tab, Failure { url: url.clone(), reason: String::new(), certificate })
        };
        assert!(is_its_own(&page, &failed(own, &there, None)));
        assert!(!is_its_own(&page, &failed(other, &here, None)));
        assert!(is_its_own(&page, &failed(own, &here, Some(vec![]))));
        assert!(!is_its_own(&page, &failed(own, &there, Some(vec![1]))));

        assert!(is_its_own(&page, &ToApp::Arrived(own, "https://a.example.com".into(), true)));
        assert!(!is_its_own(&page, &ToApp::Arrived(other, "https://a.example.com".into(), true)));
        assert!(!is_its_own(&page, &ToApp::Arrived(own, "https://example.org".into(), true)));
        let withdraw = |webview| ToApp::Notification(NotificationRequest::Withdraw { webview, id: 1 });
        assert!(is_its_own(&page, &withdraw(own)) && !is_its_own(&page, &withdraw(other)));
    }

    #[test]
    fn a_process_in_a_sandbox_names_only_who_answered_it() {
        servo_base::id::PipelineNamespace::install(servo_base::id::PipelineNamespaceId(8));
        let [own, framed, other] = [(); 3].map(|()| WebViewId::new(TEST_PAINTER_ID));
        let (here, there) = ("https://example.com/x.pdf", "https://example.org/x.pdf");
        let page = PageProcess::new(&url(here), false, true);
        page.enters(own);
        page.leads(own);
        page.enters(framed);
        let unshown = |tab, url: &str| is_its_own(&page, &ToApp::Unshown(tab, Unshown { url: url.into(), mime: "application/pdf".into() }));
        let failed = |tab, url: &str, certificate: &[u8]| {
            let certificate = Some(certificate.to_vec());
            is_its_own(&page, &ToApp::Failed(tab, Failure { url: url.into(), reason: String::new(), certificate }))
        };
        // Before an answer, not even the site it was started for.
        assert!(!unshown(own, here) && !failed(own, here, &[1]) && !failed(own, here, &[]));

        let says = |tab, from: &str, certificate| answered(page.number(), tab, &url(from), certificate);
        says(own, here, None);
        assert!(unshown(own, here) && unshown(own, &format!("{here}#page=2")));
        assert!(!unshown(own, there) && !unshown(own, "https://example.com/other") && !unshown(other, here));
        // It had something to show: no certificate was in the way.
        assert!(!failed(own, here, &[1]) && !failed(own, here, &[]));

        says(own, there, Some(&[1, 2]));
        assert!(failed(own, there, &[1, 2]));
        assert!(!failed(own, there, &[1]) && !failed(own, there, &[]) && !failed(own, here, &[1, 2]) && !unshown(own, there));

        // Of a webview where it has a frame alone, and of one where it has nothing.
        for tab in [framed, other] {
            says(tab, here, None);
            assert!(!unshown(tab, here));
            says(tab, here, Some(&[1]));
            assert!(!failed(tab, here, &[1]));
        }

        // All this gives it nothing of those sites, nor the files of the person.
        assert!(!page.has(&url(here).origin()) && !page.has(&url(there).origin()));
        says(own, "file:///etc/passwd", None);
        assert!(!unshown(own, "file:///etc/passwd"));
        let arrived = ToApp::Arrived(own, "https://example.org".into(), true);
        assert!(!is_its_own(&page, &arrived));
    }

    #[test]
    fn the_network_hears_from_the_app_which_process_asks() {
        let (page, heard) = network("https://example.com/", true);
        let at = UrlWithBlobClaim::from_url_without_having_claimed_blob(url("https://example.com/"));
        let mut request = RequestBuilder::new(None, at, Referrer::NoReferrer).mode(RequestMode::Navigate);
        request.page_process = Some(u64::MAX);
        page.core_thread.send(CoreResourceMsg::Fetch(request, FetchChannels::Prefetch)).unwrap();
        let Ok(CoreResourceMsg::Fetch(request, _)) = heard.recv() else {
            panic!("not the request");
        };
        assert!(request.page_process.is_some_and(|number| number != u64::MAX));
    }
}
