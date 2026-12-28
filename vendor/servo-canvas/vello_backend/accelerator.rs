/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: keep the original draws until presentation succeeds. A read,
//! an unsupported operation or a failed render consumes them on the CPU.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{Builder, JoinHandle};
use std::time::Instant;

use crossbeam_channel::{Receiver, after};

use servo_canvas_traits::canvas::{CanvasId, SolidDraw, SolidShape};

use super::*;
use crate::vello_cpu_backend::VelloCPUDrawTarget;

#[derive(Default)]
pub(crate) struct Accelerator {
    pending: Option<CanvasId>,
    draws: Vec<SolidDraw>,
    elements: usize,
    gpu: Gpu,
    idle: Option<Receiver<Instant>>,
}

#[derive(Default)]
enum Gpu {
    #[default]
    Untried,
    Starting(JoinHandle<Option<Resources>>),
    Ready(Box<VelloDrawTarget>, Arc<AtomicBool>),
    Disabled,
}

pub(super) struct Resources {
    pub device: Device,
    pub queue: Queue,
    pub renderer: vello::Renderer,
    pub failed: Arc<AtomicBool>,
}

impl Accelerator {
    // Vello keeps large scratch buffers. The canvas pixels survive in the
    // CPU target, so the renderer can go away even while a page stays open.
    pub fn idle_timer(&self) -> Option<&Receiver<Instant>> {
        self.idle.as_ref()
    }

    pub fn release(&mut self) {
        self.gpu = Gpu::Untried;
        self.idle = None;
    }

    pub fn pending(&self) -> Option<CanvasId> {
        self.pending
    }

    pub fn begin(&mut self, id: CanvasId) {
        if !matches!(self.gpu, Gpu::Disabled) {
            self.pending = Some(id);
        }
    }

    // Bound the deferred work, including the contents of paths and dash lists.
    pub fn push(&mut self, draw: SolidDraw) -> bool {
        self.elements += match &draw.shape {
            SolidShape::FillRect(_) => 4,
            SolidShape::FillPath(path, _) => path.0.elements().len(),
            SolidShape::StrokeRect(_, line) => 4 + line.dash.len(),
            SolidShape::StrokePath(path, line) => path.0.elements().len() + line.dash.len(),
        };
        self.draws.push(draw);
        self.draws.len() <= 8192 && self.elements <= 65536
    }

    pub fn finish(&mut self, target: &mut VelloCPUDrawTarget, present: bool) {
        self.pending = None;
        self.elements = 0;
        // A trip to the card and back is expensive for a handful of shapes.
        if present && self.draws.len() >= 256 {
            let rendered = self.gpu.render(target, &self.draws);
            self.idle = (!matches!(self.gpu, Gpu::Disabled)).then(|| after(Duration::from_secs(10)));
            if rendered {
                self.draws.clear();
                return;
            }
        }
        for draw in self.draws.drain(..) {
            target.solid(draw);
        }
    }
}

impl Gpu {
    fn render(&mut self, target: &mut VelloCPUDrawTarget, draws: &[SolidDraw]) -> bool {
        if matches!(self, Self::Untried) {
            // Compiling shaders must not hold up reads on other pages.
            *self = Builder::new().name("CanvasGPU".into())
                .spawn(|| Resources::new(true))
                .map(Self::Starting).unwrap_or(Self::Disabled);
            return false;
        }
        if matches!(self, Self::Starting(job) if !job.is_finished()) {
            return false;
        }
        // Some drivers report errors via callbacks, others through wgpu panics.
        // Never reuse a device or a partially encoded scene after either.
        let result = catch_unwind(AssertUnwindSafe(|| {
            let size = target.get_size().to_u32();
            if matches!(self, Self::Starting(_)) {
                let Self::Starting(job) = std::mem::replace(self, Self::Disabled) else { unreachable!() };
                let resources = job.join().ok()??;
                let output = VelloDrawTarget::new_with_renderer(
                    resources.device, resources.queue, Rc::new(RefCell::new(resources.renderer)), size,
                );
                *self = Self::Ready(Box::new(output), resources.failed);
            }
            let Self::Ready(output, failed) = self else { return None };
            if failed.load(Ordering::Acquire) {
                return None;
            }
            if output.size != size {
                **output = output.create_similar_draw_target(&size.to_i32());
            }
            output.scene.reset();
            output.state = State::Drawing;
            for draw in draws {
                encode(&mut output.scene, draw);
            }
            let stride = output.padded_byte_width as usize;
            output.map_read(|data| {
                let bytes = data?;
                if failed.load(Ordering::Acquire) {
                    return None;
                }
                target.accept_frame(bytes, stride);
                Some(())
            })
        }));
        if matches!(result, Ok(Some(()))) {
            log::debug!("Canvas GPU rendered {} shapes", draws.len());
            true
        } else {
            log::info!("Canvas GPU unavailable, continuing on CPU");
            *self = Self::Disabled;
            false
        }
    }
}

fn encode(scene: &mut vello::Scene, draw: &SolidDraw) {
    let color: peniko::Color = draw.color.convert();
    let brush = color.multiply_alpha(draw.alpha as f32);
    let transform = draw.transform.unwrap_or_default().into();
    match &draw.shape {
        SolidShape::FillRect(rect) => {
            let rect: kurbo::Rect = rect.cast().into();
            scene.fill(peniko::Fill::NonZero, transform, brush, None, &rect);
        },
        SolidShape::FillPath(path, rule) => {
            scene.fill(rule.clone().convert(), transform, brush, None, &path.0);
        },
        SolidShape::StrokeRect(rect, line) => {
            let rect: kurbo::Rect = rect.cast().into();
            scene.stroke(&line.convert(), transform, brush, None, &rect);
        },
        SolidShape::StrokePath(path, line) => {
            scene.stroke(&line.convert(), transform, brush, None, &path.0);
        },
    }
}
