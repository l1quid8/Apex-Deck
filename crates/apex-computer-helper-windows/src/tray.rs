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
                windows_sys::w!("Quit Apex Deck Computer Use"),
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

pub fn run() {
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
        let tip = windows_sys::w!("Apex Deck Computer Use");
        std::ptr::copy_nonoverlapping(tip, icon.szTip.as_mut_ptr(), 21);
        if Shell_NotifyIconW(NIM_ADD, &icon) == 0 {
            std::process::exit(1);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Shell_NotifyIconW(NIM_DELETE, &icon);
        std::process::exit(0);
    }
}
