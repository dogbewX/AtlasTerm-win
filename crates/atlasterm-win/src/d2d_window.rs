//! Pure Win32 window host for the native Direct2D shell (spec 08 §2.1–2.2).
//!
//! * Per-Monitor-V2 DPI awareness, set once per process.
//! * A blocking `GetMessageW` loop: nothing runs (0% CPU/GPU) until a message arrives.
//!   There are no idle timers and no continuous repaint loop; repaints happen only when a
//!   handler asks for one or Windows sends `WM_PAINT`.
//! * Background threads (PTY readers) wake the UI thread through [`WindowWaker`], which
//!   coalesces bursts into at most one pending `WM_ATLAS_WAKE`.
//! * Window events are surfaced to a [`WindowHandler`] supplied by the host.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};

use anyhow::{Context, Result};
use atlasterm_core::ui_kit::{CursorShape, MouseButton, Point};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, ScreenToClient, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
    IsIconic, RegisterClassExW, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, CREATESTRUCTW, CS_DBLCLKS, CW_USEDEFAULT, GWLP_USERDATA, HTCLIENT, IDC_ARROW,
    IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENS, IDC_SIZEWE, MSG, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_RESTORE, SW_SHOW, SW_SHOWMAXIMIZED, WINDOW_EX_STYLE, WM_APP, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED,
    WM_DROPFILES, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN,
    WM_IME_COMPOSITION, WM_IME_STARTCOMPOSITION, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE, WM_SIZE, WM_SYSKEYDOWN, WM_TIMER,
    WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

use crate::d2d_painter::{D2DPainter, FrameResult, DEFAULT_TERMINAL_FONT_SIZE};

/// Posted by [`WindowWaker::wake`] to run queued background work on the UI thread.
pub const WM_ATLAS_WAKE: u32 = WM_APP + 1;

/// Lock-free "one wake in flight" flag shared by [`WindowWaker`] and the window.
#[derive(Debug, Default)]
pub struct WakeFlag(AtomicBool);

impl WakeFlag {
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    /// Returns `true` when the caller must post a wake (no wake was pending).
    pub fn try_arm(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }

    /// Called by the UI thread when it handles `WM_ATLAS_WAKE`.
    pub fn clear(&self) {
        self.0.store(false, Ordering::Release);
    }

