//! A texture of the app's window that the engine draws into: the window made it with Vulkan, and OpenGL
//! takes its memory by the file that names it.

use std::os::fd::IntoRawFd;
use std::sync::Arc;
use std::time::Duration;

/// The OpenGL the engine draws with.
pub use glow::Context;
use glow::HasContext as _;
use varco_api::WindowPicture;

use crate::egl::{Egl, call};

const DEDICATED_MEMORY_OBJECT: u32 = 0x9581;
const HANDLE_TYPE_OPAQUE_FD: u32 = 0x9586;
const DEVICE_UUID: u32 = 0x9597;
const DRIVER_UUID: u32 = 0x9598;

/// `GL_EXT_memory_object` and `GL_EXT_memory_object_fd`.
struct Calls {
    create: unsafe extern "C" fn(i32, *mut u32),
    delete: unsafe extern "C" fn(i32, *const u32),
    parameter: unsafe extern "C" fn(u32, u32, *const i32),
    import: unsafe extern "C" fn(u32, u64, u32, i32),
    storage: unsafe extern "C" fn(u32, i32, u32, i32, i32, u32, u64),
    name: unsafe extern "C" fn(u32, *mut u8),
    indexed_name: unsafe extern "C" fn(u32, u32, *mut u8),
}

impl Calls {
    fn new(gl: &glow::Context) -> Option<Self> {
        let known = gl.supported_extensions();
        if !["GL_EXT_memory_object", "GL_EXT_memory_object_fd"].iter().all(|name| known.contains(*name)) {
            return None;
        }
        let find = Egl::get()?.get_proc_address;
        // SAFETY: the types are those of the extensions' text, and the driver says it has them.
        unsafe {
            Some(Self {
                create: call(find, c"glCreateMemoryObjectsEXT")?,
                delete: call(find, c"glDeleteMemoryObjectsEXT")?,
                parameter: call(find, c"glMemoryObjectParameterivEXT")?,
                import: call(find, c"glImportMemoryFdEXT")?,
                storage: call(find, c"glTexStorageMem2DEXT")?,
                name: call(find, c"glGetUnsignedBytevEXT")?,
                indexed_name: call(find, c"glGetUnsignedBytei_vEXT")?,
            })
        }
    }
}

pub struct Target {
    gl: Arc<glow::Context>,
    calls: Calls,
    memory: u32,
    texture: glow::Texture,
    framebuffer: glow::Framebuffer,
    size: (u32, u32),
}

impl Target {
    /// In the context that is current, and stays so in every call.
    pub fn new(gl: Arc<glow::Context>, picture: &WindowPicture) -> Result<Self, String> {
        let calls = Calls::new(&gl).ok_or("OpenGL takes no memory of others")?;
        // OpenGL keeps the one it is given.
        let file = picture.file.try_clone().map_err(|why| why.to_string())?;
        let size = (picture.width, picture.height);
        // SAFETY: all of it is made here, and what was bound is bound again.
        unsafe {
            while gl.get_error() != glow::NO_ERROR {}
            let (mut device, mut driver) = ([0; 16], [0; 16]);
            (calls.indexed_name)(DEVICE_UUID, 0, device.as_mut_ptr());
            (calls.name)(DRIVER_UUID, driver.as_mut_ptr());
            if (device, driver) != (picture.device, picture.driver) {
                return Err("the window is drawn by another card".into());
            }
            let mut memory = 0;
            (calls.create)(1, &raw mut memory);
            (calls.parameter)(memory, DEDICATED_MEMORY_OBJECT, &1);
            (calls.import)(memory, picture.bytes, HANDLE_TYPE_OPAQUE_FD, file.into_raw_fd());
            let bound = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            let drawn = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            (calls.storage)(glow::TEXTURE_2D, 1, glow::RGBA8, size.0 as i32, size.1 as i32, memory, 0);
            gl.bind_texture(glow::TEXTURE_2D, bound);
            let framebuffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            let whole = gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, drawn);
            let error = gl.get_error();
            // Dropped, it frees what there is.
            let target = Self { gl, calls, memory, texture, framebuffer, size };
            if !whole || error != glow::NO_ERROR {
                return Err(format!("the window's picture cannot be drawn into (OpenGL error {error:x})"));
            }
            Ok(target)
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// A rectangle (left, top, right, bottom, from the page's top left) of what is bound to be
    /// read, whose rows go from the bottom up as OpenGL's do, to the same place here, whose rows
    /// go down.
    pub fn copy(&self, (left, top, right, bottom): (i32, i32, i32, i32)) {
        let (gl, height) = (&self.gl, self.size.1 as i32);
        // SAFETY: plain calls on what is ours; what they change is put back.
        unsafe {
            let drawn = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let cut = gl.is_enabled(glow::SCISSOR_TEST);
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.framebuffer));
            gl.blit_framebuffer(
                left, height - top, right, height - bottom,
                left, top, right, bottom,
                glow::COLOR_BUFFER_BIT, glow::NEAREST,
            );
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, drawn);
            if cut {
                gl.enable(glow::SCISSOR_TEST);
            }
        }
    }

    /// Until the card has done all it was told: the window knows nothing of OpenGL's queue.
    pub fn finish(&self) -> bool {
        const LONGEST: Duration = Duration::from_millis(500);
        let gl = &self.gl;
        // SAFETY: a fence of ours.
        unsafe {
            let Ok(fence) = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) else { return false };
            let end = gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, LONGEST.as_nanos() as i32);
            gl.delete_sync(fence);
            end == glow::ALREADY_SIGNALED || end == glow::CONDITION_SATISFIED
        }
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        // SAFETY: ours; the window's own part of the memory stays.
        unsafe {
            self.gl.delete_framebuffer(self.framebuffer);
            self.gl.delete_texture(self.texture);
            (self.calls.delete)(1, &raw const self.memory);
        }
    }
}
