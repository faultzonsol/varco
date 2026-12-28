/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::borrow::ToOwned;
use std::sync::Arc;
use std::{f32, thread};

use crossbeam_channel::{Receiver, Sender, select, unbounded};
use euclid::default::{Rect, Size2D, Transform2D};
use log::warn;
use paint_api::CrossProcessPaintApi;
use pixels::Snapshot;
use profile_traits::mem::{
    ProcessReports, ProfilerChan, Report, ReportsChan, perform_memory_report,
};
use rustc_hash::FxHashMap;
use servo_base::generic_channel::GenericSender;
use servo_base::{Epoch, generic_channel};
use servo_canvas_traits::ConstellationCanvasMsg;
use servo_canvas_traits::canvas::*;
use webrender_api::ImageKey;

use crate::backend::GenericDrawTarget;
use crate::canvas_data::*;
#[cfg(feature = "vello")]
use crate::vello_backend::Accelerator;

pub struct CanvasPaintThread {
    // local patch: one renderer for the thread, only for complete frames.
    #[cfg(feature = "vello")]
    accelerator: Option<Accelerator>,
    canvases: FxHashMap<CanvasId, Canvas>,
    /// local patch: the canvases whose number was given out, to be made when their
    /// first command comes.
    numbered_canvases: Receiver<(CanvasId, Size2D<u64>)>,
    paint_api: CrossProcessPaintApi,
}

impl CanvasPaintThread {
    fn new(
        paint_api: CrossProcessPaintApi,
        numbered_canvases: Receiver<(CanvasId, Size2D<u64>)>,
    ) -> CanvasPaintThread {
        CanvasPaintThread {
            #[cfg(feature = "vello")]
            accelerator: (servo_config::pref!(dom_canvas_backend) == "auto").then(Accelerator::default),
            canvases: FxHashMap::default(),
            numbered_canvases,
            paint_api,
        }
    }