    pub fn is_pending(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// `Send + Sync` handle that wakes a window's UI thread from any thread.
#[derive(Debug, Clone)]
pub struct WindowWaker {
    hwnd: isize,
    pending: Arc<WakeFlag>,
    /// Cleared in `WM_NCDESTROY` so a waker that outlives its window never posts to a
    /// recycled `HWND` value.
    alive: Arc<AtomicBool>,
}

impl WindowWaker {
    /// Posts `WM_ATLAS_WAKE` unless one is already pending. Returns whether it posted.
    pub fn wake(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) || !self.pending.try_arm() {
            return false;
        }
        let posted = unsafe {
            PostMessageW(
                HWND(self.hwnd as *mut _),
                WM_ATLAS_WAKE,
                WPARAM(0),
                LPARAM(0),
            )
        };
        if posted.is_err() {
            self.pending.clear();
            return false;
        }
        true
    }
}

/// Keyboard modifier state at the time of an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Events the window forwards to its [`WindowHandler`]. Points are client DIPs.
#[derive(Debug, Clone, PartialEq)]
pub enum WindowEvent {
    /// Client area resized (DIPs).
    Resized {
        width: f32,
        height: f32,
    },
    /// Monitor DPI changed; cell metrics were already recomputed.
    DpiChanged {
        dpi: u32,
    },
    MouseDown {
        button: MouseButton,
        point: Point,
        double: bool,
        modifiers: Modifiers,
    },
    MouseUp {
        button: MouseButton,
        point: Point,
        modifiers: Modifiers,
    },
    MouseMove {
        point: Point,
        modifiers: Modifiers,
    },
    MouseLeave,
    /// Wheel delta in notches (120 = 1.0); positive = away from the user / to the right.
    Wheel {
        delta: f32,
        horizontal: bool,
        point: Point,
        modifiers: Modifiers,
    },
    KeyDown {
        vk: u16,
        modifiers: Modifiers,
        system: bool,
    },
    Char(char),
    /// Text committed by an IME (`GCS_RESULTSTR`), already converted from UTF-16.
    ImeCommit(String),
    /// The user finished an interactive move or resize (`WM_EXITSIZEMOVE`).
    MoveSizeEnd,
    Focus(bool),
    Timer(usize),
    DroppedFiles(Vec<PathBuf>),
    /// Coalesced background wake (see [`WindowWaker`]).
    Wake,
    /// Effective titlebar theme changed (system preference or explicit override).
    ThemeChanged {
        dark: bool,
    },
    /// `WM_COMMAND` from the menu bar or an accelerator: the item id (low word).
    Command(u16),
    /// A private `WM_APP + n` message (n >= 2), e.g. the tray icon callback.
    App {
        msg: u32,
        wparam: usize,
        lparam: isize,
    },
}

/// Lets handlers schedule work on the window without touching raw handles.
pub struct WindowContext {
    hwnd: HWND,
    dpi: u32,
}

impl WindowContext {
    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    pub fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, BOOL(0));
        }
    }

    /// Starts a `WM_TIMER` (e.g. the 1 Hz elapsed tick while agents run, or press-and-hold).
    pub fn set_timer(&self, id: usize, interval_ms: u32) {
        unsafe { SetTimer(self.hwnd, id, interval_ms, None) };
    }

    pub fn kill_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(self.hwnd, id);
        }
    }
}

/// Host-supplied behaviour for a window.
pub trait WindowHandler {
    /// Handles an event; return `true` to request a repaint.
    fn on_event(&mut self, ctx: &WindowContext, event: WindowEvent) -> bool;
    /// Paints a frame. The frame has been cleared to `clear_color()`.
    fn paint(&mut self, painter: &mut D2DPainter);
    /// Cursor to show at a client point (DIPs).
    fn cursor_at(&self, _point: Point) -> CursorShape {
        CursorShape::Arrow
    }
    /// Frame clear colour.
    fn clear_color(&self) -> atlasterm_core::theme::Rgb {
        atlasterm_core::ui_kit::UiPalette::atlas_dark().canvas
    }
    /// The focused pane's text cursor, where the IME composition and candidate popup should
    /// appear. `None` leaves the IME at its default position.
    fn ime_caret(&self) -> Option<crate::ime::ImeCaret> {
        None
    }
    /// Return `false` to veto closing the window.
    fn can_close(&mut self) -> bool {
        true
    }
    /// `WM_DESTROY`: release per-window resources (timers, shared handles).
    fn on_destroy(&mut self) {}
}

/// Titlebar theme selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TitlebarTheme {
    #[default]
    System,
    Dark,
    Light,
}

/// Window creation options.
#[derive(Debug, Clone)]
pub struct WindowConfig {
    /// Win32 window class; each native window kind registers its own (once per process).
    pub class_name: &'static str,
    pub title: String,
    /// Initial client size in DIPs.
    pub width: f32,
    pub height: f32,
    pub theme: TitlebarTheme,
    pub terminal_font_size: f32,
    /// Accept folders/files dropped from Explorer (`WM_DROPFILES`).
    pub accept_files: bool,
    /// Post `WM_QUIT` when this window is destroyed.
    pub quit_on_destroy: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            class_name: DEFAULT_CLASS_NAME,
            title: "AtlasTerm".to_string(),
            width: 1200.0,
            height: 800.0,
            theme: TitlebarTheme::System,
            terminal_font_size: DEFAULT_TERMINAL_FONT_SIZE,
            accept_files: false,
            quit_on_destroy: true,
        }
    }
}

