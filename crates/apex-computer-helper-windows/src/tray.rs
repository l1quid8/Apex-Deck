//! The helper owns its notification icon and message loop on a dedicated thread.
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const CALLBACK: u32 = WM_APP + 7;

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == CALLBACK && matches!(l as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
        let mut point = POINT::default();
        let menu = CreatePopupMenu();
        if !menu.is_null() && GetCursorPos(&mut point) != 0 {
            AppendMenuW(
                menu,
                MF_STRING,
                1,
                windows_sys::w!("Stop computer access for this turn"),
            );
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                null_mut(),
            );
            DestroyMenu(menu);
            if cmd == 1 {
                DestroyWindow(hwnd);
            }
        }
        return 0;
    }
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}

/// Remove the icon on control EOF before process exit kills the UI thread.
pub struct Tray(NOTIFYICONDATAW);
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.0);
        }
    }
}

pub fn start(tip: String) -> std::io::Result<Tray> {
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || run(tip, send));
    let hwnd = receive
        .recv_timeout(std::time::Duration::from_secs(3))
        .map_err(|_| std::io::Error::other("could not start computer access tray"))?;
    Ok(Tray(NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd as HWND,
        uID: 1,
        ..Default::default()
    }))
}

fn run(tip: String, ready: std::sync::mpsc::SyncSender<usize>) {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(null_mut()),
            lpszClassName: windows_sys::w!("ApexDeckComputerUseTray"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            std::process::exit(1);
        }
        let hwnd = CreateWindowExW(
            0,
            class.lpszClassName,
            null_mut(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            class.hInstance,
            null_mut(),
        );
        if hwnd.is_null() {
            std::process::exit(1);
        }
        let mut icon = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: CALLBACK,
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            ..Default::default()
        };
        for (out, ch) in icon.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
            *out = ch;
        }
        if Shell_NotifyIconW(NIM_ADD, &icon) == 0 {
            std::process::exit(1);
        }
        let _ = ready.send(hwnd as usize);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Shell_NotifyIconW(NIM_DELETE, &icon);
        std::process::exit(0);
    }
}
