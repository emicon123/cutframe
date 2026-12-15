//! A plain Win32 child window that the engine renders the preview into.
//!
//! It is a sibling of the WebView2 controller inside the main window and sits on top of it in
//! z-order, so it covers the preview rectangle reported by the UI. The DOM cannot draw over it.
//!
//! It also takes the mouse over the preview (ADR-0005 amendment 2026-12-15): WebView2's input
//! window lives in another process, so input cannot fall through to it. The window procedure
//! maps each mouse message to a `preview-pointer` event, captures the mouse while a button is
//! held, and shows the cursor the UI asked for (`set_preview_cursor`). It never takes keyboard
//! focus and never hit-tests.

use std::num::NonZeroIsize;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};

use raw_window_handle::{
    HasWindowHandle, RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_specta::Event;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH, ScreenToClient};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU,
    VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, GetCursorPos, HTCLIENT, HWND_TOP, IDC_ARROW,
    IDC_CROSS, IDC_HAND, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE,
    LoadCursorW, RegisterClassW, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SetCursor, SetWindowPos,
    ShowWindow, WHEEL_DELTA, WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_ERASEBKGND, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSW,
    WS_CHILD, WS_CLIPSIBLINGS, WindowFromPoint,
};
use windows::core::{PCWSTR, w};

use crate::ipc::events::PreviewPointer;
use crate::ipc::types::{PreviewCursor, PreviewPointerKind, PreviewRect};

/// Emits `preview-pointer`; set once when the window is created.
static APP: OnceLock<AppHandle> = OnceLock::new();
/// The preview window's HWND (0 before it exists), for `apply_cursor`.
static PREVIEW_HWND: AtomicIsize = AtomicIsize::new(0);
/// The cursor of `set_preview_cursor`, as an index into [`CURSORS`].
static CURSOR: AtomicU8 = AtomicU8::new(PreviewCursor::Default as u8);
/// The window procedure holds the mouse capture. Cleared before its own `ReleaseCapture`, so only
/// a capture lost otherwise reports `cancel`.
static CAPTURING: AtomicBool = AtomicBool::new(false);
/// A left double click was pressed: its `up` is followed by `dblclick`.
static DBLCLICK_PENDING: AtomicBool = AtomicBool::new(false);

/// The child window's HWND, stored as an integer so it can be copied to the main thread.
#[derive(Debug, Clone, Copy)]
pub struct ChildWindow {
    hwnd: NonZeroIsize,
}

