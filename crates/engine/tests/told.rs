//! A page goes on only once the app has heard of a file or a failure: the states of its load, which come by
//! another way, would pass it. In a test program of its own, for the options hold for the whole process.

use std::sync::Mutex;
use std::time::Duration;

use script_traits::apart::{self, Failure, ToApp, Unshown};
use servo_base::id::{TEST_BROWSING_CONTEXT_ID, WebViewId};

#[test]
fn the_app_has_heard_it_when_the_page_goes_on() {
    static HEARD: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    // As pages that are processes speak.
    servo::opts::initialize_options(servo::Opts { multiprocess: true, ..Default::default() });
    let url = "https://a.example.com/some.pdf".to_owned();
    let process = net_traits::page_process::PageProcess::new(&url.parse().unwrap(), false, false);
    let webview = WebViewId::mock_for_testing(TEST_BROWSING_CONTEXT_ID);
    process.enters(webview);
    apart::hear_app(|_| {});
    apart::hear_pages(|_, said| {
        // An app that has much to do.
        let slowly = |what| {
            std::thread::sleep(Duration::from_millis(200));
            HEARD.lock().unwrap().push(what);
        };
        match said {
            ToApp::Unshown(..) => slowly("a file"),
            ToApp::Failed(..) => slowly("a failure"),
            ToApp::Heard(page) => page.send(()).unwrap(),
            other => panic!("{other:?}"),
        }
    });
    apart::join(apart::begin(process));

    apart::tell_app_first(ToApp::Unshown(webview, Unshown { url: url.clone(), mime: "application/pdf".into() }));
    assert_eq!(*HEARD.lock().unwrap(), ["a file"]);
    apart::tell_app_first(ToApp::Failed(webview, Failure { url, reason: String::new(), certificate: None }));
    assert_eq!(*HEARD.lock().unwrap(), ["a file", "a failure"]);
}
