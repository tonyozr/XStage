//! PawShell's native windows have synthetic XIDs. Only touch an HWND
//! when the PID and title supplied by the server identify a unique window.
use crate::x::X;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::{Dwm::*, Gdi::*},
    UI::WindowsAndMessaging::*,
};

struct Search {
    pid: u32,
    title: String,
    found: Option<HWND>,
}
unsafe extern "system" fn visit(hwnd: HWND, data: isize) -> i32 {
    // EnumWindows calls synchronously with the pointer supplied by lookup.
    unsafe {
        let search = &mut *(data as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != search.pid || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut buf = [0u16; 2048];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if String::from_utf16_lossy(&buf[..n as usize]) == search.title {
            if search.found.is_some() {
                search.found = None;
                return 0;
            }
            search.found = Some(hwnd);
        }
        1
    }
}
fn lookup(x: &X, id: u32) -> Option<(HWND, u32)> {
    let pid = x.first(id, x.a._NET_WM_PID)?;
    let title = x.text(id, x.a._NET_WM_NAME);
    if pid == 0 || title.is_empty() {
        return None;
    }
    let mut search = Search {
        pid,
        title,
        found: None,
    };
    unsafe {
        EnumWindows(Some(visit), (&mut search as *mut Search) as isize);
    }
    Some((search.found?, pid))
}

pub struct Suppressed(HWND, u32);
impl Suppressed {
    pub fn new(x: &X, id: u32) -> Option<Self> {
        let (hwnd, pid) = lookup(x, id)?;
        unsafe {
            let attr = DWMWA_TRANSITIONS_FORCEDISABLED as u32;
            let mut old = 0i32;
            if DwmGetWindowAttribute(hwnd, attr, (&mut old as *mut i32).cast(), 4) < 0 || old != 0 {
                return None;
            }
            if DwmSetWindowAttribute(hwnd, attr, (&1i32 as *const i32).cast(), 4) < 0 {
                return None;
            }
        }
        Some(Self(hwnd, pid))
    }
}
impl Drop for Suppressed {
    fn drop(&mut self) {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(self.0, &mut pid);
            if pid == self.1 {
                DwmSetWindowAttribute(
                    self.0,
                    DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                    (&0i32 as *const i32).cast(),
                    4,
                );
            }
        }
    }
}

pub fn icon(x: &X, id: u32) -> Option<Vec<u8>> {
    let (hwnd, _) = lookup(x, id)?;
    unsafe {
        let mut handle = 0;
        SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            ICON_BIG as usize,
            0,
            SMTO_ABORTIFHUNG,
            30,
            &mut handle,
        );
        if handle == 0 {
            handle = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        if handle == 0 {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                ICON_SMALL as usize,
                0,
                SMTO_ABORTIFHUNG,
                30,
                &mut handle,
            );
        }
        if handle == 0 {
            return None;
        }
        // Borrow the application's HICON. Own only the drawing surface.
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = 24;
        info.bmiHeader.biHeight = -24;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bmp);
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), 24 * 24);
        pixels.fill(0xff171b26);
        let ok = DrawIconEx(dc, 0, 0, handle as HICON, 24, 24, 0, null_mut(), DI_NORMAL);
        GdiFlush();
        let result = (ok != 0).then(|| {
            pixels
                .iter()
                .flat_map(|p| (*p | 0xff000000).to_le_bytes())
                .collect()
        });
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        result
    }
}
