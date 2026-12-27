//! A [`Frame`] drawn into a texture, in RGB: the card reads the decoder's memory where it is.

use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use glow::HasContext as _;

use crate::decoder::{Frame, Message, NV12, P010};
use crate::egl::{self, Egl};

const LINUX_DMA_BUF_EXT: u32 = 0x3270;
/// No modifier: the driver knows how its own memory is laid out.
const INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// The card that the engine draws with, once it was found able to take a decoder's pictures.
static CARD: OnceLock<PathBuf> = OnceLock::new();
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Where `varco-video` is, when it came with the app. Before the engine draws.
pub fn decode_with(program: PathBuf) {
    if program.is_absolute() && program.is_file() {
        let _ = PROGRAM.set(program);
    }
}

/// The program and the card, to decode a video.
pub fn decoder() -> Option<(&'static Path, &'static Path)> {
    Some((PROGRAM.get()?, card()?))
}

/// Looks at the OpenGL context that is current: whether it can take a decoder's pictures. The
/// first time it can, asks what the card decodes ([`crate::known`]).
pub fn look_at_current() {
    let Some(egl) = Egl::get() else { return };
    // SAFETY: asks for the current one, or null.
    let display = unsafe { (egl.get_current_display)() };
    if display.is_null() || !egl.has(display, "EGL_EXT_image_dma_buf_import") {
        return;
    }
    if let Some(node) = egl.render_node(display)
        && CARD.set(node.clone()).is_ok()
        && let Some(program) = PROGRAM.get()
    {
        crate::known::ask(program.clone(), node);
    }
}

pub fn card() -> Option<&'static Path> {
    CARD.get().map(PathBuf::as_path)
}

const VERTEX: &str = "
void main() {
    gl_Position = vec4(vec2(gl_VertexID & 1, gl_VertexID >> 1) * 4.0 - 1.0, 0.0, 1.0);
}";

// The colours of a pixel are between those of two columns: they are of the first, not of the middle.
const FRAGMENT: &str = "
uniform sampler2D y_plane;
uniform sampler2D uv_plane;
uniform ivec2 origin;
uniform mat3 to_rgb;
uniform vec3 zero;
out vec4 color;
void main() {
    ivec2 at = ivec2(gl_FragCoord.xy) + origin;
    vec2 uv_at = ((vec2(at) + 0.5) * 0.5 + vec2(0.25, 0.0)) / vec2(textureSize(uv_plane, 0));
    vec3 yuv = vec3(texelFetch(y_plane, at, 0).r, texture(uv_plane, uv_at).rg);
    color = vec4(clamp(to_rgb * (yuv - zero), 0.0, 1.0), 1.0);
}";

/// The columns of the matrix, and what black is. H.273's numbers; what a video does not say is
/// taken as everywhere in the app: BT.709 from 720 lines on, BT.601 under it.
fn colours(message: &Message) -> ([f32; 9], [f32; 3]) {
    let (kr, kb) = match message.matrix {
        1 => (0.2126, 0.0722),
        4..=6 => (0.299, 0.114),
        7 => (0.212, 0.087),
        9 | 10 => (0.2627, 0.0593),
        _ if message.height >= 720 => (0.2126, 0.0722),
        _ => (0.299, 0.114),
    };
    let kg = 1.0 - kr - kb;
    // Ten bits are at the top of sixteen.
    let (one, most) = if message.format == P010 { (4.0, 65535.0 / 64.0) } else { (1.0, 255.0) };
    let (black, y, uv) = if message.full_range != 0 { (0.0, 1.0, 1.0) } else { (16.0 * one / most, most / (219.0 * one), most / (224.0 * one)) };
    let (r, b) = (2.0 * (1.0 - kr) * uv, 2.0 * (1.0 - kb) * uv);
    #[rustfmt::skip]
    let matrix = [
        y, y, y,
        0.0, -b * kb / kg, b,
        r, -r * kr / kg, 0.0,
    ];
    (matrix, [black, 128.0 * one / most, 128.0 * one / most])
}

/// Draws the pictures of videos, in one OpenGL context.
pub struct Converter {
    gl: Arc<glow::Context>,
    egl: &'static Egl,
    program: glow::Program,
    vertices: glow::VertexArray,
    target: glow::Framebuffer,
    origin: Option<glow::UniformLocation>,
    to_rgb: Option<glow::UniformLocation>,
    zero: Option<glow::UniformLocation>,
}

impl Converter {
    /// For the context that is current, and stays so in every call.
    pub fn new(gl: Arc<glow::Context>) -> Result<Self, String> {
        let egl = Egl::get().ok_or("no EGL")?;
        let version = gl.version();
        let header = if version.is_embedded { "#version 300 es\nprecision highp float;\nprecision highp int;" } else { "#version 150" };
        // SAFETY: all of it is made here, in the context that is current.
        unsafe {
            let program = gl.create_program()?;
            for (kind, source) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, &format!("{header}{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            let place = |name| gl.get_uniform_location(program, name);
            let (origin, to_rgb, zero) = (place("origin"), place("to_rgb"), place("zero"));
            let (y, uv) = (place("y_plane"), place("uv_plane"));
            let before = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(program));
            gl.uniform_1_i32(y.as_ref(), 0);
            gl.uniform_1_i32(uv.as_ref(), 1);
            gl.use_program(before);
            let vertices = gl.create_vertex_array()?;
            let target = gl.create_framebuffer()?;
            Ok(Self { gl, egl, program, vertices, target, origin, to_rgb, zero })
        }
    }

