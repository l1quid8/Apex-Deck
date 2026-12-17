//! Native tools. Only grants and immutable observations survive a call. COM
//! interfaces stay on their originating thread and never cross the pipe.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{collections::HashMap, mem::size_of, ptr::null_mut};
use windows::Win32::{System::Com::*, UI::Accessibility::*};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::Xps::PrintWindow,
    System::{StationsAndDesktops::*, Threading::*},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct App {
    pid: u32,
    created: u64,
    path: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Element {
    frame: Frame,
    role: String,
    label: String,
    id: String,
}
struct Observation {
    token: String,
    hwnd: usize,
    frame: Frame,
    elements: Option<Vec<Element>>,
}
#[derive(Default)]
pub struct Grants {
    read_only: bool,
    prompt_free: bool,
    requester: String,
    thread: String,
    approved: HashMap<u32, App>,
    active: Option<App>,
    last: Option<Observation>,
}
impl Grants {
    pub fn prompt_free(&self) -> bool {
        self.prompt_free
    }
    pub fn new(read_only: bool, prompt_free: bool, requester: String, thread: String) -> Self {
        Self {
            read_only,
            prompt_free,
            requester,
            thread,
            ..Default::default()
        }
    }
}

pub fn interactive_desktop() -> bool {
    unsafe {
        let h = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if h.is_null() {
            return false;
        }
        CloseDesktop(h);
        !GetForegroundWindow().is_null()
    }
}
fn text(v: Value) -> Value {
    json!({"content":[{"type":"text","text":v.to_string()}]})
}
fn pid(hwnd: HWND) -> u32 {
    let mut p = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut p);
    }
    p
}
fn app(pid: u32) -> Option<App> {
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let mut created = FILETIME::default();
        let mut other = [FILETIME::default(); 3];
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0
            && GetProcessTimes(h, &mut created, &mut other[0], &mut other[1], &mut other[2]) != 0;
        CloseHandle(h);
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        if path
            .to_ascii_lowercase()
            .ends_with("apex-computer-helper-windows.exe")
            || std::env::current_exe()
                .is_ok_and(|exe| exe.to_string_lossy().eq_ignore_ascii_case(&path))
        {
            return None;
        }
        ok.then(|| App {
            pid,
            created: ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64,
            path,
        })
    }
}
fn windows() -> Vec<usize> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
        if IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 {
            (*(data as *mut Vec<usize>)).push(hwnd as usize);
        }
        1
    }
    let mut rows = Vec::new();
    unsafe {
        EnumWindows(Some(collect), &mut rows as *mut _ as isize);
    }
    rows
}
fn title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), 256) };
    String::from_utf16_lossy(&buf[..n as usize])
}
fn frame(hwnd: HWND) -> Res<Frame> {
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 || r.right <= r.left || r.bottom <= r.top {
        return Err("invalid_window".into());
    }
    Ok(Frame {
        x: r.left,
        y: r.top,
        w: r.right.saturating_sub(r.left),
        h: r.bottom.saturating_sub(r.top),
    })
}
fn check(a: &App, h: HWND) -> Res<()> {
    if pid(h) != a.pid || app(a.pid).as_ref() != Some(a) || unsafe { IsWindowVisible(h) } == 0 {
        return Err("app_identity_changed".into());
    }
    Ok(())
}
fn prompt(a: &App, g: &Grants) -> bool {
    let clean = |s: &str| {
        s.chars()
            .filter(|c| {
                !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .take(256)
            .collect::<String>()
    };
    let scope = if g.read_only {
        "read and screenshot"
    } else {
        "read, screenshot and control"
    };
    let note = if g.read_only {
        "This allows reading only."
    } else {
        "Approval may bring this app forward. Input can move your pointer and type in the foreground window."
    };
    let msg=format!("Allow Apex Deck to {scope} this app for this turn?\n\n{}\nProcess {}\n\nRequested by {}\nThread {}\n\n{note}",clean(&a.path),a.pid,clean(&g.requester),clean(&g.thread));
    let buf: Vec<_> = msg.encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            null_mut(),
            buf.as_ptr(),
            windows_sys::w!("Apex Deck Computer Use"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_TOPMOST,
        ) == IDYES
    }
}
fn attach(args: &Value, g: &mut Grants) -> Res<()> {
    g.last = None;
    g.active = None;
    let p = string(args, "app")?
        .strip_prefix("pid:")
        .and_then(|s| s.parse().ok())
        .ok_or("invalid_app")?;
    let h = windows()
        .into_iter()
        .find(|&w| pid(w as HWND) == p)
        .ok_or("app_not_running")? as HWND;
    let a = app(p).ok_or("app_unavailable")?;
    let newly_granted = g.approved.get(&p) != Some(&a);
    // A Full-access turn with Skip prompts on takes the app without asking.
    if newly_granted && !g.prompt_free && !prompt(&a, g) {
        return Err("app_denied".into());
    }
    check(&a, h)?;
    // Only an explicit approval can bring a single unambiguous target forward.
    if newly_granted
        && !g.read_only
        && windows()
            .into_iter()
            .filter(|&w| pid(w as HWND) == p)
            .eq([h as usize])
    {
        check(&a, h)?;
        unsafe {
            if IsIconic(h) != 0 {
                ShowWindowAsync(h, SW_RESTORE);
            }
            SetForegroundWindow(h);
        }
    }
    g.approved.insert(p, a.clone());
    g.active = Some(a);
    Ok(())
}
fn string<'a>(v: &'a Value, k: &str) -> Res<&'a str> {
    v[k].as_str()
        .filter(|s| !s.contains('\0') && s.chars().count() <= 65536)
        .ok_or_else(|| format!("invalid_{k}"))
}
fn number(a: &Value, k: &str, min: i32, max: i32) -> Res<i32> {
    a[k].as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .filter(|v| *v >= min && *v <= max)
        .ok_or_else(|| format!("invalid_{k}"))
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn automation() -> Res<(Apartment, IUIAutomation)> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|_| "com_unavailable")?;
        let guard = Apartment;
        let u = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|_| "uia_unavailable")?;
        Ok((guard, u))
    }
}
fn controls(u: &IUIAutomation, h: HWND, p: u32) -> Res<Vec<(Element, IUIAutomationElement)>> {
    unsafe {
        let root = u
            .ElementFromHandle(windows::Win32::Foundation::HWND(h))
            .map_err(|_| "window_unavailable")?;
        let walker = u.ControlViewWalker().map_err(|_| "uia_unavailable")?;
        let mut stack = vec![(root, 0)];
        let mut result = Vec::new();
        for _ in 0..256 {
            let Some((e, depth)) = stack.pop() else { break };
            if depth > 0 {
                if let Ok(next) = walker.GetNextSiblingElement(&e) {
                    stack.push((next, depth));
                }
            }
            if e.CurrentProcessId().ok() != Some(p as i32)
                || e.CurrentIsPassword().map_or(true, |v| v.as_bool())
            {
                continue;
            }
            if depth < 20 {
                if let Ok(child) = walker.GetFirstChildElement(&e) {
                    stack.push((child, depth + 1));
                }
            }
            if depth == 0 || e.CurrentIsOffscreen().map_or(true, |v| v.as_bool()) {
                continue;
            }
            let Ok(r) = e.CurrentBoundingRectangle() else {
                continue;
            };
            let frame = Frame {
                x: r.left,
                y: r.top,
                w: r.right.saturating_sub(r.left),
                h: r.bottom.saturating_sub(r.top),
            };
            if frame.w <= 0 || frame.h <= 0 {
                continue;
            }
            let bound = |s: windows::core::Result<windows::core::BSTR>| {
                s.unwrap_or_default()
                    .to_string()
                    .chars()
                    .take(256)
                    .collect::<String>()
            };
            result.push((
                Element {
                    frame,
                    role: bound(e.CurrentLocalizedControlType()),
                    label: bound(e.CurrentName()),
                    id: bound(e.CurrentAutomationId()),
                },
                e,
            ));
        }
        Ok(result)
    }
}

