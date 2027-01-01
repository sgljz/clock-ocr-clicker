use std::ffi::c_void;
use std::ptr;

use crate::win32::*;

// GDI 对象由单个线程独占使用，允许随所有权转移。
unsafe impl Send for ScreenCapture {}

pub struct ScreenCapture {
    desktop: HDC,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: usize,
    h: usize,
}

impl ScreenCapture {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let desktop = GetDC(ptr::null_mut());
            if desktop.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(desktop);
            if dc.is_null() {
                ReleaseDC(ptr::null_mut(), desktop);
                return None;
            }
            let mut bmi = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            let mut pv: *mut c_void = ptr::null_mut();
            let bmp = CreateDIBSection(desktop, &mut bmi, DIB_RGB_COLORS, &mut pv, ptr::null_mut(), 0);
            if bmp.is_null() || pv.is_null() {
                DeleteDC(dc);
                ReleaseDC(ptr::null_mut(), desktop);
                return None;
            }
            let old = SelectObject(dc, bmp);
            Some(Self {
                desktop, dc, bmp, old,
                bits: pv as *mut u8,
                w: w as usize,
                h: h as usize,
            })
        }
    }

    pub fn grab(&self, x: i32, y: i32) -> bool {
        unsafe {
            BitBlt(self.dc, 0, 0, self.w as i32, self.h as i32,
                self.desktop, x, y, SRCCOPY | CAPTUREBLT) != FALSE
        }
    }

    pub fn bgra(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, self.w * self.h * 4) }
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
            ReleaseDC(ptr::null_mut(), self.desktop);
        }
    }
}

pub struct VirtualScreen {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u8>,
}

pub fn grab_virtual_screen() -> Option<VirtualScreen> {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let cap = ScreenCapture::new(w, h)?;
        if !cap.grab(x, y) {
            return None;
        }
        Some(VirtualScreen { x, y, w, h, bgra: cap.bgra().to_vec() })
    }
}

/// 抓取指定物理像素矩形（x,y,w,h），失败返回 None。
pub fn grab_rect(x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u8>> {
    let cap = ScreenCapture::new(w, h)?;
    if !cap.grab(x, y) {
        return None;
    }
    Some(cap.bgra().to_vec())
}

unsafe fn make_dib(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u8)> {
    let mut bmi = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    let mut pv: *mut c_void = ptr::null_mut();
    let bmp = CreateDIBSection(dc, &mut bmi, DIB_RGB_COLORS, &mut pv, ptr::null_mut(), 0);
    if bmp.is_null() || pv.is_null() {
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        return None;
    }
    Some((bmp, pv as *mut u8))
}

/// 把 BGRA 像素画到指定 HDC（用于框选遮罩底图与学习弹窗放大图）。
pub struct MemBitmap {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}

impl MemBitmap {
    pub fn from_bgra(bgra: &[u8], w: i32, h: i32) -> Option<Self> {
        unsafe {
            let desk = GetDC(ptr::null_mut());
            if desk.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(desk);
            ReleaseDC(ptr::null_mut(), desk);
            if dc.is_null() {
                return None;
            }
            let (bmp, bits) = make_dib(dc, w, h)?;
            if bgra.len() >= (w as usize) * (h as usize) * 4 {
                ptr::copy_nonoverlapping(bgra.as_ptr(), bits, (w as usize) * (h as usize) * 4);
            }
            let old = SelectObject(dc, bmp);
            Some(Self { dc, bmp, old, w, h })
        }
    }

    pub fn draw_to(&self, dest: HDC, x: i32, y: i32, w: i32, h: i32) {
        unsafe { BitBlt(dest, x, y, w, h, self.dc, 0, 0, SRCCOPY); }
    }

    /// 最近邻拉伸（对应 C# 的 NearestNeighbor 放大）。
    pub fn draw_stretched(&self, dest: HDC, x: i32, y: i32, dw: i32, dh: i32) {
        unsafe {
            let old = SetStretchBltMode(dest, COLORONCOLOR);
            StretchBlt(dest, x, y, dw, dh, self.dc, 0, 0, self.w, self.h, SRCCOPY);
            SetStretchBltMode(dest, old);
        }
    }

    pub fn dc(&self) -> HDC { self.dc }
}

impl Drop for MemBitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// 可绘制的内存画布（top-down 32bpp），用于合成自检图与 --smoke 界面截图。
pub struct MemoryCanvas {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: usize,
    h: usize,
}

impl MemoryCanvas {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let desk = GetDC(ptr::null_mut());
            if desk.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(desk);
            ReleaseDC(ptr::null_mut(), desk);
            if dc.is_null() {
                return None;
            }
            let (bmp, bits) = make_dib(dc, w, h)?;
            let old = SelectObject(dc, bmp);
            Some(Self { dc, bmp, old, bits, w: w as usize, h: h as usize })
        }
    }

    pub fn dc(&self) -> HDC { self.dc }
    pub fn size(&self) -> (usize, usize) { (self.w, self.h) }
    pub fn bgra(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, self.w * self.h * 4) }
    }
}

impl Drop for MemoryCanvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}
