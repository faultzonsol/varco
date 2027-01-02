/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! This module contains the `EventLoop` type, which is the constellation's
//! view of a script thread. When an `EventLoop` is dropped, an `ExitScriptThread`
//! message is sent to the script thread, asking it to shut down.

use std::marker::PhantomData;
use std::rc::Rc;
#[cfg(feature = "multiprocess")]
use std::sync::Arc;

use background_hang_monitor_api::{BackgroundHangMonitorControlMsg, HangAlert};
#[cfg(feature = "multiprocess")]
use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use embedder_traits::ScriptToEmbedderChan;
#[cfg(feature = "multiprocess")]
use embedder_traits::resources::ResourceBytes;
use layout_api::ScriptThreadFactory;
use log::error;
use media::WindowGLContext;
#[cfg(feature = "multiprocess")]
use net_traits::page_process::{PageProcess, threads_for};
use script_traits::{InitialScriptState, ScriptThreadMessage};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{GenericReceiver, GenericSender, SendError};
use servo_base::id::{ScriptEventLoopId, WebViewId};
#[cfg(feature = "multiprocess")]
use servo_config::opts;
use servo_constellation_traits::{LoadData, ServiceWorkerManagerFactory};

use crate::Constellation;
#[cfg(feature = "multiprocess")]
use crate::process_manager;
#[cfg(feature = "multiprocess")]
use crate::sandboxing::{Runs, UnprivilegedContent};

/// <https://html.spec.whatwg.org/multipage/#event-loop>
pub struct EventLoop {
    script_chan: GenericSender<ScriptThreadMessage>,
    id: ScriptEventLoopId,
    /// When running in another process, this is an `IpcSender` to the BackgroundHangMonitor
    /// on the other side of the process boundary. When running in the same process, the
    /// BackgroundHangMonitor is shared among all [`EventLoop`]s so this will be `None`.
    background_hang_monitor_sender: Option<GenericSender<BackgroundHangMonitorControlMsg>>,
    /// local patch: the process it is in, when that is one of its own.
    #[cfg(feature = "multiprocess")]
    process: Option<Arc<PageProcess>>,
    dont_send_or_sync: PhantomData<Rc<()>>,
}

impl Drop for EventLoop {
    fn drop(&mut self) {
        self.send_message_to_background_hang_monitor(&BackgroundHangMonitorControlMsg::Exit);

        if let Err(error) = self.script_chan.send(ScriptThreadMessage::ExitScriptThread) {
            error!("Did not successfully request EventLoop exit: {error}");
        }
    }
}

impl EventLoop {
    pub(crate) fn spawn<STF: ScriptThreadFactory, SWF: ServiceWorkerManagerFactory>(
        constellation: &mut Constellation<STF, SWF>,
        is_private: bool,
        webview_id: WebViewId,
        load_data: &LoadData,
    ) -> Result<Rc<Self>, SendError> {
        let (script_chan, script_port) =
            servo_base::generic_channel::channel().expect("Pipeline script chan");

        let embedder_chan = constellation.embedder_proxy.sender.clone();
        let eventloop_waker = constellation.embedder_proxy.event_loop_waker.clone();
        let script_to_embedder_sender = ScriptToEmbedderChan::new(embedder_chan, eventloop_waker);

        let resource_threads = if is_private {
            constellation.private_resource_threads.clone()
        } else {
            constellation.public_resource_threads.clone()
        };
        let storage_threads = if is_private {
            constellation.private_storage_threads.clone()
        } else {
            constellation.public_storage_threads.clone()
        };

        let event_loop_id = ScriptEventLoopId::new();
        let initial_script_state = InitialScriptState {
            id: event_loop_id,
            script_to_constellation_sender: constellation.script_sender.clone(),
            script_to_embedder_sender,
            namespace_request_sender: constellation.namespace_ipc_sender.clone(),
            #[cfg(feature = "devtools")]
            devtools_server_sender: constellation.script_to_devtools_callback(),
            #[cfg(feature = "bluetooth")]
            bluetooth_sender: constellation.bluetooth_ipc_sender.clone(),
            system_font_service: constellation.system_font_service.to_sender(),
            resource_threads,
            storage_threads,
            time_profiler_sender: constellation.time_profiler_chan.clone(),
            memory_profiler_sender: constellation.mem_profiler_chan.clone(),
            constellation_to_script_sender: script_chan,
            constellation_to_script_receiver: script_port,
            pipeline_namespace_id: constellation.next_pipeline_namespace_id(),
            cross_process_paint_api: constellation.paint_proxy.cross_process_paint_api.clone(),
            #[cfg(feature = "webgl")]
            webgl_chan: constellation
                .webgl_threads
                .as_ref()
                .map(|threads| threads.pipeline()),
            webxr_registry: constellation.webxr_registry.clone(),
            player_context: WindowGLContext::get(),
            privileged_urls: constellation.privileged_urls.clone(),
            user_contents_for_manager_id: constellation.user_contents_for_manager_id.clone(),
            online: constellation.online(),
        };

        #[cfg(feature = "multiprocess")]
        let event_loop = if opts::get().multiprocess {
            let is_nobodys = load_data
                .creation_sandboxing_flag_set
                .contains(SandboxingFlagSet::SANDBOXED_ORIGIN_BROWSING_CONTEXT_FLAG);
            let process = PageProcess::new(&load_data.url, is_private, is_nobodys);
            process.enters(webview_id);
            Self::spawn_in_process(constellation, initial_script_state, process)?
        } else {
            Self::spawn_in_thread(constellation, initial_script_state)
        };
        #[cfg(not(feature = "multiprocess"))]
        let event_loop = Self::spawn_in_thread(constellation, initial_script_state);

        let event_loop = Rc::new(event_loop);
        constellation.add_event_loop(&event_loop);
        Ok(event_loop)
    }