    /// Creates a new `CanvasPaintThread` and returns an `IpcSender` to
    /// communicate with it.
    pub fn start(
        paint_api: CrossProcessPaintApi,
        mem_profiler_chan: ProfilerChan,
    ) -> (Sender<ConstellationCanvasMsg>, GenericSender<CanvasMsg>) {
        let (ipc_sender, ipc_receiver) = generic_channel::channel::<CanvasMsg>().unwrap();
        let msg_receiver = ipc_receiver.route_preserving_errors();
        let (create_sender, create_receiver) = unbounded();
        // local patch: the page waits for the number of a canvas it makes. Upstream
        // gave it between two commands, which are a whole frame of another canvas: a page
        // with a canvas for each thing it draws stood still for one frame each time.
        let (numbered_sender, numbered_receiver) = unbounded();
        let (forward_sender, forward_receiver) = unbounded();
        thread::Builder::new()
            .name("CanvasNumbers".to_owned())
            .spawn(move || {
                let mut next_canvas_id = CanvasId(0);
                while let Ok(message) = create_receiver.recv() {
                    let is_exit = matches!(message, ConstellationCanvasMsg::Exit(_));
                    if let ConstellationCanvasMsg::Create { sender, size } = message {
                        let canvas_id = next_canvas_id;
                        next_canvas_id.0 += 1;
                        // Before the answer, so that it is there when the first command comes.
                        let is_there = numbered_sender.send((canvas_id, size)).is_ok();
                        if let Err(error) = sender.send(is_there.then_some(canvas_id)) {
                            warn!("Create canvas response failed ({error})");
                        }
                    } else if forward_sender.send(message).is_err() || is_exit {
                        break;
                    }
                }
            })
            .expect("Thread spawning failed");
        let registration = mem_profiler_chan.prepare_memory_reporting(
            "canvas".into(),
            create_sender.clone(),
            ConstellationCanvasMsg::CollectMemoryReport,
        );
        thread::Builder::new()
            .name("Canvas".to_owned())
            .spawn(move || {
                let _registration = registration;
                let mut canvas_paint_thread =
                    CanvasPaintThread::new(paint_api, numbered_receiver);
                // local patch: no periodic wakeups when the card is idle.
                let never = crossbeam_channel::never::<std::time::Instant>();
                loop {
                    let idle = &never;
                    #[cfg(feature = "vello")]
                    let idle = canvas_paint_thread.accelerator.as_ref()
                        .and_then(Accelerator::idle_timer).unwrap_or(idle);
                    select! {
                        recv(idle) -> _ => {
                            #[cfg(feature = "vello")]
                            if let Some(accelerator) = &mut canvas_paint_thread.accelerator {
                                accelerator.release();
                            }
                        }
                        recv(msg_receiver) -> msg => {
                            match msg {
                                Ok(Ok((canvas_id, command))) => {
                                    // local patch: check for newly numbered canvases once per IPC batch.
                                    canvas_paint_thread.make_numbered_canvases();
                                    canvas_paint_thread.process_command(command, canvas_id);
                                },
                                Ok(Err(e)) => {
                                    warn!("CanvasPaintThread message deserialization error: {e:?}");
                                }
                                Err(_disconnected) => {
                                    warn!("CanvasMsg receiver disconnected");
                                    break;
                                },
                            }
                        }
                        recv(forward_receiver) -> msg => {
                            match msg {
                                Ok(ConstellationCanvasMsg::Create { .. }) => {
                                    unreachable!("Answered by the other thread");
                                },
                                Ok(ConstellationCanvasMsg::CollectMemoryReport(sender)) => {
                                    canvas_paint_thread.collect_memory_reports(sender);
                                },
                                Ok(ConstellationCanvasMsg::Exit(exit_sender)) => {
                                    let _ = exit_sender.send(());
                                    break;
                                },
                                Err(e) => {
                                    warn!("Error on CanvasPaintThread receive ({})", e);
                                    break;
                                },
                            }
                        }
                    }
                }
            })
            .expect("Thread spawning failed");

        (create_sender, ipc_sender)
    }

    #[servo_tracing::instrument(skip_all)]
    fn make_numbered_canvases(&mut self) {
        for (canvas_id, size) in self.numbered_canvases.try_iter() {
            if let Some(canvas) = Canvas::new(size, self.paint_api.clone()) {
                self.canvases.insert(canvas_id, canvas);
            }
        }
    }

    fn collect_memory_reports(&self, sender: ReportsChan) {
        perform_memory_report(|ops| {
            let reports = self
                .canvases
                .iter()
                .flat_map(|(canvas_id, canvas)| canvas.collect_memory_report(*canvas_id, ops))
                .collect();
            sender.send(ProcessReports::new(reports));
        });
    }