// PrintWindow asks the selected app to paint into an isolated DIB. A desktop
// BitBlt would include windows belonging to unrelated apps covering the target.
fn screenshot(h: HWND, f: Frame) -> Res<String> {
    if f.w as i64 * f.h as i64 > 16_777_216 || f.w > 16384 || f.h > 16384 {
        return Err("image_too_large".into());
    }
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: f.w,
        biHeight: -f.h,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let mut pixels = null_mut();
    let mut bytes = Vec::new();
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err("capture_failed".into());
        }
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        if !bitmap.is_null() {
            let prev = SelectObject(dc, bitmap);
            if !prev.is_null() && PrintWindow(h, dc, 2) != 0 {
                GdiFlush();
                let bgra =
                    std::slice::from_raw_parts(pixels as *const u8, (f.w * f.h * 4) as usize);
                bytes.reserve(bgra.len() / 4 * 3);
                for px in bgra.chunks_exact(4) {
                    bytes.extend_from_slice(&[px[2], px[1], px[0]]);
                }
            }
            SelectObject(dc, prev);
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
    }
    if bytes.is_empty() {
        return Err("capture_failed".into());
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
        .encode(
            &bytes,
            f.w as u32,
            f.h as u32,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|_| "jpeg_failed")?;
    if jpeg.len() > 5 * 1024 * 1024 {
        return Err("image_too_large".into());
    }
    Ok(STANDARD.encode(jpeg))
}

