/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#[cfg(feature = "multiprocess")]
use std::sync::Arc;
use std::thread::JoinHandle;

#[cfg(feature = "multiprocess")]
use fonts::SystemFontServiceProxySender;
#[cfg(feature = "multiprocess")]
use net_traits::page_process::{PageProcess, threads_for};
use serde::{Deserialize, Serialize};
use servo_constellation_traits::{SWManagerSenders, ServiceWorkerManagerFactory};
use servo_url::ImmutableOrigin;
#[cfg(feature = "multiprocess")]
use servo_url::ServoUrl;

/// Conceptually, this is glue to start an agent-cluster for a service worker agent.
/// <https://html.spec.whatwg.org/multipage/#obtain-a-service-worker-agent>
#[derive(Deserialize, Serialize)]
pub struct ServiceWorkerUnprivilegedContent {
    senders: SWManagerSenders,
    origin: ImmutableOrigin,
}

impl ServiceWorkerUnprivilegedContent {
    pub fn new(
        senders: SWManagerSenders,
        origin: ImmutableOrigin,
    ) -> ServiceWorkerUnprivilegedContent {
        ServiceWorkerUnprivilegedContent { senders, origin }
    }

    /// local patch: for a process of their own, which the network answers as their origin's.
    #[cfg(feature = "multiprocess")]
    pub(crate) fn apart(mut self) -> (Self, Arc<PageProcess>) {
        let address = ServoUrl::parse(&self.origin.ascii_serialization());
        let address = address.expect("the origin of a page that has service workers");
        let process = PageProcess::new(&address, false, false);
        let threads = &mut self.senders.init.resource_threads;
        *threads = threads_for(process.clone(), threads);
        (self, process)
    }

    #[cfg(feature = "multiprocess")]
    pub(crate) fn origin(&self) -> &ImmutableOrigin {
        &self.origin
    }

    /// local patch: where its process asks for the system's fonts.
    #[cfg(feature = "multiprocess")]
    pub fn fonts(&self) -> &SystemFontServiceProxySender {
        &self.senders.system_font_service_sender
    }

    /// Start the agent-cluster. The thread ends with it.
    pub fn start<SWF>(self) -> Option<JoinHandle<()>>
    where
        SWF: ServiceWorkerManagerFactory,
    {
        SWF::create(self.senders, self.origin)
    }
}
