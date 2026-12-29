//! Native Windows system tray icon and close-to-tray support.
//!
//! The tray icon reuses the embedded `rabby-gui.exe` icon resource (id `1`,
//! the same multi-size ICO used by GPUI for the window/taskbar icon); no
//! external `.ico` file is needed at runtime. A dedicated `rabby-tray`
//! thread owns a hidden Win32 message window and pumps its message loop, while
//! user actions (show window / quit) are forwarded to the GPUI main thread
//! over a `tokio::sync::mpsc` channel. Non-Windows builds keep the pure
//! close-behaviour decision and provide a stub so the crate stays portable.

use crate::settings_config::CloseBehavior;

/// Tray tooltip: brand display name (single source `rabby_brand`).
pub const TOOLTIP: &str = rabby_brand::DISPLAY_NAME;

/// Localized tray context-menu labels (kept in the main thread's i18n locale
/// and pushed to the tray thread whenever the locale changes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLabels {
    pub show_window: String,
    pub quit_app: String,
}

impl Default for TrayLabels {
    fn default() -> Self {
        Self {
            show_window: "Show main window".to_string(),
            quit_app: format!("Quit {}", rabby_brand::DISPLAY_NAME),
        }
    }
}

/// Events delivered from the tray thread to the GPUI main thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// Left click/double click or "Show main window" menu entry.
    ShowMainWindow,
    /// "Quit Rabby" menu entry: shut down tray + GUI process (Core stays up).
    Quit,
}

/// Whether a main-window close request should hide the window to the tray
/// instead of closing the app. `exit` always closes; `tray` only hides when a
/// tray icon is actually available (otherwise closing would strand the app).
pub fn should_hide_on_close(behavior: CloseBehavior, tray_available: bool) -> bool {
    behavior == CloseBehavior::Tray && tray_available
}

/// Whether this platform supports the native system tray.
pub fn is_supported() -> bool {
    cfg!(windows)
}