    #[servo_tracing::instrument(
        skip_all,
        fields(message = message.to_string())
    )]
    fn process_command(&mut self, message: CanvasCommand, canvas_id: CanvasId) {
        // local patch: a batch boundary is not a frame boundary.
        if let CanvasCommand::ProcessBatchMessages(messages) = message {
            for message in messages {
                self.process_command(message, canvas_id);
            }
            return;
        }
        #[cfg(feature = "vello")]
        if let Some(accelerator) = &mut self.accelerator {
            if let Some(id) = accelerator.pending() {
                let present = id == canvas_id && matches!(message,
                    CanvasCommand::UpdateImage { epoch: Some(_), will_read_frequently: false });
                if id != canvas_id || !matches!(message, CanvasCommand::Solid(_)) {
                    // Flush before *any* other operation, including a read or a copy
                    // into another canvas. Only a presentation can use the card.
                    if let Some(Canvas::VelloCPU(canvas)) = self.canvases.get_mut(&id) {
                        accelerator.finish(&mut canvas.draw_target, present);
                    }
                }
            }
        }
        match message {
            CanvasCommand::Solid(draw) => {
                #[cfg(feature = "vello")]
                if let Some(accelerator) = &mut self.accelerator &&
                    accelerator.pending() == Some(canvas_id) {
                    if accelerator.push(draw) {
                        return;
                    }
                    if let Some(Canvas::VelloCPU(canvas)) = self.canvases.get_mut(&canvas_id) {
                        accelerator.finish(&mut canvas.draw_target, false);
                    }
                    return;
                }
                match self.canvas(canvas_id) {
                    #[cfg(feature = "vello")]
                    Canvas::Vello(canvas) => canvas.draw_target.solid(draw),
                    Canvas::VelloCPU(canvas) => canvas.draw_target.solid(draw),
                }
            },
            CanvasCommand::Recreate(size) => self.canvas(canvas_id).recreate(size),
            CanvasCommand::Destroy => {
                self.canvases.remove(&canvas_id);
            },
            CanvasCommand::SetImageKey(image_key) => {
                self.canvas(canvas_id).set_image_key(image_key);
            },
            CanvasCommand::FillText(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).fill_text(
                    text_bounds,
                    text_runs,
                    fill_or_stroke_style,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::StrokeText(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).stroke_text(
                    text_bounds,
                    text_runs,
                    fill_or_stroke_style,
                    line_options,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::FillRect(
                rect,
                style,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).fill_rect(
                    &rect,
                    style,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::StrokeRect(
                rect,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).stroke_rect(
                    &rect,
                    style,
                    line_options,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::ClearRect(ref rect, transform) => {
                #[cfg(feature = "vello")]
                if let Some(accelerator) = &mut self.accelerator &&
                    let Some(Canvas::VelloCPU(canvas)) = self.canvases.get(&canvas_id) &&
                    canvas.draw_target.starts_frame(rect, transform) {
                    accelerator.begin(canvas_id);
                }
                self.canvas(canvas_id).clear_rect(rect, transform)
            },
            CanvasCommand::FillPath(
                style,
                path,
                fill_rule,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).fill_path(
                    &path,
                    fill_rule,
                    style,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::StrokePath(
                path,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ) => {
                self.canvas(canvas_id).stroke_path(
                    &path,
                    style,
                    line_options,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::ClipPath(path, fill_rule, transform) => {
                self.canvas(canvas_id)
                    .clip_path(&path, fill_rule, transform);
            },
            CanvasCommand::DrawImage(
                snapshot,
                dest_rect,
                source_rect,
                smoothing_enabled,
                shadow_options,
                composition_options,
                transform,
            ) => self.canvas(canvas_id).draw_image(
                snapshot.to_owned(),
                dest_rect,
                source_rect,
                smoothing_enabled,
                shadow_options,
                composition_options,
                transform,
            ),
            CanvasCommand::DrawEmptyImage(
                image_size,
                dest_rect,
                source_rect,
                shadow_options,
                composition_options,
                transform,
            ) => self.canvas(canvas_id).draw_image(
                Snapshot::cleared(image_size),
                dest_rect,
                source_rect,
                false,
                shadow_options,
                composition_options,
                transform,
            ),
            CanvasCommand::DrawImageInOther(
                other_canvas_id,
                dest_rect,
                source_rect,
                smoothing,
                shadow_options,
                composition_options,
                transform,
            ) => {
                if let Some((surface, size)) = self.canvas(canvas_id).whole_surface(source_rect) {
                    self.canvas(other_canvas_id).draw_whole_surface(
                        surface,
                        size,
                        dest_rect,
                        smoothing,
                        shadow_options,
                        composition_options,
                        transform,
                    );
                    return;
                }
                let snapshot = self
                    .canvas(canvas_id)
                    .read_pixels(Some(source_rect.to_u32()));
                self.canvas(other_canvas_id).draw_image(
                    snapshot,
                    dest_rect,
                    source_rect,
                    smoothing,
                    shadow_options,
                    composition_options,
                    transform,
                );
            },
            CanvasCommand::GetImageData(dest_rect, sender) => {
                let snapshot = self.canvas(canvas_id).read_pixels(dest_rect);
                if let Err(error) = sender.send(snapshot.into()) {
                    warn!("GetImageData response failed ({error})");
                }
            },
            CanvasCommand::PutImageData(rect, snapshot) => {
                self.canvas(canvas_id)
                    .put_image_data(snapshot.to_owned(), rect);
            },
            CanvasCommand::UpdateImage { epoch, .. } => {
                self.canvas(canvas_id).update_image_rendering(epoch);
            },
            CanvasCommand::PopClips(clips) => self.canvas(canvas_id).pop_clips(clips),
            CanvasCommand::ProcessBatchMessages(_) => unreachable!(),
        }
    }

    fn canvas(&mut self, canvas_id: CanvasId) -> &mut Canvas {
        self.canvases.get_mut(&canvas_id).expect("Bogus canvas id")
    }
}

#[cfg_attr(
    feature = "vello",
    expect(
        clippy::large_enum_variant,
        reason = "Current consensus is on keeping enum instead of boxing it. https://github.com/servo/servo/pull/46863"
    )
)]
enum Canvas {
    #[cfg(feature = "vello")]
    Vello(CanvasData<crate::vello_backend::VelloDrawTarget>),
    VelloCPU(CanvasData<crate::vello_cpu_backend::VelloCPUDrawTarget>),
}

impl Canvas {
    fn new(size: Size2D<u64>, paint_api: CrossProcessPaintApi) -> Option<Self> {
        match servo_config::pref!(dom_canvas_backend)
            .to_lowercase()
            .as_str()
        {
            #[cfg(feature = "vello")]
            "vello" => Some(Self::Vello(CanvasData::new(size, paint_api))),
            _ => Some(Self::VelloCPU(CanvasData::new(size, paint_api))),
        }
    }

    fn collect_memory_report(
        &self,
        canvas_id: CanvasId,
        ops: &mut malloc_size_of::MallocSizeOfOps,
    ) -> Vec<Report> {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.collect_memory_report(canvas_id, ops),
            Canvas::VelloCPU(canvas_data) => canvas_data.collect_memory_report(canvas_id, ops),
        }
    }

    fn set_image_key(&mut self, image_key: ImageKey) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.set_image_key(image_key),
            Canvas::VelloCPU(canvas_data) => canvas_data.set_image_key(image_key),
        }
    }

    /// local patch: see [`CanvasData::whole_surface`]. Between two canvases of the
    /// GPU backend the pixels are copied, as upstream.
    fn whole_surface(
        &mut self,
        source_rect: Rect<f64>,
    ) -> Option<(Arc<vello_cpu::Pixmap>, Size2D<u32>)> {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(_) => None,
            Canvas::VelloCPU(canvas_data) => canvas_data.whole_surface(source_rect),
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn draw_whole_surface(
        &mut self,
        surface: Arc<vello_cpu::Pixmap>,
        size: Size2D<u32>,
        dest_rect: Rect<f64>,
        smoothing_enabled: bool,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(_) => unreachable!("One backend for all the canvases"),
            Canvas::VelloCPU(canvas_data) => canvas_data.draw_whole_surface(
                surface,
                size,
                dest_rect,
                smoothing_enabled,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn pop_clips(&mut self, clips: usize) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.pop_clips(clips),
            Canvas::VelloCPU(canvas_data) => canvas_data.pop_clips(clips),
        }
    }

    fn stroke_text(
        &mut self,
        text_bounds: Rect<f64>,
        text_runs: Vec<TextRun>,
        fill_or_stroke_style: FillOrStrokeStyle,
        line_options: LineOptions,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.stroke_text(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
            Canvas::VelloCPU(canvas_data) => canvas_data.stroke_text(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn fill_text(
        &mut self,
        text_bounds: Rect<f64>,
        text_runs: Vec<TextRun>,
        fill_or_stroke_style: FillOrStrokeStyle,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.fill_text(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                shadow_options,
                composition_options,
                transform,
            ),
            Canvas::VelloCPU(canvas_data) => canvas_data.fill_text(
                text_bounds,
                text_runs,
                fill_or_stroke_style,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn fill_rect(
        &mut self,
        rect: &Rect<f32>,
        style: FillOrStrokeStyle,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => {
                canvas_data.fill_rect(rect, style, shadow_options, composition_options, transform)
            },
            Canvas::VelloCPU(canvas_data) => {
                canvas_data.fill_rect(rect, style, shadow_options, composition_options, transform)
            },
        }
    }

    fn stroke_rect(
        &mut self,
        rect: &Rect<f32>,
        style: FillOrStrokeStyle,
        line_options: LineOptions,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.stroke_rect(
                rect,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
            Canvas::VelloCPU(canvas_data) => canvas_data.stroke_rect(
                rect,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn fill_path(
        &mut self,
        path: &Path,
        fill_rule: FillRule,
        style: FillOrStrokeStyle,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.fill_path(
                path,
                fill_rule,
                style,
                shadow_options,
                composition_options,
                transform,
            ),
            Canvas::VelloCPU(canvas_data) => canvas_data.fill_path(
                path,
                fill_rule,
                style,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn stroke_path(
        &mut self,
        path: &Path,
        style: FillOrStrokeStyle,
        line_options: LineOptions,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.stroke_path(
                path,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
            Canvas::VelloCPU(canvas_data) => canvas_data.stroke_path(
                path,
                style,
                line_options,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn clear_rect(&mut self, rect: &Rect<f32>, transform: Transform2D<f64>) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.clear_rect(rect, transform),
            Canvas::VelloCPU(canvas_data) => canvas_data.clear_rect(rect, transform),
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn draw_image(
        &mut self,
        snapshot: Snapshot,
        dest_rect: Rect<f64>,
        source_rect: Rect<f64>,
        smoothing_enabled: bool,
        shadow_options: ShadowOptions,
        composition_options: CompositionOptions,
        transform: Transform2D<f64>,
    ) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.draw_image(
                snapshot,
                dest_rect,
                source_rect,
                smoothing_enabled,
                shadow_options,
                composition_options,
                transform,
            ),
            Canvas::VelloCPU(canvas_data) => canvas_data.draw_image(
                snapshot,
                dest_rect,
                source_rect,
                smoothing_enabled,
                shadow_options,
                composition_options,
                transform,
            ),
        }
    }

    fn read_pixels(&mut self, read_rect: Option<Rect<u32>>) -> Snapshot {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.read_pixels(read_rect),
            Canvas::VelloCPU(canvas_data) => canvas_data.read_pixels(read_rect),
        }
    }

    fn clip_path(&mut self, path: &Path, fill_rule: FillRule, transform: Transform2D<f64>) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.clip_path(path, fill_rule, transform),
            Canvas::VelloCPU(canvas_data) => canvas_data.clip_path(path, fill_rule, transform),
        }
    }

    fn put_image_data(&mut self, snapshot: Snapshot, rect: Rect<u32>) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.put_image_data(snapshot, rect),
            Canvas::VelloCPU(canvas_data) => canvas_data.put_image_data(snapshot, rect),
        }
    }

    fn update_image_rendering(&mut self, canvas_epoch: Option<Epoch>) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.update_image_rendering(canvas_epoch),
            Canvas::VelloCPU(canvas_data) => canvas_data.update_image_rendering(canvas_epoch),
        }
    }

    fn recreate(&mut self, size: Option<Size2D<u64>>) {
        match self {
            #[cfg(feature = "vello")]
            Canvas::Vello(canvas_data) => canvas_data.recreate(size),
            Canvas::VelloCPU(canvas_data) => canvas_data.recreate(size),
        }
    }
}