#[derive(Debug, thiserror::Error)]
pub enum ChildWindowError {
    #[error("main window has no Win32 handle: {0}")]
    Handle(String),
    #[error("Win32 error: {0}")]
    Win32(#[from] windows::core::Error),
}

pub fn raw_display_handle() -> RawDisplayHandle {
    RawDisplayHandle::Windows(WindowsDisplayHandle::new())
}

impl ChildWindow {
    /// Creates a hidden child window of `main`. Must run on the main thread.
    pub fn create(main: &WebviewWindow) -> Result<Self, ChildWindowError> {
        let parent = match main
            .window_handle()
            .map_err(|e| ChildWindowError::Handle(e.to_string()))?
            .as_raw()
        {
            RawWindowHandle::Win32(handle) => HWND(handle.hwnd.get() as *mut _),
            other => {
                return Err(ChildWindowError::Handle(format!(
                    "unexpected handle {other:?}"
                )));
            }
        };

        let class = w!("CutframePreview");
        // SAFETY: plain Win32 calls with valid arguments; `wndproc` matches the WNDPROC signature.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            let class_def = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: class,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                ..Default::default()
            };
            // Returns 0 if the class already exists, which is fine.
            RegisterClassW(&class_def);
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!("Preview"),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                Some(parent),
                None,
                Some(instance.into()),
                None,
            )?
        };
        let hwnd = NonZeroIsize::new(hwnd.0 as isize)
            .ok_or_else(|| ChildWindowError::Handle("null HWND".into()))?;
        let _ = APP.set(main.app_handle().clone());
        PREVIEW_HWND.store(hwnd.get(), Ordering::Relaxed);
        Ok(Self { hwnd })
    }

    /// Tests of `AppState` only: a value that names no window. Never pass it to Win32 (no
    /// `set_rect`, `set_visible` or `raw_window_handle`).
    #[cfg(test)]
    pub fn detached() -> Self {
        Self {
            hwnd: NonZeroIsize::MAX,
        }
    }

    pub fn raw_window_handle(&self) -> RawWindowHandle {
        RawWindowHandle::Win32(Win32WindowHandle::new(self.hwnd))
    }

    /// Moves the window over `rect` and keeps it on top. Never changes its visibility: only
    /// [`Self::set_visible`] does, so a resize cannot show a preview the UI has hidden
    /// (ADR-0005 §3). Call on the main thread.
    pub fn set_rect(self, rect: PreviewRect) {
        let width = i32::try_from(rect.width).unwrap_or(i32::MAX);
        let height = i32::try_from(rect.height).unwrap_or(i32::MAX);
        // SAFETY: `hwnd` is a live child window created by `create`.
        let result = unsafe {
            SetWindowPos(
                self.hwnd(),
                Some(HWND_TOP),
                rect.x,
                rect.y,
                width,
                height,
                SWP_NOACTIVATE,
            )
        };
        if let Err(err) = result {
            tracing::error!(%err, "SetWindowPos failed for the preview window");
        }
    }

    /// Call on the main thread. Hiding releases a held mouse capture, which reports `cancel`.
    pub fn set_visible(self, visible: bool) {
        // SAFETY: `hwnd` is a live child window created by `create`.
        unsafe {
            if !visible && GetCapture() == self.hwnd() {
                let _ = ReleaseCapture();
            }
            let _ = ShowWindow(self.hwnd(), if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }

    fn hwnd(self) -> HWND {
        HWND(self.hwnd.get() as *mut _)
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The GPU paints every pixel; skip GDI background erasing to avoid flicker.
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN
        | WM_MBUTTONUP | WM_MBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK
        | WM_MOUSEWHEEL => {
            on_mouse(hwnd, msg, wparam, lparam);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if CAPTURING.swap(false, Ordering::Relaxed) {
                DBLCLICK_PENDING.store(false, Ordering::Relaxed);
                emit(cancel_event(hwnd));
            }
            LRESULT(0)
        }
        // The low word of `lparam` is the hit-test code.
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            show_cursor();
            LRESULT(1)
        }
        // SAFETY: forwarding the unmodified message to the default window procedure.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// One mouse message: emits its event(s) and takes or releases the capture.
fn on_mouse(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) {
    let (mut x, mut y) = lparam_point(lparam.0);
    if msg == WM_MOUSEWHEEL {
        // The wheel carries screen coordinates.
        let mut point = POINT { x, y };
        // SAFETY: `hwnd` is this window; `point` is a valid POINT.
        let _ = unsafe { ScreenToClient(hwnd, &mut point) };
        (x, y) = (point.x, point.y);
    }
    let Some(event) = pointer_event(msg, wparam.0, x, y, extra_keys()) else {
        return;
    };
    match event.kind {
        PreviewPointerKind::Down => {
            if msg == WM_LBUTTONDBLCLK {
                DBLCLICK_PENDING.store(true, Ordering::Relaxed);
            }
            if !CAPTURING.swap(true, Ordering::Relaxed) {
                // SAFETY: `hwnd` is this window, on its own thread.
                unsafe { SetCapture(hwnd) };
            }
            emit(event);
        }
        PreviewPointerKind::Up => {
            emit(event);
            if msg == WM_LBUTTONUP && DBLCLICK_PENDING.swap(false, Ordering::Relaxed) {
                emit(PreviewPointer {
                    kind: PreviewPointerKind::Dblclick,
                    ..event
                });
            }
            // Cleared first: this release must not report `cancel`.
            if event.buttons == 0 && CAPTURING.swap(false, Ordering::Relaxed) {
                // SAFETY: plain Win32 call.
                let _ = unsafe { ReleaseCapture() };
            }
        }
        _ => emit(event),
    }
}

fn emit(event: PreviewPointer) {
    if let Some(app) = APP.get()
        && let Err(err) = event.emit(app)
    {
        tracing::warn!(%err, "cannot emit preview-pointer");
    }
}

/// `cancel` at the mouse's current position.
fn cancel_event(hwnd: HWND) -> PreviewPointer {
    let mut point = POINT::default();
    // SAFETY: `point` is a valid POINT; `hwnd` is this window.
    unsafe {
        if GetCursorPos(&mut point).is_ok() {
            let _ = ScreenToClient(hwnd, &mut point);
        }
    }
    let keys = extra_keys();
    PreviewPointer {
        kind: PreviewPointerKind::Cancel,
        x: point.x,
        y: point.y,
        button: 0,
        buttons: 0,
        ctrl: key_down(VK_CONTROL),
        shift: key_down(VK_SHIFT),
        alt: keys.alt,
        meta: keys.meta,
        delta_y: 0.0,
    }
}

fn key_down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: plain Win32 call; the high bit of the result is "down".
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

/// The modifiers a mouse message's `wParam` lacks.
fn extra_keys() -> ExtraKeys {
    ExtraKeys {
        alt: key_down(VK_MENU),
        meta: key_down(VK_LWIN) || key_down(VK_RWIN),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ExtraKeys {
    alt: bool,
    meta: bool,
}

// The key-state flags in the low word of a mouse message's `wParam` (`MK_*`).
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;
const MK_MBUTTON: usize = 0x0010;

/// The client point in a mouse message's `lParam`, signed like `GET_X_LPARAM` / `GET_Y_LPARAM`
/// (negative to the left of or above the window while the mouse is captured).
fn lparam_point(lparam: isize) -> (i32, i32) {
    let x = lparam as u16 as i16;
    let y = (lparam >> 16) as u16 as i16;
    (i32::from(x), i32::from(y))
}

/// The event of a mouse message at `(x, y)` (client pixels; for the wheel already converted from
/// screen coordinates). A double click of the left button is its `down` (the window procedure
/// adds the `dblclick` after the `up`); those of the other buttons are a plain `down`. `None` for
/// other messages.
fn pointer_event(
    msg: u32,
    wparam: usize,
    x: i32,
    y: i32,
    keys: ExtraKeys,
) -> Option<PreviewPointer> {
    use PreviewPointerKind::{Down, Move, Up, Wheel};
    let (kind, button) = match msg {
        WM_MOUSEMOVE => (Move, 0),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => (Down, 0),
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => (Down, 1),
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => (Down, 2),
        WM_LBUTTONUP => (Up, 0),
        WM_MBUTTONUP => (Up, 1),
        WM_RBUTTONUP => (Up, 2),
        WM_MOUSEWHEEL => (Wheel, 0),
        _ => return None,
    };
    let state = wparam & 0xFFFF;
    let delta_y = if kind == Wheel {
        // Positive rotates away from the user, which scrolls up: the DOM sign is the opposite.
        let notches = (wparam >> 16) as u16 as i16;
        -f64::from(notches) * 100.0 / f64::from(WHEEL_DELTA)
    } else {
        0.0
    };
    let mut buttons = 0;
    for (flag, dom) in [(MK_LBUTTON, 1), (MK_RBUTTON, 2), (MK_MBUTTON, 4)] {
        if state & flag != 0 {
            buttons |= dom;
        }
    }
    Some(PreviewPointer {
        kind,
        x,
        y,
        button,
        buttons,
        ctrl: state & MK_CONTROL != 0,
        shift: state & MK_SHIFT != 0,
        alt: keys.alt,
        meta: keys.meta,
        delta_y,
    })
}

/// Every cursor, indexed by its discriminant (the value stored in [`CURSOR`]).
const CURSORS: [PreviewCursor; 11] = [
    PreviewCursor::Default,
    PreviewCursor::Move,
    PreviewCursor::Crosshair,
    PreviewCursor::Grab,
    PreviewCursor::Grabbing,
    PreviewCursor::EwResize,
    PreviewCursor::NsResize,
    PreviewCursor::NwseResize,
    PreviewCursor::NeswResize,
    PreviewCursor::Rotate,
    PreviewCursor::NotAllowed,
];

/// The system cursor shown for `cursor` (no custom cursor resources).
fn cursor_id(cursor: PreviewCursor) -> PCWSTR {
    match cursor {
        PreviewCursor::Default => IDC_ARROW,
        PreviewCursor::Move | PreviewCursor::Grabbing => IDC_SIZEALL,
        PreviewCursor::Crosshair | PreviewCursor::Rotate => IDC_CROSS,
        PreviewCursor::Grab => IDC_HAND,
        PreviewCursor::EwResize => IDC_SIZEWE,
        PreviewCursor::NsResize => IDC_SIZENS,
        PreviewCursor::NwseResize => IDC_SIZENWSE,
        PreviewCursor::NeswResize => IDC_SIZENESW,
        PreviewCursor::NotAllowed => IDC_NO,
    }
}

/// Stores the cursor of `set_preview_cursor`; any thread.
pub fn store_cursor(cursor: PreviewCursor) {
    CURSOR.store(cursor as u8, Ordering::Relaxed);
}

fn stored_cursor() -> PreviewCursor {
    CURSORS
        .get(usize::from(CURSOR.load(Ordering::Relaxed)))
        .copied()
        .unwrap_or_default()
}

/// Shows the stored cursor now if the mouse is over the preview window or captured by it.
/// Call on the main thread.
pub fn apply_cursor() {
    let hwnd = PREVIEW_HWND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    let hwnd = HWND(hwnd as *mut _);
    let mut point = POINT::default();
    // SAFETY: plain Win32 calls with a valid POINT.
    let ours = unsafe {
        (GetCursorPos(&mut point).is_ok() && WindowFromPoint(point) == hwnd) || GetCapture() == hwnd
    };
    if ours {
        show_cursor();
    }
}

fn show_cursor() {
    // SAFETY: loading a shared system cursor and setting it; plain Win32 calls.
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, cursor_id(stored_cursor())) {
            SetCursor(Some(cursor));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_KEYS: ExtraKeys = ExtraKeys {
        alt: false,
        meta: false,
    };

    fn lparam(x: i16, y: i16) -> isize {
        ((y as u16 as isize) << 16) | x as u16 as isize
    }

    #[test]
    fn lparam_points_are_signed() {
        assert_eq!(lparam_point(lparam(12, 34)), (12, 34));
        assert_eq!(lparam_point(lparam(-5, -300)), (-5, -300));
        assert_eq!(lparam_point(lparam(i16::MAX, i16::MIN)), (32767, -32768));
    }

    #[test]
    fn buttons_map_to_dom_numbers() {
        let cases = [
            (WM_LBUTTONDOWN, MK_LBUTTON, PreviewPointerKind::Down, 0, 1),
            (WM_MBUTTONDOWN, MK_MBUTTON, PreviewPointerKind::Down, 1, 4),
            (WM_RBUTTONDOWN, MK_RBUTTON, PreviewPointerKind::Down, 2, 2),
            (WM_LBUTTONDBLCLK, MK_LBUTTON, PreviewPointerKind::Down, 0, 1),
            (WM_RBUTTONDBLCLK, MK_RBUTTON, PreviewPointerKind::Down, 2, 2),
            (WM_LBUTTONUP, MK_RBUTTON, PreviewPointerKind::Up, 0, 2),
            (WM_MBUTTONUP, 0, PreviewPointerKind::Up, 1, 0),
            (WM_RBUTTONUP, 0, PreviewPointerKind::Up, 2, 0),
            (
                WM_MOUSEMOVE,
                MK_LBUTTON | MK_RBUTTON | MK_MBUTTON,
                PreviewPointerKind::Move,
                0,
                7,
            ),
        ];
        for (msg, state, kind, button, buttons) in cases {
            let event = pointer_event(msg, state, 3, 4, NO_KEYS).unwrap();
            assert_eq!(
                (event.kind, event.button, event.buttons),
                (kind, button, buttons),
                "message {msg:#x}"
            );
            assert_eq!((event.x, event.y, event.delta_y), (3, 4, 0.0));
        }
    }

    #[test]
    fn modifiers_come_from_wparam_and_key_state() {
        let event = pointer_event(
            WM_MOUSEMOVE,
            MK_CONTROL | MK_SHIFT,
            0,
            0,
            ExtraKeys {
                alt: true,
                meta: false,
            },
        )
        .unwrap();
        assert!(event.ctrl && event.shift && event.alt && !event.meta);
        let event = pointer_event(
            WM_MOUSEMOVE,
            0,
            0,
            0,
            ExtraKeys {
                alt: false,
                meta: true,
            },
        )
        .unwrap();
        assert!(!event.ctrl && !event.shift && !event.alt && event.meta);
    }

    #[test]
    fn wheel_uses_the_dom_sign_and_scale() {
        let wheel = |delta: i16, state: usize| {
            let wparam = ((delta as u16 as usize) << 16) | state;
            pointer_event(WM_MOUSEWHEEL, wparam, 0, 0, NO_KEYS).unwrap()
        };
        // Away from the user (positive) scrolls up: negative `deltaY`.
        assert_eq!(wheel(120, 0).delta_y, -100.0);
        assert_eq!(wheel(-120, 0).delta_y, 100.0);
        assert_eq!(wheel(-240, 0).delta_y, 200.0);
        assert_eq!(wheel(-60, 0).delta_y, 50.0);
        let zoom = wheel(120, MK_CONTROL);
        assert_eq!(zoom.kind, PreviewPointerKind::Wheel);
        assert!(zoom.ctrl);
        assert_eq!((zoom.button, zoom.buttons), (0, 0));
    }

    #[test]
    fn other_messages_are_not_pointer_events() {
        for msg in [WM_ERASEBKGND, WM_SETCURSOR, WM_CAPTURECHANGED] {
            assert_eq!(pointer_event(msg, 0, 0, 0, NO_KEYS), None);
        }
    }

    #[test]
    fn cursor_table_matches_discriminants() {
        for (index, cursor) in CURSORS.iter().enumerate() {
            assert_eq!(*cursor as usize, index);
        }
        assert_eq!(PreviewCursor::default(), PreviewCursor::Default);
    }

    #[test]
    fn cursors_map_to_system_cursors() {
        let expected = [
            (PreviewCursor::Default, IDC_ARROW),
            (PreviewCursor::Move, IDC_SIZEALL),
            (PreviewCursor::Crosshair, IDC_CROSS),
            (PreviewCursor::Grab, IDC_HAND),
            (PreviewCursor::Grabbing, IDC_SIZEALL),
            (PreviewCursor::EwResize, IDC_SIZEWE),
            (PreviewCursor::NsResize, IDC_SIZENS),
            (PreviewCursor::NwseResize, IDC_SIZENWSE),
            (PreviewCursor::NeswResize, IDC_SIZENESW),
            (PreviewCursor::Rotate, IDC_CROSS),
            (PreviewCursor::NotAllowed, IDC_NO),
        ];
        assert_eq!(expected.len(), CURSORS.len());
        for (cursor, id) in expected {
            assert_eq!(cursor_id(cursor), id, "{cursor:?}");
        }
    }
}
