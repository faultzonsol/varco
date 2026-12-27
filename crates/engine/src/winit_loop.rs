//! Linux and Windows: winit's event loop, and a hidden window that Servo's GL is made with.

use winit::application::ApplicationHandler;
use winit::error::EventLoopError;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};

use servo::WindowRenderingContext;

use crate::engine::{App, Wake};

/// What the app and Servo's threads wake the engine's thread with.
pub(crate) type Proxy = EventLoopProxy<Wake>;

pub(crate) fn event_loop() -> Result<(EventLoop<Wake>, Proxy), EventLoopError> {
    let mut builder = EventLoop::<Wake>::with_user_event();
    // the app owns the main thread.
    #[cfg(unix)]
    {
        use winit::platform::wayland::EventLoopBuilderExtWayland;
        use winit::platform::x11::EventLoopBuilderExtX11;
        EventLoopBuilderExtX11::with_any_thread(&mut builder, true);
        EventLoopBuilderExtWayland::with_any_thread(&mut builder, true);
        // The GL window must stay hidden, and Wayland has no hidden windows:
        // winit maps it anyway and the desktop shows it as a second app.
        // Under X11 (XWayland too) an unmapped window is invisible, and the
        // pixels reach the app all the same, so X11 wins whenever there is
        // one.
        if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) {
            builder.with_x11();
        }
    }
    #[cfg(windows)]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        builder.with_any_thread(true);
    }
    let event_loop = builder.build()?;
    #[cfg(windows)]
    hide_message_window();
    let proxy = event_loop.create_proxy();
    Ok((event_loop, proxy))
}

pub(crate) fn run(event_loop: EventLoop<Wake>, app: &mut App) -> Result<(), EventLoopError> {
    event_loop.run_app(app)
}

/// winit gets its messages through a window that nobody sees but that Windows calls visible: a
/// program that asks this one to close could pick it, and the engine would hear nothing any more,
/// not even that the app ends.
#[cfg(windows)]
fn hide_message_window() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowPos,
    };
    use windows_sys::core::BOOL;

    unsafe extern "system" fn hide(window: HWND, _: LPARAM) -> BOOL {
        let only_hide =
            SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
        // SAFETY: a window of this thread, that Windows has just given.
        unsafe { SetWindowPos(window, std::ptr::null_mut(), 0, 0, 0, 0, only_hide) };
        1
    }
    // SAFETY: `hide` lives as long as the program. This thread has only winit's windows.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(hide), 0) };
}

/// The hidden window, for the monitor it sits on. Servo's GL needs it as long as it runs.
pub(crate) struct Screen(Window);

impl Screen {
    /// The monitor's size in device pixels, for the pages' `screen`.
    pub(crate) fn size(&self) -> Option<(i32, i32)> {
        self.0
            .current_monitor()
            .or_else(|| self.0.primary_monitor())
            .map(|m| m.size())
            .filter(|s| s.width > 0 && s.height > 0)
            .map(|s| (s.width as i32, s.height as i32))
    }
}

fn gl(event_loop: &ActiveEventLoop) -> Result<(WindowRenderingContext, Screen), String> {
    let window = event_loop
        .create_window(
            Window::default_attributes()
                .with_visible(false)
                .with_inner_size(winit::dpi::PhysicalSize::new(64, 64)),
        )
        .map_err(|e| format!("The browser can't open its GL window: {e}"))?;
    let display = event_loop
        .display_handle()
        .map_err(|e| format!("The browser can't reach the display: {e}"))?;
    let handle = window
        .window_handle()
        .map_err(|e| format!("The browser can't reach its GL window: {e}"))?;
    let gl = WindowRenderingContext::new(display, handle, dpi::PhysicalSize::new(64, 64))
        .map_err(|e| format!("The browser has no GL: {e:?}"))?;
    Ok((gl, Screen(window)))
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.start(|| gl(event_loop)) {
            event_loop.exit();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, wake: Wake) {
        if !self.wake(wake) {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(match self.rest() {
            Some(next) => ControlFlow::WaitUntil(next),
            None => ControlFlow::Wait,
        });
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}
