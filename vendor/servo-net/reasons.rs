/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: why a site could not be reached, in a sentence for the person. The error itself
//! goes to the log.

use std::error::Error;
use std::io::{self, ErrorKind};

use rustls::CertificateError;
use rustls::pki_types::UnixTime;

use crate::connector::ConnectionError;

pub(crate) fn plain(error: &(dyn Error + 'static)) -> String {
    let mut next = Some(error);
    while let Some(error) = next {
        if let Some(said) = one(error) {
            return said;
        }
        // Both hold an error that their `source` leaves out.
        next = if let Some(ConnectionError::HttpError(inner) | ConnectionError::ProxyError(inner)) =
            error.downcast_ref()
        {
            Some(&**inner)
        } else if let Some(inner) = error.downcast_ref::<io::Error>().and_then(io::Error::get_ref) {
            Some(inner)
        } else {
            error.source()
        };
    }
    "The connection to the site failed.".to_owned()
}

fn one(error: &(dyn Error + 'static)) -> Option<String> {
    if let Some(error) = error.downcast_ref::<rustls::Error>() {
        return Some(match error {
            rustls::Error::InvalidCertificate(error) => certificate(error),
            _ => "The browser and the site could not agree on a secure connection.".to_owned(),
        });
    }
    // (The type is hyper-util's own.)
    if error.to_string().starts_with("dns error") {
        return Some(
            "No site was found at this address. Check the spelling, and that you are online."
                .to_owned(),
        );
    }
    let error = error.downcast_ref::<io::Error>()?;
    let said = match error.kind() {
        ErrorKind::ConnectionRefused => "The site refused the connection.",
        ErrorKind::TimedOut => "The site took too long to answer.",
        ErrorKind::ConnectionReset |
        ErrorKind::ConnectionAborted |
        ErrorKind::BrokenPipe |
        ErrorKind::UnexpectedEof => "The site closed the connection.",
        ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable => {
            "The site can't be reached from this network."
        },
        _ => return None,
    };
    Some(said.to_owned())
}

fn certificate(error: &CertificateError) -> String {
    match error {
        CertificateError::ExpiredContext { not_after, .. } => {
            format!("The certificate expired{}.", on(*not_after))
        },
        CertificateError::Expired => "The certificate has expired.".to_owned(),
        CertificateError::NotValidYetContext { not_before, .. } => {
            match on(*not_before).strip_prefix(" on ") {
                Some(day) => format!("The certificate is not valid until {day}."),
                None => "The certificate is not valid yet.".to_owned(),
            }
        },
        CertificateError::NotValidYet => "The certificate is not valid yet.".to_owned(),
        CertificateError::Revoked => {
            "The certificate was withdrawn by the authority that issued it.".to_owned()
        },
        CertificateError::UnknownIssuer => {
            "The certificate was issued by an authority this computer doesn't trust.".to_owned()
        },
        CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
            "The certificate belongs to another site.".to_owned()
        },
        _ => "The certificate is not valid.".to_owned(),
    }
}

/// " on November 3, 2026"
fn on(time: UnixTime) -> String {
    i64::try_from(time.as_secs())
        .ok()
        .and_then(|seconds| time::OffsetDateTime::from_unix_timestamp(seconds).ok())
        .map(|date| format!(" on {} {}, {}", date.month(), date.day(), date.year()))
        .unwrap_or_default()
}