fn input(events: &[INPUT]) -> Res<()> {
    if unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    } != events.len() as u32
    {
        return Err("input_failed".into());
    }
    Ok(())
}
fn mouse(flags: u32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                mouseData: data as u32,
                ..Default::default()
            },
        },
    }
}
fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}
fn chord(name: &str) -> Res<Vec<INPUT>> {
    let name = name.to_ascii_lowercase();
    let mut keys = Vec::new();
    let mut parts = name.split(['-', '+']).peekable();
    while let Some(s) = parts.next() {
        let code = if parts.peek().is_some() {
            match s {
                "ctrl" | "control" | "cmd" => VK_CONTROL,
                "shift" => VK_SHIFT,
                _ => return Err("unsupported_modifier".into()),
            }
        } else {
            match s {
                "tab" => VK_TAB,
                "enter" | "return" => VK_RETURN,
                "esc" | "escape" => VK_ESCAPE,
                "space" => VK_SPACE,
                "backspace" => VK_BACK,
                "delete" => VK_DELETE,
                "home" => VK_HOME,
                "end" => VK_END,
                "pageup" => VK_PRIOR,
                "pagedown" => VK_NEXT,
                "left" => VK_LEFT,
                "right" => VK_RIGHT,
                "up" => VK_UP,
                "down" => VK_DOWN,
                s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
                    s.as_bytes()[0].to_ascii_uppercase() as u16
                }
                _ => return Err("unsupported_key".into()),
            }
        };
        if keys.contains(&code) {
            return Err("duplicate_key".into());
        }
        keys.push(code);
    }
    if keys.contains(&VK_CONTROL) && matches!(keys.last(), Some(&VK_ESCAPE) | Some(&81) | Some(&87))
    {
        return Err("blocked_shortcut".into());
    }
    Ok(keys
        .iter()
        .map(|&v| key(v, 0, 0))
        .chain(keys.iter().rev().map(|&v| key(v, 0, KEYEVENTF_KEYUP)))
        .collect())
}
impl Observation {
    fn focused(&self, a: &App) -> Res<()> {
        let h = self.hwnd as HWND;
        check(a, h)?;
        if frame(h)? != self.frame
            || unsafe { GetForegroundWindow() } != h
            || unsafe { IsIconic(h) } != 0
        {
            return Err(
                "foreground_window_required: focus the approved app, then refresh the snapshot"
                    .into(),
            );
        }
        Ok(())
    }
    fn point(&self, args: &Value, prefix: &str) -> Res<POINT> {
        if self.elements.is_some() {
            return Err("screenshot_required".into());
        }
        let f = self.frame;
        Ok(POINT {
            x: f.x + number(args, &format!("{prefix}x"), 0, f.w - 1)?,
            y: f.y + number(args, &format!("{prefix}y"), 0, f.h - 1)?,
        })
    }
    fn position(&self, a: &App, p: POINT) -> Res<()> {
        self.focused(a)?;
        let f = self.frame;
        let hit = unsafe { WindowFromPoint(p) };
        if p.x < f.x
            || p.y < f.y
            || p.x >= f.x + f.w
            || p.y >= f.y + f.h
            || pid(hit) != a.pid
            || unsafe { GetAncestor(hit, GA_ROOT) } != self.hwnd as HWND
        {
            return Err("point_outside_target".into());
        }
        Ok(())
    }
    fn move_to(&self, a: &App, p: POINT) -> Res<()> {
        self.position(a, p)?;
        let mut actual = POINT::default();
        if unsafe { SetCursorPos(p.x, p.y) == 0 || GetCursorPos(&mut actual) == 0 }
            || actual.x != p.x
            || actual.y != p.y
        {
            return Err("pointer_moved".into());
        }
        self.position(a, p)
    }
    fn keyboard(&self, a: &App, u: &IUIAutomation) -> Res<()> {
        unsafe {
            let e = u.GetFocusedElement().map_err(|_| "focus_unavailable")?;
            if e.CurrentProcessId().ok() != Some(a.pid as i32)
                || e.CurrentIsPassword().map_or(true, |p| p.as_bool())
            {
                return Err("unsafe_focus".into());
            }
        }
        self.focused(a)
    }
    fn act(&self, name: &str, args: &Value, a: &App) -> Res<Value> {
        self.focused(a)?;
        if [
            VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON,
        ]
        .iter()
        .any(|&k| unsafe { GetAsyncKeyState(k as i32) < 0 })
        {
            return Err("input_busy".into());
        }
        let (_guard, u) = automation()?;
        let element = if args.get("element").is_some() {
            let i = number(args, "element", 1, 256)? as usize - 1;
            let expected = self
                .elements
                .as_ref()
                .and_then(|es| es.get(i))
                .ok_or("reading_required")?;
            let (current, e) = controls(&u, self.hwnd as HWND, a.pid)?
                .into_iter()
                .nth(i)
                .ok_or("stale_element")?;
            if &current != expected {
                return Err("stale_element".into());
            }
            Some((
                POINT {
                    x: current.frame.x + current.frame.w / 2,
                    y: current.frame.y + current.frame.h / 2,
                },
                e,
            ))
        } else {
            None
        };
        let point = || {
            element
                .as_ref()
                .map(|(p, _)| *p)
                .ok_or("element_required".to_owned())
        };
        match name {
            "click" | "click_point" => {
                let p = if name == "click" {
                    point()?
                } else {
                    self.point(args, "")?
                };
                let (down, up) = match args.get("button").map_or(Some("left"), Value::as_str) {
                    Some("left") => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
                    Some("right") => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
                    Some("middle") => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
                    _ => return Err("invalid_button".into()),
                };
                let count = if args.get("clicks").is_some() {
                    number(args, "clicks", 1, 3)?
                } else {
                    1
                };
                for _ in 0..count {
                    self.move_to(a, p)?;
                    input(&[mouse(down, 0), mouse(up, 0)])?;
                }
            }
            "scroll" => {
                let p = if element.is_some() {
                    point()?
                } else {
                    self.point(args, "")?
                };
                let d = number(args, "amount", 1, 20)? * 120;
                let event = match string(args, "direction")? {
                    "up" => mouse(MOUSEEVENTF_WHEEL, d),
                    "down" => mouse(MOUSEEVENTF_WHEEL, -d),
                    "left" => mouse(MOUSEEVENTF_HWHEEL, -d),
                    "right" => mouse(MOUSEEVENTF_HWHEEL, d),
                    _ => return Err("invalid_direction".into()),
                };
                self.move_to(a, p)?;
                input(&[event])?;
            }
            "drag" => {
                let start = self.point(args, "from_")?;
                let end = self.point(args, "to_")?;
                let path: Vec<_> = (1..=16)
                    .map(|i| POINT {
                        x: start.x + (end.x - start.x) * i / 16,
                        y: start.y + (end.y - start.y) * i / 16,
                    })
                    .collect();
                for &p in &path {
                    self.position(a, p)?;
                }
                self.move_to(a, start)?;
                input(&[mouse(MOUSEEVENTF_LEFTDOWN, 0)])?;
                let moved = path.into_iter().try_for_each(|p| {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    self.move_to(a, p)
                });
                input(&[mouse(MOUSEEVENTF_LEFTUP, 0)])?;
                moved?;
            }
            "press_key" => {
                let keys = chord(string(args, "key")?)?;
                self.keyboard(a, &u)?;
                input(&keys)?;
            }
            "type_text" => {
                let s = string(args, "text")?.replace("\r\n", "\n");
                if element.is_some() {
                    self.move_to(a, point()?)?;
                    input(&[mouse(MOUSEEVENTF_LEFTDOWN, 0), mouse(MOUSEEVENTF_LEFTUP, 0)])?;
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    let focused =
                        unsafe { u.GetFocusedElement() }.map_err(|_| "focus_unavailable")?;
                    if !unsafe { u.CompareElements(&element.as_ref().unwrap().1, &focused) }
                        .map_err(|_| "focus_unavailable")?
                        .as_bool()
                    {
                        return Err("focus_changed".into());
                    }
                }
                for c in s.chars() {
                    self.keyboard(a, &u)?;
                    if matches!(c, '\r' | '\n') {
                        input(&chord("enter")?)?;
                    } else {
                        let mut keys = Vec::new();
                        for &unit in c.encode_utf16(&mut [0; 2]).iter() {
                            keys.extend([
                                key(0, unit, KEYEVENTF_UNICODE),
                                key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                            ]);
                        }
                        input(&keys)?;
                    }
                }
            }
            "set_value" => unsafe {
                let value = windows::core::BSTR::from(string(args, "value")?);
                let (_, e) = element.ok_or("element_required")?;
                let pattern: IUIAutomationValuePattern = e
                    .GetCurrentPatternAs(UIA_ValuePatternId)
                    .map_err(|_| "not_a_field")?;
                if e.CurrentIsPassword().map_or(true, |v| v.as_bool()) {
                    return Err("password_field".into());
                }
                self.focused(a)?;
                pattern.SetValue(&value).map_err(|_| "set_value_failed")?;
            },
            _ => return Err("unknown_tool".into()),
        }
        Ok(text(json!({"action":name,"status":"sent","refresh":true})))
    }
}