    fn spawn_in_thread<STF: ScriptThreadFactory, SWF: ServiceWorkerManagerFactory>(
        constellation: &mut Constellation<STF, SWF>,
        initial_script_state: InitialScriptState,
    ) -> Self {
        let script_chan = initial_script_state.constellation_to_script_sender.clone();
        let id = initial_script_state.id;
        let background_hang_monitor_register = constellation
            .background_monitor_register
            .clone()
            .expect("Couldn't start content, no background monitor has been initiated");
        let join_handle = STF::create(
            initial_script_state,
            constellation.layout_factory.clone(),
            constellation.image_cache_factory.clone(),
            background_hang_monitor_register,
        );
        constellation.add_event_loop_join_handle(join_handle);

        Self {
            script_chan,
            id,
            background_hang_monitor_sender: None,
            #[cfg(feature = "multiprocess")]
            process: None,
            dont_send_or_sync: PhantomData,
        }
    }

    #[cfg(feature = "multiprocess")]
    fn spawn_in_process<STF: ScriptThreadFactory, SWF: ServiceWorkerManagerFactory>(
        constellation: &mut Constellation<STF, SWF>,
        mut initial_script_state: InitialScriptState,
        process: Arc<PageProcess>,
    ) -> Result<Self, SendError> {
        let script_chan = initial_script_state.constellation_to_script_sender.clone();
        let id = initial_script_state.id;

        let (background_hand_monitor_sender, backgrond_hand_monitor_receiver) =
            servo_base::generic_channel::channel().expect("Sampler chan");
        // local patch: the network answers it as what it was started for.
        initial_script_state.resource_threads =
            threads_for(process.clone(), &initial_script_state.resource_threads);
        let pages = Runs::Pages(NewScriptEventLoopProcessInfo {
            initial_script_state,
            constellation_to_bhm_receiver: backgrond_hand_monitor_receiver,
            bhm_to_constellation_sender: constellation.background_hang_monitor_sender.clone(),
            broken_image_icon_data: constellation.broken_image_icon_data.clone(),
        });
        let content = UnprivilegedContent::new(pages, process.clone());
        let started = crate::sandboxing::spawn(content).map_err(|error| {
            error!("A content process did not start: {error}");
            SendError::Disconnected
        })?;
        constellation
            .process_manager
            .add(started, process_manager::Runs::Pages(id));

        Ok(Self {
            script_chan,
            id,
            background_hang_monitor_sender: Some(background_hand_monitor_sender),
            process: Some(process),
            dont_send_or_sync: PhantomData,
        })
    }

    pub(crate) fn id(&self) -> ScriptEventLoopId {
        self.id
    }

    /// local patch: it is about to have a page of `webview`.
    pub(crate) fn enters(&self, webview: WebViewId) {
        #[cfg(feature = "multiprocess")]
        if let Some(process) = &self.process {
            script_traits::apart::enters(process, webview);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = webview;
    }

    /// local patch: and it is the page of `webview`, not a frame in it.
    pub(crate) fn leads(&self, webview: WebViewId) {
        #[cfg(feature = "multiprocess")]
        if let Some(process) = &self.process {
            process.leads(webview);
        }
        #[cfg(not(feature = "multiprocess"))]
        let _ = webview;
    }

    /// Send a message to the event loop.
    pub fn send(&self, msg: ScriptThreadMessage) -> Result<(), SendError> {
        self.script_chan.send(msg)
    }

    /// If this is [`EventLoop`] is in another process, send a message to its `BackgroundHangMonitor`,
    /// otherwise do nothing.
    pub(crate) fn send_message_to_background_hang_monitor(
        &self,
        message: &BackgroundHangMonitorControlMsg,
    ) {
        if let Some(background_hang_monitor_sender) = &self.background_hang_monitor_sender &&
            let Err(error) = background_hang_monitor_sender.send(message.clone())
        {
            error!("Could not send message ({message:?}) to BHM: {error}");
        }
    }
}

/// All of the information necessary to create a new script [`EventLoop`] in a new process.
#[derive(Deserialize, Serialize)]
#[cfg(feature = "multiprocess")]
pub struct NewScriptEventLoopProcessInfo {
    pub initial_script_state: InitialScriptState,
    pub constellation_to_bhm_receiver: GenericReceiver<BackgroundHangMonitorControlMsg>,
    pub bhm_to_constellation_sender: GenericSender<HangAlert>,
    /// The broken image icon data that is used to create an image to show in place of broken images.
    pub broken_image_icon_data: ResourceBytes,
}
