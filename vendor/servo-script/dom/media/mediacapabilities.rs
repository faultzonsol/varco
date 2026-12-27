/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what plays well here, for sites that choose among the formats they have.

use dom_struct::dom_struct;
use js::context::JSContext;
use js::realm::CurrentRealm;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use servo_media::{ServoMedia, SupportsMediaType};

use crate::dom::bindings::codegen::Bindings::MediaCapabilitiesBinding::{
    AudioConfiguration, MediaCapabilitiesDecodingInfo, MediaCapabilitiesEncodingInfo,
    MediaCapabilitiesInfo, MediaCapabilitiesMethods, MediaConfiguration,
    MediaDecodingConfiguration, MediaDecodingType, MediaEncodingConfiguration, TransferFunction,
    VideoConfiguration,
};
use crate::dom::bindings::error::Error;
use crate::dom::bindings::root::DomRoot;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::{Promise, RootedPromise};

/// <https://w3c.github.io/media-capabilities/#mediacapabilities>
#[dom_struct]
pub(crate) struct MediaCapabilities {
    reflector_: Reflector,
}

impl MediaCapabilities {
    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<MediaCapabilities> {
        let capabilities = MediaCapabilities {
            reflector_: Reflector::new(),
        };
        reflect_dom_object(cx, Box::new(capabilities), global)
    }
}

/// <https://w3c.github.io/media-capabilities/#valid-mediaconfiguration>
fn is_valid(configuration: &MediaConfiguration) -> bool {
    let is = |content_type: &str, kind: &str| {
        let essence = content_type.split(';').next().unwrap_or("").trim();
        essence
            .to_ascii_lowercase()
            .strip_prefix(kind)
            .is_some_and(|sub| sub.len() > 1 && sub.starts_with('/')) ||
            essence.eq_ignore_ascii_case("application/ogg")
    };
    let (video, audio) = (&configuration.video, &configuration.audio);
    (video.is_some() || audio.is_some()) &&
        video.as_ref().is_none_or(|video| {
            *video.framerate > 0.0 && is(&video.contentType.str(), "video")
        }) &&
        audio
            .as_ref()
            .is_none_or(|audio| is(&audio.contentType.str(), "audio"))
}

fn is_played(type_: MediaDecodingType, content_type: &str) -> bool {
    match type_ {
        MediaDecodingType::File => {
            ServoMedia::get().can_play_type(content_type) != SupportsMediaType::No
        },
        MediaDecodingType::Media_source => {
            media_source::is_played() && media_source::kind::parse(content_type).is_some()
        },
        MediaDecodingType::Webrtc => false,
    }
}

fn info(supported: bool, smooth: bool, power_efficient: bool) -> MediaCapabilitiesInfo {
    MediaCapabilitiesInfo {
        supported,
        smooth: supported && smooth,
        powerEfficient: supported && power_efficient,
    }
}

/// A sound costs nothing worth saying.
fn audio_info(type_: MediaDecodingType, audio: &AudioConfiguration) -> MediaCapabilitiesInfo {
    info(is_played(type_, &audio.contentType.str()), true, true)
}

/// The graphics card decodes it, or the processor does, which costs more the larger it is.
fn video_info(type_: MediaDecodingType, video: &VideoConfiguration) -> MediaCapabilitiesInfo {
    /// Firefox's: under this the processor does as well as a card.
    const SMALL: u64 = 640 * 480;
    /// What four of its threads decode in time on a computer that is not new: 1080p, 60 a second.
    const SMOOTH: f64 = 1920.0 * 1080.0 * 60.0;
    let content_type = video.contentType.str();
    // Only the colours of an ordinary screen, as `isTypeSupported` has it.
    let hdr = video.hdrMetadataType.is_some() ||
        matches!(
            video.transferFunction,
            Some(TransferFunction::Pq | TransferFunction::Hlg)
        );
    let on_card = !video.hasAlphaChannel.unwrap_or(false) &&
        media_source::kind::pictures(&content_type).is_some_and(|(codec, bits)| {
            varco_gpu::known::decodes(codec, bits, (video.width, video.height))
        });
    let pixels = video.width as u64 * video.height as u64;
    info(
        !hdr && is_played(type_, &content_type),
        on_card || pixels as f64 * *video.framerate <= SMOOTH,
        on_card || pixels <= SMALL,
    )
}

impl MediaCapabilitiesMethods<crate::DomTypeHolder> for MediaCapabilities {
    /// <https://w3c.github.io/media-capabilities/#dom-mediacapabilities-decodinginfo>
    fn DecodingInfo(
        &self,
        cx: &mut CurrentRealm,
        configuration: &MediaDecodingConfiguration,
    ) -> RootedPromise {
        let promise = Promise::new_in_realm(cx);
        if !is_valid(&configuration.parent) {
            promise.reject_error(cx, Error::Type(c"Not a valid configuration".to_owned()));
            return promise;
        }
        let type_ = configuration.type_;
        let video = configuration.parent.video.as_ref();
        let audio = configuration.parent.audio.as_ref();
        let each = [
            video.map(|video| video_info(type_, video)),
            audio.map(|audio| audio_info(type_, audio)),
        ];
        let all = |what: fn(&MediaCapabilitiesInfo) -> bool| each.iter().flatten().all(what);
        // The keys of a protected video are never had.
        let supported = configuration.keySystemConfiguration.is_none() && all(|one| one.supported);
        let answer = MediaCapabilitiesDecodingInfo {
            parent: info(supported, all(|one| one.smooth), all(|one| one.powerEfficient)),
            configuration: Some(configuration.clone()),
        };
        promise.resolve_native(cx, &answer);
        promise
    }

    /// <https://w3c.github.io/media-capabilities/#dom-mediacapabilities-encodinginfo>
    fn EncodingInfo(
        &self,
        cx: &mut CurrentRealm,
        configuration: &MediaEncodingConfiguration,
    ) -> RootedPromise {
        let promise = Promise::new_in_realm(cx);
        if !is_valid(&configuration.parent) {
            promise.reject_error(cx, Error::Type(c"Not a valid configuration".to_owned()));
            return promise;
        }
        // Nothing is recorded or sent here.
        let answer = MediaCapabilitiesEncodingInfo {
            parent: info(false, false, false),
            configuration: Some(configuration.clone()),
        };
        promise.resolve_native(cx, &answer);
        promise
    }
}