pub fn call(name: &str, args: &Value, g: &mut Grants) -> Res<Value> {
    struct Restore(DPI_AWARENESS_CONTEXT);
    impl Drop for Restore {
        fn drop(&mut self) {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
    let _dpi = Restore(unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    });
    if !args.is_object() {
        return Err("invalid_arguments".into());
    }
    if name == "list_apps" {
        let mut rows = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for w in windows() {
            let p = pid(w as HWND);
            if seen.insert(p) {
                if let Some(a) = app(p) {
                    rows.push(json!({"app":format!("pid:{p}"),"name":a.path.rsplit('\\').next()}));
                }
            }
        }
        return Ok(text(json!(rows)));
    }
    if name == "request_app" {
        attach(args, g)?;
    }
    let a = g.active.as_ref().ok_or("request_app_required")?;
    if !matches!(
        name,
        "request_app" | "list_windows" | "read_screen" | "get_screenshot"
    ) {
        if g.read_only {
            return Err("read_only".into());
        }
        let s = g.last.take().ok_or("snapshot_required")?;
        if string(args, "snapshot")? != s.token {
            return Err("stale_snapshot".into());
        }
        return s.act(name, args, a);
    }
    let ws: Vec<_> = windows()
        .into_iter()
        .filter(|&w| pid(w as HWND) == a.pid)
        .collect();
    if name == "list_windows" {
        let mut rows = Vec::new();
        for w in ws {
            let h = w as HWND;
            check(a, h)?;
            rows.push(json!({"window_id":format!("w-{w}"),"title":title(h),"focused":unsafe{GetForegroundWindow()==h},"minimized":unsafe{IsIconic(h)!=0}}));
            check(a, h)?;
        }
        return Ok(text(json!(rows)));
    }
    g.last = None;
    let w = ws
        .into_iter()
        .find(|w| args.get("window_id").is_none_or(|s| s == &format!("w-{w}")))
        .ok_or("window_not_found")?;
    let h = w as HWND;
    check(a, h)?;
    let f = frame(h)?;
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| "random_unavailable")?;
    let token = format!("{:032x}", u128::from_le_bytes(random));
    let mut obs = Observation {
        token,
        hwnd: w,
        frame: f,
        elements: None,
    };
    let result = if name == "get_screenshot" {
        if unsafe { IsIconic(h) } != 0 {
            return Err("window_minimized".into());
        }
        let jpeg = screenshot(h, f)?;
        json!({"content":[{"type":"text","text":json!({"image_snapshot":obs.token,"window_id":format!("w-{w}"),"width":f.w,"height":f.h}).to_string()},{"type":"image","mimeType":"image/jpeg","data":jpeg}]})
    } else {
        let (_guard, u) = automation()?;
        let mut rows = Vec::new();
        let mut es = Vec::new();
        for (e, ctrl) in controls(&u, h, a.pid)? {
            let r = e.frame;
            let value = unsafe {
                ctrl.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .and_then(|v| v.CurrentValue())
                    .ok()
                    .map(|v| v.to_string().chars().take(256).collect::<String>())
            };
            rows.push(json!({"element":rows.len()+1,"role":e.role,"label":e.label,"value":value,"frame":[r.x,r.y,r.w,r.h]}));
            es.push(e);
        }
        obs.elements = Some(es);
        text(
            json!({"snapshot":obs.token,"title":title(h),"window_id":format!("w-{w}"),"elements":rows}),
        )
    };
    check(a, h)?;
    if frame(h)? != f {
        return Err("window_moved".into());
    }
    g.last = Some(obs);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_are_bounded() {
        assert_eq!(chord("Ctrl-Shift-A").unwrap().len(), 6);
        for s in [
            "Win-R",
            "Alt-F4",
            "Ctrl-Escape",
            "Ctrl-W",
            "Ctrl-Ctrl-A",
            "",
        ] {
            assert!(chord(s).is_err());
        }
    }
    #[test]
    fn screenshot_points_must_fit_and_use_image_coordinates() {
        let mut s = Observation {
            token: "t".into(),
            hwnd: 0,
            frame: Frame {
                x: -200,
                y: 30,
                w: 100,
                h: 100,
            },
            elements: None,
        };
        let p = json!({"x":99,"y":0});
        assert_eq!(s.point(&p, "").unwrap().x, -101);
        for x in [json!(-1), json!(100), json!(1.1), json!("3")] {
            assert!(s.point(&json!({"x":x,"y":1}), "").is_err());
        }
        s.elements = Some(vec![]);
        assert!(s.point(&p, "").is_err());
    }
    #[test]
    fn unapproved_calls_fail_before_access() {
        for name in [
            "read_screen",
            "get_screenshot",
            "click",
            "press_key",
            "set_value",
        ] {
            assert_eq!(
                call(name, &json!({}), &mut Grants::default()).unwrap_err(),
                "request_app_required"
            );
        }
    }
}
