//! The few calls of EGL that bring a DMA-BUF into OpenGL, from the libEGL the engine draws with.

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

pub type Display = *mut c_void;
pub type Image = *mut c_void;
type Int = i32;

pub const EXTENSIONS: Int = 0x3055;
const DEVICE_EXT: Int = 0x322C;
const DRM_DEVICE_FILE_EXT: Int = 0x3233;
const DRM_RENDER_NODE_FILE_EXT: Int = 0x3377;

pub struct Egl {
    pub get_proc_address: unsafe extern "C" fn(*const c_char) -> *const c_void,
    pub get_current_display: unsafe extern "C" fn() -> Display,
    pub query_string: unsafe extern "C" fn(Display, Int) -> *const c_char,
    pub create_image: unsafe extern "C" fn(Display, *mut c_void, u32, *mut c_void, *const Int) -> Image,
    pub destroy_image: unsafe extern "C" fn(Display, Image) -> u32,
    pub image_target_texture: unsafe extern "C" fn(u32, Image),
}

impl Egl {
    /// `None` without the library, or one that lacks a call.
    pub fn get() -> Option<&'static Self> {
        static EGL: OnceLock<Option<Egl>> = OnceLock::new();
        EGL.get_or_init(|| {
            // SAFETY: the system's own library; it stays loaded, and the types are its headers'.
            unsafe {
                let library = libloading::Library::new("libEGL.so.1").ok()?;
                let get_proc_address = *library.get::<unsafe extern "C" fn(*const c_char) -> *const c_void>(b"eglGetProcAddress\0").ok()?;
                let egl = Egl {
                    get_proc_address,
                    get_current_display: *library.get(b"eglGetCurrentDisplay\0").ok()?,
                    query_string: *library.get(b"eglQueryString\0").ok()?,
                    create_image: call(get_proc_address, c"eglCreateImageKHR")?,
                    destroy_image: call(get_proc_address, c"eglDestroyImageKHR")?,
                    image_target_texture: call(get_proc_address, c"glEGLImageTargetTexture2DOES")?,
                };
                std::mem::forget(library);
                Some(egl)
            }
        })
        .as_ref()
    }

    pub fn proc_address(&self, name: &str) -> *const c_void {
        // SAFETY: a name, ended by its zero.
        CString::new(name).map_or(std::ptr::null(), |name| unsafe { (self.get_proc_address)(name.as_ptr()) })
    }

    pub fn has(&self, display: Display, extension: &str) -> bool {
        // SAFETY: a display that is current or null, which is asked too.
        let all = unsafe { text((self.query_string)(display, EXTENSIONS)) };
        all.is_some_and(|all| all.split(' ').any(|one| one == extension))
    }

    /// The card a display draws with, as a decoder opens it: `/dev/dri/renderD128`.
    pub fn render_node(&self, display: Display) -> Option<PathBuf> {
        // SAFETY: the types are those of the extensions' headers.
        let file = unsafe {
            let attribute: unsafe extern "C" fn(Display, Int, *mut isize) -> u32 =
                call(self.get_proc_address, c"eglQueryDisplayAttribEXT")?;
            let device_text: unsafe extern "C" fn(*mut c_void, Int) -> *const c_char =
                call(self.get_proc_address, c"eglQueryDeviceStringEXT")?;
            let mut device = 0isize;
            if attribute(display, DEVICE_EXT, &raw mut device) == 0 || device == 0 {
                return None;
            }
            let device = device as *mut c_void;
            let extensions = text(device_text(device, EXTENSIONS)).unwrap_or_default();
            let of = |name| if extensions.split(' ').any(|one| one == name) { Some(()) } else { None };
            let render = of("EGL_EXT_device_drm_render_node").and_then(|()| text(device_text(device, DRM_RENDER_NODE_FILE_EXT)));
            render.or_else(|| of("EGL_EXT_device_drm").and_then(|()| text(device_text(device, DRM_DEVICE_FILE_EXT))))?
        };
        let file = PathBuf::from(file);
        if file.file_name()?.to_str()?.starts_with("renderD") {
            return Some(file);
        }
        // The card's other name.
        let beside = PathBuf::from("/sys/class/drm").join(file.file_name()?).join("device/drm");
        let name = std::fs::read_dir(beside).ok()?.flatten().map(|e| e.file_name()).find(|name| name.to_string_lossy().starts_with("renderD"))?;
        Some(PathBuf::from("/dev/dri").join(name))
    }
}

unsafe fn text(from: *const c_char) -> Option<String> {
    // SAFETY: EGL's strings are the library's, and end with a zero.
    (!from.is_null()).then(|| unsafe { CStr::from_ptr(from) }.to_string_lossy().into_owned())
}

/// A call by its name, as `F`, a function's pointer.
pub unsafe fn call<F>(get_proc_address: unsafe extern "C" fn(*const c_char) -> *const c_void, name: &CStr) -> Option<F> {
    // SAFETY: the caller says what it is; both are a pointer big.
    unsafe {
        let found = get_proc_address(name.as_ptr());
        assert_eq!(size_of::<F>(), size_of_val(&found));
        (!found.is_null()).then(|| std::mem::transmute_copy(&found))
    }
}
