//! The pixels of a [`Frame`], for who asks: a thread with an OpenGL context of its own, so that
//! nobody waits for the engine's.

use std::ffi::c_void;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, OnceLock};

use glow::HasContext as _;

use crate::egl::Egl;
use crate::gl::{self, Converter, Display, call};
use crate::Frame;

const NONE: i32 = 0x3038;

struct Order(*const Frame, Sender<Option<Vec<u8>>>);
// SAFETY: who orders waits for the answer, and keeps the picture meanwhile.
unsafe impl Send for Order {}

pub(crate) fn read(frame: &Frame) -> Option<Vec<u8>> {
    static READER: OnceLock<Option<Sender<Order>>> = OnceLock::new();
    let orders = READER.get_or_init(|| {
        let (tx, rx) = channel::<Order>();
        std::thread::Builder::new()
            .name("gpu-read".into())
            .spawn(move || {
                let reader = Reader::new();
                if let Err(why) = &reader {
                    tracing::warn!(target: "browser", "pictures cannot be read from the card: {why}");
                }
                for Order(frame, answer) in rx {
                    // SAFETY: see `Order`.
                    let frame = unsafe { &*frame };
                    let _ = answer.send(reader.as_ref().ok().and_then(|reader| reader.read(frame).ok()));
                }
            })
            .ok()?;
        Some(tx)
    });
    let (tx, rx) = channel();
    orders.as_ref()?.send(Order(frame, tx)).ok()?;
    rx.recv().ok()?
}

struct Reader {
    gl: Arc<glow::Context>,
    converter: Converter,
}

impl Reader {
    /// A context without a window, on the card of [`gl::card`], current on this thread for good.
    fn new() -> Result<Self, String> {
        type Devices = unsafe extern "C" fn(i32, *mut *mut c_void, *mut i32) -> u32;
        type PlatformDisplay = unsafe extern "C" fn(u32, *mut c_void, *const i32) -> Display;
        type Initialize = unsafe extern "C" fn(Display, *mut i32, *mut i32) -> u32;
        type BindApi = unsafe extern "C" fn(u32) -> u32;
        type CreateContext = unsafe extern "C" fn(Display, *mut c_void, *mut c_void, *const i32) -> *mut c_void;
        type MakeCurrent = unsafe extern "C" fn(Display, *mut c_void, *mut c_void, *mut c_void) -> u32;
        let egl = Egl::get().ok_or("no EGL")?;
        // SAFETY: the types are the headers', and nothing of it is another thread's.
        unsafe {
            let get = egl.get_proc_address;
            let devices: Devices = call(get, c"eglQueryDevicesEXT").ok_or("no list of cards")?;
            let platform_display: PlatformDisplay = call(get, c"eglGetPlatformDisplayEXT").ok_or("no display of a card")?;
            let initialize: Initialize = call(get, c"eglInitialize").ok_or("eglInitialize")?;
            let bind_api: BindApi = call(get, c"eglBindAPI").ok_or("eglBindAPI")?;
            let create_context: CreateContext = call(get, c"eglCreateContext").ok_or("eglCreateContext")?;
            let make_current: MakeCurrent = call(get, c"eglMakeCurrent").ok_or("eglMakeCurrent")?;
            let (mut all, mut count) = ([std::ptr::null_mut(); 16], 0);
            devices(16, all.as_mut_ptr(), &raw mut count);
            let null: *mut c_void = std::ptr::null_mut();
            let display = all[..count as usize].iter().find_map(|device| {
                let display = platform_display(0x313F, *device, std::ptr::null());
                let ready = !display.is_null() && initialize(display, null.cast(), null.cast()) != 0;
                (ready && gl::card().is_none_or(|card| egl.render_node(display).as_deref() == Some(card))).then_some(display)
            });
            let display = display.ok_or("the card is not on the list")?;
            bind_api(0x30A2); // OpenGL, as the engine
            let wanted = [0x3098, 3, 0x30FB, 2, 0x30FD, 1, NONE]; // 3.2, core
            let context = create_context(display, null, null, wanted.as_ptr());
            if context.is_null() || make_current(display, null, null, context) == 0 {
                return Err("no context".into());
            }
            let gl = Arc::new(gl::loader(egl));
            Ok(Self { converter: Converter::new(gl.clone())?, gl })
        }
    }

    fn read(&self, frame: &Frame) -> Result<Vec<u8>, String> {
        let (width, height) = frame.size();
        let texture = self.converter.texture((width, height))?;
        self.converter.draw(frame, texture)?;
        let mut pixels = vec![0; (width * height * 4) as usize];
        // SAFETY: this thread's own context, and room for every pixel.
        unsafe {
            let from = self.gl.create_framebuffer()?;
            self.gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(from));
            self.gl.framebuffer_texture_2d(glow::READ_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            self.gl.read_pixels(
                0, 0, width as i32, height as i32, glow::BGRA, glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut pixels)),
            );
            self.gl.delete_framebuffer(from);
        }
        self.converter.delete(texture);
        Ok(pixels)
    }
}
