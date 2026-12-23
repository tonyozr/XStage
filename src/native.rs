//! PawShell's native windows have synthetic XIDs. Only touch an HWND
//! when the PID and title supplied by the server tell which it is.
use crate::x::X;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::{Dwm::*, Gdi::*},
    UI::WindowsAndMessaging::*,
};
use x11rb::protocol::xproto::AtomEnum;

struct Search {
    pid: u32,
    title: String,
    /// The process's app windows of that title.
    named: Vec<HWND>,
    /// All its app windows.
    all: Vec<HWND>,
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
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if n > 0 && style & WS_EX_TOOLWINDOW == 0 {
            search.all.push(hwnd);
        }
        if String::from_utf16_lossy(&buf[..n as usize]) == search.title {
            search.named.push(hwnd);
        }
        1
    }
}
fn lookup(x: &X, id: u32) -> Option<Search> {
    // An X client's own window: its PID may be of another machine (WSL).
    if !x.text(id, AtomEnum::WM_CLIENT_MACHINE.into()).is_empty() {
        return None;
    }
    let pid = x.first(id, x.a._NET_WM_PID)?;
    let title = x.text(id, x.a._NET_WM_NAME);
    if pid == 0 || title.is_empty() {
        return None;
    }
    let mut search = Search {
        pid,
        title,
        named: vec![],
        all: vec![],
    };
    unsafe {
        EnumWindows(Some(visit), (&mut search as *mut Search) as isize);
    }
    Some(search)
}

/// Windows whose minimizing and restoring is not animated by the system.
/// Which of a process's windows is meant may not be known (two calculators;
/// titles that change all the time, as a terminal's with a spinner in it):
/// then it is all that may be, for a moment.
pub struct Suppressed(Vec<HWND>, u32);
impl Suppressed {
    pub fn new(x: &X, id: u32) -> Option<Self> {
        let found = lookup(x, id)?;
        let windows = if found.named.is_empty() {
            found.all
        } else {
            found.named
        };
        let guard = Self(windows, found.pid);
        guard.set(true);
        Some(guard)
    }
    /// It can only be set: reading it fails.
    pub fn set(&self, on: bool) {
        let attr = DWMWA_TRANSITIONS_FORCEDISABLED as u32;
        let on = i32::from(on);
        for &hwnd in &self.0 {
            unsafe {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid == self.1 {
                    DwmSetWindowAttribute(hwnd, attr, (&on as *const i32).cast(), 4);
                }
            }
        }
    }
}
impl Drop for Suppressed {
    fn drop(&mut self) {
        self.set(false);
    }
}

pub fn icon(x: &X, id: u32) -> Option<crate::picture::Picture> {
    let found = lookup(x, id)?;
    let hwnd = match (&found.named[..], &found.all[..]) {
        ([hwnd, ..], _) | ([], [hwnd]) => *hwnd,
        _ => return None,
    };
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
        // Drawn on black and on white: the difference is what shines
        // through, for icons with an alpha channel and with a mask alike.
        let on = |back: u32| draw(handle as HICON, back);
        let (black, white) = (on(0)?, on(0x00ff_ffff)?);
        let mut words = vec![DRAWN as u32, DRAWN as u32];
        words.extend(black.iter().zip(&white).map(|(b, w)| {
            let a = 255 - ((w >> 8) & 255).saturating_sub((b >> 8) & 255);
            let part = |shift: u32| {
                (((b >> shift) & 255) * 255)
                    .checked_div(a)
                    .unwrap_or(0)
                    .min(255)
                    << shift
            };
            a << 24 | part(16) | part(8) | part(0)
        }));
        crate::icon::small(&words)
    }
}

/// Twice the size shown, to be scaled smoothly.
const DRAWN: usize = 64;

unsafe fn draw(icon: HICON, back: u32) -> Option<Vec<u32>> {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = DRAWN as i32;
        info.bmiHeader.biHeight = -(DRAWN as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bmp);
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), DRAWN * DRAWN);
        pixels.fill(back);
        let size = DRAWN as i32;
        let ok = DrawIconEx(dc, 0, 0, icon, size, size, 0, null_mut(), DI_NORMAL);
        GdiFlush();
        let result = (ok != 0).then(|| pixels.to_vec());
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        result
    }
}