    /// An empty texture for pictures of this size.
    pub fn texture(&self, (width, height): (u32, u32)) -> Result<glow::Texture, String> {
        let gl = &self.gl;
        // SAFETY: made here, and what was bound is bound again.
        unsafe {
            let before = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D, 0, glow::RGBA8 as i32, width as i32, height as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, before);
            Ok(texture)
        }
    }

    pub fn delete(&self, texture: glow::Texture) {
        // SAFETY: one of ours.
        unsafe { self.gl.delete_texture(texture) };
    }

    /// One of the picture's planes as a texture, for as long as it takes to draw it.
    unsafe fn plane(&self, frame: &Frame, plane: usize) -> Result<glow::Texture, String> {
        let message = &frame.message;
        let half = plane as u32;
        let format = match (message.format, plane) {
            (NV12, 0) => b"R8  ",
            (NV12, _) => b"GR88",
            (P010, 0) => b"R16 ",
            (P010, _) => b"GR32",
            _ => return Err(format!("format {:x}", message.format)),
        };
        let mut attributes = vec![
            0x3057, (message.coded_width.div_ceil(1 + half)) as i32, // width
            0x3056, (message.coded_height.div_ceil(1 + half)) as i32, // height
            0x3271, u32::from_le_bytes(*format) as i32,
            0x3272, frame.files[message.file[plane] as usize].as_raw_fd(),
            0x3273, message.offset[plane] as i32,
            0x3274, message.pitch[plane] as i32,
        ];
        if message.modifier != INVALID {
            attributes.extend([0x3443, message.modifier as i32, 0x3444, (message.modifier >> 32) as i32]);
        }
        attributes.push(0x3038);
        // SAFETY: the list ends as it should; the image keeps the memory by itself.
        unsafe {
            let display = (self.egl.get_current_display)();
            let image = (self.egl.create_image)(display, std::ptr::null_mut(), LINUX_DMA_BUF_EXT, std::ptr::null_mut(), attributes.as_ptr());
            if image.is_null() {
                return Err("the picture is not one OpenGL can read".into());
            }
            let texture = self.gl.create_texture()?;
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            (self.egl.image_target_texture)(glow::TEXTURE_2D, image);
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                self.gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            (self.egl.destroy_image)(display, image);
            Ok(texture)
        }
    }

    /// The picture into a texture of its size, its first row first. What the context had set is
    /// as it was after: WebRender remembers it by itself.
    pub fn draw(&self, frame: &Frame, into: glow::Texture) -> Result<(), String> {
        let gl = &self.gl;
        // SAFETY: only what is ours is changed, and the rest is put back.
        unsafe {
            while gl.get_error() != glow::NO_ERROR {}
            let program = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            let vertices = gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING);
            let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let mut view = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut view);
            let mask = gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK);
            let on = [glow::BLEND, glow::DEPTH_TEST, glow::SCISSOR_TEST, glow::STENCIL_TEST, glow::CULL_FACE].map(|what| (what, gl.is_enabled(what)));
            let unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE) as u32;
            let bound = [0, 1].map(|n| {
                gl.active_texture(glow::TEXTURE0 + n);
                let texture = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
                let sampler = gl.get_parameter_sampler(glow::SAMPLER_BINDING);
                gl.bind_sampler(n, None);
                (n, texture, sampler)
            });

            let drawn = self.draw_here(frame, into);

            for (n, texture, sampler) in bound {
                gl.active_texture(glow::TEXTURE0 + n);
                gl.bind_texture(glow::TEXTURE_2D, texture);
                gl.bind_sampler(n, sampler);
            }
            gl.active_texture(unit);
            for (what, was) in on {
                if was { gl.enable(what) } else { gl.disable(what) }
            }
            gl.color_mask(mask[0], mask[1], mask[2], mask[3]);
            gl.viewport(view[0], view[1], view[2], view[3]);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
            gl.bind_vertex_array(vertices);
            gl.use_program(program);
            drawn
        }
    }

    unsafe fn draw_here(&self, frame: &Frame, into: glow::Texture) -> Result<(), String> {
        let gl = &self.gl;
        let (width, height) = frame.size();
        // SAFETY: as in `draw`.
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            let y = self.plane(frame, 0)?;
            gl.active_texture(glow::TEXTURE1);
            let uv = match self.plane(frame, 1) {
                Ok(uv) => uv,
                Err(why) => {
                    gl.delete_texture(y);
                    return Err(why);
                }
            };
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.target));
            gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(into), 0);
            for what in [glow::BLEND, glow::DEPTH_TEST, glow::SCISSOR_TEST, glow::STENCIL_TEST, glow::CULL_FACE] {
                gl.disable(what);
            }
            gl.color_mask(true, true, true, true);
            gl.viewport(0, 0, width as i32, height as i32);
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vertices));
            let (matrix, zero) = colours(&frame.message);
            gl.uniform_2_i32(self.origin.as_ref(), frame.message.x as i32, frame.message.y as i32);
            gl.uniform_matrix_3_f32_slice(self.to_rgb.as_ref(), false, &matrix);
            gl.uniform_3_f32_slice(self.zero.as_ref(), &zero);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.framebuffer_texture_2d(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, None, 0);
            gl.delete_texture(y);
            gl.delete_texture(uv);
            match gl.get_error() {
                glow::NO_ERROR => Ok(()),
                error => Err(format!("OpenGL error {error:x}")),
            }
        }
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        // SAFETY: ours; without a context that is current these do nothing.
        unsafe {
            self.gl.delete_program(self.program);
            self.gl.delete_vertex_array(self.vertices);
            self.gl.delete_framebuffer(self.target);
        }
    }
}

pub(crate) fn loader(egl: &'static Egl) -> glow::Context {
    // SAFETY: EGL gives OpenGL's calls for the context that is current.
    unsafe { glow::Context::from_loader_function(|name| egl.proc_address(name)) }
}

pub(crate) use egl::{Display, call};