/// Native HWND of a GPUI window on Windows (used to hide/restore the same
/// window without recreating GPUI state).
pub fn native_window_id(window: &gpui::Window) -> Option<isize> {
    #[cfg(windows)]
    {
        use raw_window_handle::RawWindowHandle;
        // Call the trait method explicitly: `Window::window_handle` is an
        // inherent GPUI method returning `AnyWindowHandle`.
        let handle = raw_window_handle::HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(hwnd) => Some(hwnd.hwnd.get()),
            _ => None,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

/// Hide the main window (removes it from the taskbar while keeping the GPUI
/// window, event loop and sessions alive).
pub fn hide_window(native_window_id: isize) {
    #[cfg(windows)]
    win::hide_window(native_window_id);
    #[cfg(not(windows))]
    let _ = native_window_id;
}

/// Restore and foreground the main window (idempotent).
pub fn show_window(native_window_id: isize) {
    #[cfg(windows)]
    win::show_window(native_window_id);
    #[cfg(not(windows))]
    let _ = native_window_id;
}

/// Owns the tray thread and its hidden message window. Dropping it removes
/// the tray icon and stops the tray thread (idempotent with [`Tray::shutdown`]).
pub struct Tray {
    #[cfg(windows)]
    shared: win::Shared,
    #[cfg(not(windows))]
    _private: (),
}

impl Tray {
    /// Update the context-menu labels after a locale switch.
    pub fn set_labels(&self, labels: TrayLabels) {
        #[cfg(windows)]
        self.shared.set_labels(labels);
        #[cfg(not(windows))]
        let _ = labels;
    }

    /// Remove the tray icon and stop the tray thread. Waits briefly for the
    /// icon to be removed so quitting never leaves a ghost tray icon behind.
    pub fn shutdown(&self) {
        #[cfg(windows)]
        self.shared.shutdown();
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Start the Windows system tray. Returns the controller plus the event
/// receiver to pump on the GPUI main thread. Fails on unsupported platforms
/// or when Win32 tray initialisation fails.
pub fn start(
    labels: TrayLabels,
) -> Result<(Tray, tokio::sync::mpsc::UnboundedReceiver<TrayEvent>), String> {
    #[cfg(windows)]
    {
        win::start(labels)
    }
    #[cfg(not(windows))]
    {
        let _ = labels;
        Err("system tray is only supported on Windows".to_string())
    }
}

#[cfg(windows)]
mod win {
    use super::{Tray, TrayEvent, TrayLabels, TOOLTIP};
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::{Arc, Condvar, Mutex, OnceLock};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
        DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, IsIconic,
        IsWindowVisible, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW,
        RegisterWindowMessageW, SetForegroundWindow, ShowWindowAsync, TrackPopupMenu,
        TranslateMessage, MF_SEPARATOR, MF_STRING, MSG, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_NONOTIFY,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
        WM_ENDSESSION, WM_LBUTTONUP, WM_NULL, WM_QUERYENDSESSION, WM_RBUTTONUP, WNDCLASSEXW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, IMAGE_ICON, LR_DEFAULTCOLOR, SM_CXSMICON,
        SM_CYSMICON,
    };

    /// Notification area callback message (`WM_APP + 1`).
    const WM_TRAY_ICON: u32 = WM_APP + 1;
    const TRAY_ICON_ID: u32 = 1;
    const MENU_SHOW: usize = 1;
    const MENU_QUIT: usize = 2;
    /// Embedded icon resource id 1 (`assets/rabby.rc`).
    const ICON_RESOURCE_ID: *const u16 = 1 as *const u16;

    const SHUTDOWN_WAIT: Duration = Duration::from_millis(800);

    struct TrayState {
        hicon: *mut c_void,
        nid: NOTIFYICONDATAW,
        icon_added: bool,
        tx: UnboundedSender<TrayEvent>,
        labels: Arc<Mutex<TrayLabels>>,
    }

    thread_local! {
        static TRAY_STATE: RefCell<Option<TrayState>> = RefCell::new(None);
    }

    pub(super) struct Shared {
        hwnd: Arc<Mutex<Option<isize>>>,
        labels: Arc<Mutex<TrayLabels>>,
        done: Arc<(Mutex<bool>, Condvar)>,
        thread: Mutex<Option<JoinHandle<()>>>,
    }

    impl Shared {
        pub(super) fn set_labels(&self, labels: TrayLabels) {
            if let Ok(mut guard) = self.labels.lock() {
                *guard = labels;
            }
        }

        pub(super) fn shutdown(&self) {
            let hwnd = self.hwnd.lock().ok().and_then(|mut slot| slot.take());
            if let Some(hwnd) = hwnd {
                unsafe {
                    PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
                }
                wait_until_done(&self.done, SHUTDOWN_WAIT);
            }
            let handle = self.thread.lock().ok().and_then(|mut slot| slot.take());
            if let Some(handle) = handle {
                let finished = self.done.0.lock().map(|done| *done).unwrap_or(false);
                if finished {
                    let _ = handle.join();
                }
            }
        }
    }

    pub(super) fn start(
        labels: TrayLabels,
    ) -> Result<(Tray, UnboundedReceiver<TrayEvent>), String> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let (tx, rx) = unbounded_channel();
        let labels_shared = Arc::new(Mutex::new(labels));
        let hwnd_slot: Arc<Mutex<Option<isize>>> = Arc::new(Mutex::new(None));
        let done = Arc::new((Mutex::new(false), Condvar::new()));

        let labels_thread = Arc::clone(&labels_shared);
        let hwnd_thread = Arc::clone(&hwnd_slot);
        let done_thread = Arc::clone(&done);
        let join = thread::Builder::new()
            .name("rabby-tray".to_string())
            .spawn(move || {
                let init = create_window_and_icon(tx, labels_thread);
                match init {
                    Ok(hwnd) => {
                        if let Ok(mut slot) = hwnd_thread.lock() {
                            *slot = Some(hwnd as isize);
                        }
                        let _ = ready_tx.send(Ok(()));
                        message_loop();
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                    }
                }
                // Normal exit path: make sure the icon/resource are released
                // even when the loop ended without WM_CLOSE.
                remove_state_icon();
                if let Ok(mut done) = done_thread.0.lock() {
                    *done = true;
                }
                done_thread.1.notify_all();
            })
            .map_err(|err| format!("spawn tray thread: {err}"))?;

        let result = match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(result) => result,
            Err(_) => Err("tray thread did not initialise".to_string()),
        };
        match result {
            Ok(()) => Ok((
                Tray {
                    shared: Shared {
                        hwnd: hwnd_slot,
                        labels: labels_shared,
                        done,
                        thread: Mutex::new(Some(join)),
                    },
                },
                rx,
            )),
            Err(err) => {
                let finished = done.0.lock().map(|d| *d).unwrap_or(false);
                if finished {
                    let _ = join.join();
                }
                Err(err)
            }
        }
    }

    fn wait_until_done(done: &(Mutex<bool>, Condvar), timeout: Duration) {
        let deadline = std::time::Instant::now() + timeout;
        let mut guard = match done.0.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        while !*guard {
            let now = std::time::Instant::now();
            if now >= deadline {
                return;
            }
            let remaining = deadline - now;
            match done.1.wait_timeout(guard, remaining) {
                Ok((next, _)) => guard = next,
                Err(_) => return,
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn taskbar_created_message() -> u32 {
        static MESSAGE: OnceLock<u32> = OnceLock::new();
        *MESSAGE.get_or_init(|| {
            let name = wide("TaskbarCreated");
            unsafe { RegisterWindowMessageW(name.as_ptr()) }
        })
    }

    fn create_window_and_icon(
        tx: UnboundedSender<TrayEvent>,
        labels: Arc<Mutex<TrayLabels>>,
    ) -> Result<HWND, String> {
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        if hinstance.is_null() {
            return Err("GetModuleHandleW failed".to_string());
        }
        let class_name = wide(&format!("RabbyTrayWindow-{}", std::process::id()));
        let mut wc: WNDCLASSEXW = unsafe { std::mem::zeroed() };
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(tray_wnd_proc);
        wc.hInstance = hinstance;
        wc.lpszClassName = class_name.as_ptr();
        if unsafe { RegisterClassExW(&wc) } == 0 {
            return Err(format!(
                "RegisterClassExW failed: {}",
                std::io::Error::last_os_error()
            ));
        }

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(format!(
                "CreateWindowExW failed: {}",
                std::io::Error::last_os_error()
            ));
        }

        let cx = unsafe { GetSystemMetrics(SM_CXSMICON).max(16) };
        let cy = unsafe { GetSystemMetrics(SM_CYSMICON).max(16) };
        let hicon = unsafe {
            LoadImageW(
                hinstance,
                ICON_RESOURCE_ID,
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            )
        };
        if hicon.is_null() {
            unsafe {
                DestroyWindow(hwnd);
            }
            return Err("LoadImageW(resource 1) failed".to_string());
        }

        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = hicon;
        for (dst, src) in nid.szTip.iter_mut().zip(TOOLTIP.encode_utf16().take(127)) {
            *dst = src;
        }

        if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } == 0 {
            unsafe {
                DestroyIcon(hicon);
                DestroyWindow(hwnd);
            }
            return Err("Shell_NotifyIconW(NIM_ADD) failed".to_string());
        }

        TRAY_STATE.with(|cell| {
            *cell.borrow_mut() = Some(TrayState {
                hicon: hicon as *mut c_void,
                nid,
                icon_added: true,
                tx,
                labels,
            });
        });
        Ok(hwnd)
    }

    fn message_loop() {
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        loop {
            let result = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if result <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    /// Remove the icon and free the HICON without destroying the window.
    fn remove_state_icon() {
        let taken = TRAY_STATE.with(|cell| cell.borrow_mut().take());
        if let Some(state) = taken {
            if state.icon_added {
                unsafe {
                    Shell_NotifyIconW(NIM_DELETE, &state.nid);
                }
            }
            if !state.hicon.is_null() {
                unsafe {
                    DestroyIcon(state.hicon);
                }
            }
        }
    }

    fn delete_icon_only() {
        TRAY_STATE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                if state.icon_added {
                    unsafe {
                        Shell_NotifyIconW(NIM_DELETE, &state.nid);
                    }
                    state.icon_added = false;
                }
            }
        });
    }

    fn re_add_icon() {
        TRAY_STATE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                if !state.icon_added {
                    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &state.nid) } != 0;
                    state.icon_added = added;
                }
            }
        });
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAY_ICON => {
                handle_tray_message(hwnd, lparam);
                0
            }
            WM_CLOSE => {
                let state = TRAY_STATE.with(|cell| cell.borrow_mut().take());
                if let Some(state) = state {
                    if state.icon_added {
                        Shell_NotifyIconW(NIM_DELETE, &state.nid);
                    }
                    if !state.hicon.is_null() {
                        DestroyIcon(state.hicon);
                    }
                }
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            WM_QUERYENDSESSION => 1,
            WM_ENDSESSION => {
                if wparam != 0 {
                    delete_icon_only();
                }
                0
            }
            _ => {
                let taskbar_created = taskbar_created_message();
                if taskbar_created != 0 && msg == taskbar_created {
                    re_add_icon();
                    return 0;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }

    fn handle_tray_message(hwnd: HWND, lparam: LPARAM) {
        match lparam as u32 {
            // A double click arrives as down/up/dblclk/up, so handling the
            // button-up message covers both single and double clicks.
            WM_LBUTTONUP => {
                let tx = TRAY_STATE.with(|cell| cell.borrow().as_ref().map(|s| s.tx.clone()));
                if let Some(tx) = tx {
                    let _ = tx.send(TrayEvent::ShowMainWindow);
                }
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
            _ => {}
        }
    }

    fn show_menu(hwnd: HWND) {
        let (labels, tx) = match TRAY_STATE.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(|state| (Arc::clone(&state.labels), state.tx.clone()))
        }) {
            Some(pair) => pair,
            None => return,
        };
        let labels = labels.lock().map(|g| g.clone()).unwrap_or_default();
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return;
        }
        let show_w = wide(&labels.show_window);
        let quit_w = wide(&labels.quit_app);
        unsafe {
            AppendMenuW(menu, MF_STRING, MENU_SHOW, show_w.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, MENU_QUIT, quit_w.as_ptr());
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            // Required so the popup menu dismisses correctly on focus loss.
            SetForegroundWindow(hwnd);
            let selected = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                point.x,
                point.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match selected as usize {
                MENU_SHOW => {
                    let _ = tx.send(TrayEvent::ShowMainWindow);
                }
                MENU_QUIT => {
                    let _ = tx.send(TrayEvent::Quit);
                }
                _ => {}
            }
        }
    }

    pub(super) fn hide_window(native_window_id: isize) {
        unsafe {
            ShowWindowAsync(native_window_id as HWND, SW_HIDE);
        }
    }

    pub(super) fn show_window(native_window_id: isize) {
        let hwnd = native_window_id as HWND;
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindowAsync(hwnd, SW_RESTORE);
            } else if IsWindowVisible(hwnd) == 0 {
                ShowWindowAsync(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_behavior_hides_to_tray_only_when_tray_exists() {
        assert!(should_hide_on_close(CloseBehavior::Tray, true));
        assert!(!should_hide_on_close(CloseBehavior::Tray, false));
        assert!(!should_hide_on_close(CloseBehavior::Exit, true));
        assert!(!should_hide_on_close(CloseBehavior::Exit, false));
    }

    #[test]
    fn tray_labels_use_brand_name_and_event_channel_works() {
        let labels = TrayLabels::default();
        assert!(labels.quit_app.contains(rabby_brand::DISPLAY_NAME));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<TrayEvent>();
        tx.send(TrayEvent::ShowMainWindow).unwrap();
        tx.send(TrayEvent::Quit).unwrap();
        assert_eq!(rx.try_recv().unwrap(), TrayEvent::ShowMainWindow);
        assert_eq!(rx.try_recv().unwrap(), TrayEvent::Quit);
    }

    #[test]
    fn tray_support_matches_platform() {
        assert_eq!(is_supported(), cfg!(windows));
    }
}