/// Window class used when a [`WindowConfig`] does not name its own.
pub const DEFAULT_CLASS_NAME: &str = "AtlasTermD2DWindow";

/// Sets Per-Monitor-V2 DPI awareness once; `E_ACCESSDENIED` (already set by the
/// manifest or an earlier call) is ignored.
pub fn enable_per_monitor_dpi_awareness() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

/// Reads `HKCU\...\Themes\Personalize\AppsUseLightTheme`; `true` means dark apps.
pub fn system_prefers_dark() -> bool {
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 0
}

/// Resolves the titlebar theme to dark (`true`) or light.
pub fn effective_dark(theme: TitlebarTheme, system_dark: bool) -> bool {
    match theme {
        TitlebarTheme::System => system_dark,
        TitlebarTheme::Dark => true,
        TitlebarTheme::Light => false,
    }
}

fn apply_titlebar(hwnd: HWND, dark: bool) {
    let value = BOOL::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &value as *const BOOL as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

/// Plain per-window bookkeeping. Borrowed only briefly, never across a Win32 call that can
/// re-enter `wnd_proc` or across a handler callback.
struct WindowState {
    config: WindowConfig,
    dpi: u32,
    tracking_leave: bool,
    buttons_down: u32,
    high_surrogate: Option<u16>,
    dark: bool,
}

/// Shared window data. `GWLP_USERDATA` owns one strong `Rc` (released in `WM_NCDESTROY`);
/// every `wnd_proc` invocation holds its own clone, so a nested `WM_NCDESTROY` (e.g. from
/// `DestroyWindow` inside `WM_CLOSE`) can never free data an outer frame still uses. Each
/// part sits in its own `RefCell` and is borrowed with `try_borrow*` so re-entrant
/// messages are dropped or default-handled instead of aliasing a live `&mut`.
struct WindowShared {
    handler: RefCell<Box<dyn WindowHandler>>,
    painter: RefCell<Option<D2DPainter>>,
    state: RefCell<WindowState>,
    pending: Arc<WakeFlag>,
    alive: Arc<AtomicBool>,
}

impl WindowShared {
    /// Runs `f` on the bookkeeping state unless it is already borrowed (re-entrancy).
    fn with_state<R>(&self, f: impl FnOnce(&mut WindowState) -> R) -> Option<R> {
        self.state.try_borrow_mut().ok().map(|mut s| f(&mut s))
    }

    fn dpi(&self) -> u32 {
        self.state.try_borrow().map(|s| s.dpi).unwrap_or(96)
    }

    fn to_dips(&self, x: i32, y: i32) -> Point {
        let scale = self.dpi() as f32 / 96.0;
        Point::new(x as f32 / scale, y as f32 / scale)
    }
}

/// A native top-level window that paints with Direct2D.
pub struct D2DWindow {
    hwnd: HWND,
    shared: Rc<WindowShared>,
}

impl D2DWindow {
    /// Creates the window hidden (call [`D2DWindow::show`] to display it).
    pub fn create(config: WindowConfig, handler: Box<dyn WindowHandler>) -> Result<Self> {
        enable_per_monitor_dpi_awareness();
        let class_name = HSTRING::from(config.class_name);
        register_class(config.class_name, &class_name)?;
        let class = PCWSTR(class_name.as_ptr());
        let title = HSTRING::from(config.title.as_str());
        let accept_files = config.accept_files;
        let (width, height) = (config.width, config.height);
        let font_size = config.terminal_font_size;
        let theme = config.theme;
        let shared = Rc::new(WindowShared {
            handler: RefCell::new(handler),
            painter: RefCell::new(None),
            state: RefCell::new(WindowState {
                config,
                dpi: 96,
                tracking_leave: false,
                buttons_down: 0,
                high_surrogate: None,
                dark: false,
            }),
            pending: Arc::new(WakeFlag::new()),
            alive: Arc::new(AtomicBool::new(true)),
        });
        // Strong reference handed to GWLP_USERDATA in WM_NCCREATE.
        let raw = Rc::into_raw(shared.clone());
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &title,
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width as i32,
                height as i32,
                None,
                None,
                GetModuleHandleW(None)?,
                Some(raw as *const _),
            )
        };
        let hwnd = match hwnd {
            Ok(hwnd) => hwnd,
            Err(e) => {
                // If WM_NCCREATE stored the pointer, WM_NCDESTROY already released it;
                // otherwise reclaim it here.
                if shared.alive.load(Ordering::Acquire) {
                    drop(unsafe { Rc::from_raw(raw) });
                }
                shared.alive.store(false, Ordering::Release);
                return Err(e).context("CreateWindowExW");
            }
        };
        let window = Self { hwnd, shared };
        unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96);
            window.shared.with_state(|s| s.dpi = dpi);
            let scale = dpi as f32 / 96.0;
            // May re-enter wnd_proc (WM_SIZE etc.); no borrows are held here.
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                (width * scale) as i32,
                (height * scale) as i32,
                SWP_NOZORDER | SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
            );
            let painter = match D2DPainter::new(hwnd, dpi as f32, font_size) {
                Ok(painter) => painter,
                Err(e) => {
                    // Don't leak the HWND (and its GWLP_USERDATA reference) on failure.
                    window.destroy();
                    return Err(e);
                }
            };
            *window.shared.painter.borrow_mut() = Some(painter);
            let dark = effective_dark(theme, system_prefers_dark());
            window.shared.with_state(|s| s.dark = dark);
            apply_titlebar(hwnd, dark);
            if accept_files {
                DragAcceptFiles(hwnd, true);
            }
        }
        Ok(window)
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    fn is_alive(&self) -> bool {
        self.shared.alive.load(Ordering::Acquire)
    }

    pub fn show(&self) {
        if self.is_alive() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOW);
            }
        }
    }

    /// Shows the window maximized (restored placement with the maximized flag).
    pub fn show_maximized(&self) {
        if self.is_alive() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWMAXIMIZED);
            }
        }
    }

    pub fn waker(&self) -> WindowWaker {
        WindowWaker {
            hwnd: self.hwnd.0 as isize,
            pending: self.shared.pending.clone(),
            alive: self.shared.alive.clone(),
        }
    }

    pub fn invalidate(&self) {
        if self.is_alive() {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, BOOL(0));
            }
        }
    }

    /// Overrides the titlebar theme (e.g. when the user picks Atlas Light).
    pub fn set_titlebar_theme(&self, theme: TitlebarTheme) {
        if !self.is_alive() {
            return;
        }
        if self.shared.with_state(|s| s.config.theme = theme).is_some() {
            refresh_theme(self.hwnd, &self.shared);
        }
    }

    /// `true` until the window has been destroyed (closed by the user or [`Self::destroy`]).
    pub fn is_open(&self) -> bool {
        self.is_alive()
    }

    /// Shows the window (restoring it if minimized) and brings it to the foreground.
    pub fn raise(&self) {
        if self.is_alive() {
            unsafe {
                if IsIconic(self.hwnd).as_bool() {
                    let _ = ShowWindow(self.hwnd, SW_RESTORE);
                } else {
                    let _ = ShowWindow(self.hwnd, SW_SHOW);
                }
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
    }

    pub fn destroy(&self) {
        if self.is_alive() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// Runs the blocking message loop until `WM_QUIT`; returns the exit code.
pub fn run_message_loop() -> i32 {
    let mut msg = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if result.0 <= 0 {
            return msg.wParam.0 as i32;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Registers `name` (once per process) with the shared Direct2D `wnd_proc`.
fn register_class(name: &'static str, wide: &HSTRING) -> Result<()> {
    static REGISTERED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut registered = REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
    if registered.contains(&name) {
        return Ok(());
    }
    let ok = unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: GetModuleHandleW(None).map(Into::into).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(wide.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc) != 0
    };
    if ok {
        registered.push(name);
        Ok(())
    } else {
        Err(anyhow::anyhow!("RegisterClassExW failed for {name}"))
    }
}

/// Returns a new strong reference to the window's shared data, if it is still attached.
unsafe fn shared_for(hwnd: HWND) -> Option<Rc<WindowShared>> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowShared;
    if ptr.is_null() {
        return None;
    }
    // GWLP_USERDATA holds a strong count, so the allocation is live here.
    Rc::increment_strong_count(ptr);
    Some(Rc::from_raw(ptr))
}

fn modifiers() -> Modifiers {
    unsafe {
        Modifiers {
            ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
            shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
            alt: GetKeyState(VK_MENU.0 as i32) < 0,
        }
    }
}

fn lparam_point(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

fn cursor_id(shape: CursorShape) -> PCWSTR {
    match shape {
        CursorShape::Arrow => IDC_ARROW,
        CursorShape::Hand => IDC_HAND,
        CursorShape::IBeam => IDC_IBEAM,
        CursorShape::ResizeHorizontal => IDC_SIZEWE,
        CursorShape::ResizeVertical => IDC_SIZENS,
        CursorShape::Move => IDC_SIZEALL,
        CursorShape::NotAllowed => IDC_NO,
    }
}

fn button_bit(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 4,
    }
}

/// Forwards an event to the handler. Only the handler is borrowed during the callback, so
/// a handler that triggers a nested message (e.g. destroying the window) cannot alias
/// window state; a nested event arriving while the handler is busy is dropped.
fn dispatch(hwnd: HWND, shared: &WindowShared, event: WindowEvent) {
    let ctx = WindowContext {
        hwnd,
        dpi: shared.dpi(),
    };
    let repaint = match shared.handler.try_borrow_mut() {
        Ok(mut handler) => handler.on_event(&ctx, event),
        Err(_) => false,
    };
    if repaint && shared.alive.load(Ordering::Acquire) {
        ctx.invalidate();
    }
}

fn refresh_theme(hwnd: HWND, shared: &WindowShared) {
    let changed = shared
        .with_state(|s| {
            let dark = effective_dark(s.config.theme, system_prefers_dark());
            let changed = dark != s.dark;
            s.dark = dark;
            changed.then_some(dark)
        })
        .flatten();
    if let Some(dark) = changed {
        apply_titlebar(hwnd, dark);
        dispatch(hwnd, shared, WindowEvent::ThemeChanged { dark });
    }
}

fn paint(hwnd: HWND, shared: &WindowShared) {
    let mut ps = PAINTSTRUCT::default();
    unsafe { BeginPaint(hwnd, &mut ps) };
    let mut recreated = false;
    if let (Ok(mut handler), Ok(mut painter)) = (
        shared.handler.try_borrow_mut(),
        shared.painter.try_borrow_mut(),
    ) {
        let clear = handler.clear_color();
        if let Some(painter) = painter.as_mut() {
            if painter.begin_draw(clear).is_ok() {
                handler.paint(painter);
                recreated = matches!(painter.end_draw(), Ok(FrameResult::TargetRecreated));
            }
        }
    }
    unsafe {
        if recreated {
            let _ = InvalidateRect(hwnd, None, BOOL(0));
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_NCDESTROY {
        let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const WindowShared;
        if !ptr.is_null() {
            // Release the GWLP_USERDATA reference; outer wnd_proc frames keep their own.
            let shared = Rc::from_raw(ptr);
            shared.alive.store(false, Ordering::Release);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let Some(shared) = shared_for(hwnd) else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let shared = &*shared;

    match msg {
        WM_PAINT => {
            paint(hwnd, shared);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let (w, h) = lparam_point(lparam);
            if let Ok(mut painter) = shared.painter.try_borrow_mut() {
                if let Some(painter) = painter.as_mut() {
                    painter.resize(w.max(0) as u32, h.max(0) as u32);
                }
            }
            let size = shared.to_dips(w, h);
            dispatch(
                hwnd,
                shared,
                WindowEvent::Resized {
                    width: size.x,
                    height: size.y,
                },
            );
            let _ = InvalidateRect(hwnd, None, BOOL(0));
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as u32;
            shared.with_state(|s| s.dpi = dpi.max(1));
            if let Ok(mut painter) = shared.painter.try_borrow_mut() {
                if let Some(painter) = painter.as_mut() {
                    let _ = painter.set_dpi(dpi as f32);
                }
            }
            let suggested = *(lparam.0 as *const RECT);
            // Re-enters wnd_proc with WM_SIZE; no borrows are held.
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            dispatch(hwnd, shared, WindowEvent::DpiChanged { dpi });
            let _ = InvalidateRect(hwnd, None, BOOL(0));
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() {
                    let point = shared.to_dips(pt.x, pt.y);
                    let shape = shared.handler.try_borrow().map(|h| h.cursor_at(point));
                    if let Ok(shape) = shape {
                        if let Ok(cursor) = LoadCursorW(None, cursor_id(shape)) {
                            SetCursor(cursor);
                            return LRESULT(1);
                        }
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN
        | WM_MBUTTONDBLCLK => {
            let button = match msg {
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => MouseButton::Left,
                WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => MouseButton::Right,
                _ => MouseButton::Middle,
            };
            let double = matches!(msg, WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK);
            let (x, y) = lparam_point(lparam);
            let first = shared
                .with_state(|s| {
                    let first = s.buttons_down == 0;
                    s.buttons_down |= button_bit(button);
                    first
                })
                .unwrap_or(false);
            if first {
                SetCapture(hwnd);
            }
            let point = shared.to_dips(x, y);
            dispatch(
                hwnd,
                shared,
                WindowEvent::MouseDown {
                    button,
                    point,
                    double,
                    modifiers: modifiers(),
                },
            );
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let button = match msg {
                WM_LBUTTONUP => MouseButton::Left,
                WM_RBUTTONUP => MouseButton::Right,
                _ => MouseButton::Middle,
            };
            let release = shared
                .with_state(|s| {
                    s.buttons_down &= !button_bit(button);
                    s.buttons_down == 0
                })
                .unwrap_or(false);
            if release {
                // Sends WM_CAPTURECHANGED synchronously; no borrows are held.
                let _ = ReleaseCapture();
            }
            let (x, y) = lparam_point(lparam);
            let point = shared.to_dips(x, y);
            dispatch(
                hwnd,
                shared,
                WindowEvent::MouseUp {
                    button,
                    point,
                    modifiers: modifiers(),
                },
            );
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if shared.with_state(|s| !s.tracking_leave).unwrap_or(false) {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let tracking = TrackMouseEvent(&mut tme).is_ok();
                shared.with_state(|s| s.tracking_leave = tracking);
            }
            let (x, y) = lparam_point(lparam);
            let point = shared.to_dips(x, y);
            dispatch(
                hwnd,
                shared,
                WindowEvent::MouseMove {
                    point,
                    modifiers: modifiers(),
                },
            );
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            shared.with_state(|s| s.tracking_leave = false);
            dispatch(hwnd, shared, WindowEvent::MouseLeave);
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let raw = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            let (sx, sy) = lparam_point(lparam);
            let mut pt = POINT { x: sx, y: sy };
            let _ = ScreenToClient(hwnd, &mut pt);
            let point = shared.to_dips(pt.x, pt.y);
            dispatch(
                hwnd,
                shared,
                WindowEvent::Wheel {
                    delta: f32::from(raw) / 120.0,
                    horizontal: msg == WM_MOUSEHWHEEL,
                    point,
                    modifiers: modifiers(),
                },
            );
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let system = msg == WM_SYSKEYDOWN;
            dispatch(
                hwnd,
                shared,
                WindowEvent::KeyDown {
                    vk: wparam.0 as u16,
                    modifiers: modifiers(),
                    system,
                },
            );
            if system {
                // Keep Alt+F4 and the system menu working (re-enters; no borrows held).
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let unit = wparam.0 as u16;
            let ch = shared
                .with_state(|s| {
                    if (0xD800..0xDC00).contains(&unit) {
                        s.high_surrogate = Some(unit);
                        return None;
                    }
                    let units: Vec<u16> = match s.high_surrogate.take() {
                        Some(high) if (0xDC00..0xE000).contains(&unit) => vec![high, unit],
                        _ => vec![unit],
                    };
                    char::decode_utf16(units).next().and_then(|r| r.ok())
                })
                .flatten();
            if let Some(ch) = ch {
                dispatch(hwnd, shared, WindowEvent::Char(ch));
            }
            LRESULT(0)
        }
        WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION => {
            let caret = shared.handler.try_borrow().ok().and_then(|h| h.ime_caret());
            if let Some(caret) = caret {
                crate::ime::set_composition_point(hwnd, caret.to_pixels(shared.dpi()));
            }
            if msg == WM_IME_COMPOSITION {
                if let Some(text) = crate::ime::commit_text(hwnd, lparam) {
                    // Handled here so DefWindowProc does not also post WM_IME_CHARs.
                    dispatch(hwnd, shared, WindowEvent::ImeCommit(text));
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXITSIZEMOVE => {
            dispatch(hwnd, shared, WindowEvent::MoveSizeEnd);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            dispatch(hwnd, shared, WindowEvent::Focus(msg == WM_SETFOCUS));
            LRESULT(0)
        }
        WM_TIMER => {
            dispatch(hwnd, shared, WindowEvent::Timer(wparam.0));
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let written = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..written])));
            }
            DragFinish(hdrop);
            dispatch(hwnd, shared, WindowEvent::DroppedFiles(paths));
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if lparam.0 != 0 {
                let name = PCWSTR(lparam.0 as *const u16)
                    .to_string()
                    .unwrap_or_default();
                if name == "ImmersiveColorSet" {
                    refresh_theme(hwnd, shared);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_COMMAND => {
            // Menu items and accelerators only (lParam = 0); control notifications go default.
            if lparam.0 == 0 {
                dispatch(
                    hwnd,
                    shared,
                    WindowEvent::Command((wparam.0 & 0xFFFF) as u16),
                );
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        m if (WM_ATLAS_WAKE + 1..0xC000).contains(&m) => {
            dispatch(
                hwnd,
                shared,
                WindowEvent::App {
                    msg: m,
                    wparam: wparam.0,
                    lparam: lparam.0,
                },
            );
            LRESULT(0)
        }
        WM_ATLAS_WAKE => {
            shared.pending.clear();
            dispatch(hwnd, shared, WindowEvent::Wake);
            LRESULT(0)
        }
        WM_CLOSE => {
            let close = shared
                .handler
                .try_borrow_mut()
                .map(|mut h| h.can_close())
                .unwrap_or(false);
            if close {
                // Dispatches WM_DESTROY/WM_NCDESTROY synchronously; this frame's `Rc`
                // keeps `shared` alive and no borrows are held.
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Ok(mut handler) = shared.handler.try_borrow_mut() {
                handler.on_destroy();
            }
            let quit = shared
                .state
                .try_borrow()
                .map(|s| s.config.quit_on_destroy)
                .unwrap_or(true);
            if quit {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Client size of a window in DIPs.
pub fn client_size_dips(hwnd: isize) -> Option<(f32, f32)> {
    let hwnd = HWND(hwnd as *mut _);
    let mut rc = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rc) }.ok()?;
    let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
    Some((
        (rc.right - rc.left) as f32 / scale,
        (rc.bottom - rc.top) as f32 / scale,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_flag_posts_at_most_once_until_cleared() {
        let flag = WakeFlag::new();
        assert!(flag.try_arm());
        for _ in 0..100 {
            assert!(!flag.try_arm());
        }
        assert!(flag.is_pending());
        flag.clear();
        assert!(!flag.is_pending());
        assert!(flag.try_arm());
    }

    #[test]
    fn wake_flag_coalesces_across_threads() {
        let flag = Arc::new(WakeFlag::new());
        let posts: usize = (0..8)
            .map(|_| {
                let flag = flag.clone();
                std::thread::spawn(move || (0..1000).filter(|_| flag.try_arm()).count())
            })
            .map(|h| h.join().unwrap())
            .sum();
        assert_eq!(posts, 1);
    }

    #[test]
    fn waker_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<WindowWaker>();
    }

    #[test]
    fn effective_theme_resolution() {
        assert!(effective_dark(TitlebarTheme::System, true));
        assert!(!effective_dark(TitlebarTheme::System, false));
        assert!(effective_dark(TitlebarTheme::Dark, false));
        assert!(!effective_dark(TitlebarTheme::Light, true));
    }

    #[test]
    fn lparam_point_sign_extends() {
        let lp = LPARAM(((0xFFFEu32 << 16) | 0xFFFFu32) as isize);
        assert_eq!(lparam_point(lp), (-1, -2));
    }

    struct DestroyOnWake {
        events: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl WindowHandler for DestroyOnWake {
        fn on_event(&mut self, ctx: &WindowContext, event: WindowEvent) -> bool {
            self.events.set(self.events.get() + 1);
            if event == WindowEvent::Wake {
                // Re-enters wnd_proc (WM_DESTROY / WM_NCDESTROY) while dispatching.
                unsafe {
                    let _ = DestroyWindow(HWND(ctx.hwnd() as *mut _));
                }
            }
            true
        }

        fn paint(&mut self, _painter: &mut D2DPainter) {}
    }

    fn hidden_window(events: &std::rc::Rc<std::cell::Cell<usize>>) -> D2DWindow {
        let config = WindowConfig {
            quit_on_destroy: false,
            ..WindowConfig::default()
        };
        let handler = Box::new(DestroyOnWake {
            events: events.clone(),
        });
        D2DWindow::create(config, handler).expect("create hidden window")
    }

    #[test]
    fn close_destroys_window_reentrantly_without_freeing_live_state() {
        use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SendMessageW};
        let events = std::rc::Rc::new(std::cell::Cell::new(0));
        let window = hidden_window(&events);
        let hwnd = HWND(window.hwnd() as *mut _);
        let waker = window.waker();
        // WM_CLOSE -> DestroyWindow -> WM_NCDESTROY runs inside the WM_CLOSE frame.
        unsafe { SendMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) };
        assert!(!unsafe { IsWindow(hwnd) }.as_bool());
        assert!(!window.is_alive());
        assert!(!waker.wake(), "waker must not post to a destroyed HWND");
        // Methods on the stale handle are no-ops.
        window.invalidate();
        window.set_titlebar_theme(TitlebarTheme::Dark);
        window.destroy();
    }

    #[test]
    fn handler_can_destroy_window_during_dispatch() {
        use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SendMessageW};
        let events = std::rc::Rc::new(std::cell::Cell::new(0));
        let window = hidden_window(&events);
        let hwnd = HWND(window.hwnd() as *mut _);
        let before = events.get();
        unsafe { SendMessageW(hwnd, WM_ATLAS_WAKE, WPARAM(0), LPARAM(0)) };
        assert!(!unsafe { IsWindow(hwnd) }.as_bool());
        assert!(!window.is_alive());
        // Nested Focus/other events while the handler is busy are dropped, not aliased.
        assert!(events.get() > before);
    }

    #[test]
    fn wake_message_is_wm_app_plus_one() {
        assert_eq!(WM_ATLAS_WAKE, WM_APP + 1);
    }
}
