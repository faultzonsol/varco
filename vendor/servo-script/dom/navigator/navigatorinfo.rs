/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crate::dom::bindings::str::DOMString;

#[expect(non_snake_case)]
pub(crate) fn Product() -> DOMString {
    DOMString::from_static("Gecko")
}

#[expect(non_snake_case)]
pub(crate) fn ProductSub() -> DOMString {
    DOMString::from_static("20100101")
}

#[expect(non_snake_case)]
pub(crate) fn Vendor() -> DOMString {
    DOMString::new()
}

#[expect(non_snake_case)]
pub(crate) fn VendorSub() -> DOMString {
    DOMString::new()
}

#[expect(non_snake_case)]
pub(crate) fn TaintEnabled() -> bool {
    false
}

#[expect(non_snake_case)]
pub(crate) fn AppName() -> DOMString {
    DOMString::from_static("Netscape") // Like Gecko/Webkit
}

#[expect(non_snake_case)]
pub(crate) fn AppCodeName() -> DOMString {
    DOMString::from_static("Mozilla")
}

#[expect(non_snake_case)]
#[cfg(target_os = "windows")]
pub(crate) fn Platform() -> DOMString {
    DOMString::from_static("Win32")
}

#[expect(non_snake_case)]
#[cfg(any(target_os = "android", target_os = "linux", target_os = "freebsd"))]
pub(crate) fn Platform() -> DOMString {
    DOMString::from_static("Linux")
}

#[expect(non_snake_case)]
#[cfg(target_os = "macos")]
pub(crate) fn Platform() -> DOMString {
    DOMString::from_static("Mac")
}

#[expect(non_snake_case)]
#[cfg(target_os = "ios")]
pub(crate) fn Platform() -> DOMString {
    DOMString::from_static("iOS")
}

#[expect(non_snake_case)]
pub(crate) fn UserAgent(user_agent: &str) -> DOMString {
    DOMString::from(user_agent)
}

#[expect(non_snake_case)]
pub(crate) fn AppVersion() -> DOMString {
    // local patch: with the "Gecko" compatibility mode that `productSub` declares, the
    // standard asks for "5.0 (Windows)" there and "5.0 (X11)" or the like elsewhere, not "4.0".
    // <https://html.spec.whatwg.org/multipage/#dom-navigator-appversion>
    DOMString::from_static(if cfg!(target_os = "windows") {
        "5.0 (Windows)"
    } else if cfg!(target_os = "macos") {
        "5.0 (Macintosh)"
    } else {
        "5.0 (X11)"
    })
}

#[expect(non_snake_case)]
pub(crate) fn Language() -> DOMString {
    // local patch: the "C" or "POSIX" locale is no language tag.
    let locale = net_traits::get_current_locale().0.as_str();
    match locale {
        "" | "C" | "POSIX" => DOMString::from("en-US"),
        _ => DOMString::from(locale),
    }
}

/// local patch: the language and, for a regional one, its base
/// (["en-GB", "en"]).
#[allow(non_snake_case)]
pub(crate) fn Languages() -> Vec<DOMString> {
    let language = Language().to_string();
    match language.split_once('-') {
        Some((base, _)) if !base.is_empty() => vec![
            DOMString::from(language.clone()),
            DOMString::from(base.to_owned()),
        ],
        _ => vec![DOMString::from(language)],
    }
}
