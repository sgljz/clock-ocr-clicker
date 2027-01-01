//! 合成时钟位图渲染：把每个字符独立画进等宽小格再拼接，保证同一数字在不同时间串里
//! 像素完全一致（供 --selftest / --e2e / --smoke 的模拟时钟使用，不参与真实游戏截图流程）。

use crate::screen::{MemBitmap, MemoryCanvas};
use crate::win32::*;

const BG: (u8, u8, u8) = (10, 14, 18);

/// 渲染 HH:MM:SS 到 BGRA 缓冲（w×h）。
pub fn render_clock(text: &str, w: i32, h: i32) -> Vec<u8> {
    if w <= 0 || h <= 0 {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len().max(1) as i32;
    let cell_w = 20i32;
    let total_w = cell_w * n;
    let start_x = ((w - total_w) / 2).max(0);
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    // 填充背景（BGRA）
    for px in out.chunks_exact_mut(4) {
        px[0] = BG.2;
        px[1] = BG.1;
        px[2] = BG.0;
        px[3] = 255;
    }
    for (idx, ch) in chars.iter().enumerate() {
        let cell_bgra = render_cell(*ch, cell_w, h);
        let ox = start_x + idx as i32 * cell_w;
        for y in 0..h {
            for x in 0..cell_w {
                let dx = ox + x;
                if dx < 0 || dx >= w || y >= h {
                    continue;
                }
                let si = ((y * cell_w + x) * 4) as usize;
                let di = ((y * w + dx) * 4) as usize;
                out[di..di + 4].copy_from_slice(&cell_bgra[si..si + 4]);
            }
        }
    }
    out
}

fn render_cell(ch: char, cw: i32, h: i32) -> Vec<u8> {
    let canvas = MemoryCanvas::new(cw, h).expect("cell canvas");
    unsafe {
        let bg = CreateSolidBrush(rgb(BG.0, BG.1, BG.2));
        FillRect(canvas.dc(), &make_rect(0, 0, cw, h), bg);
        DeleteObject(bg);
        let font = CreateFontW(-22, 0, 0, 0, FW_BOLD, 0, 0, 0,
            DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS,
            3, DEFAULT_PITCH_FF_DONTCARE, wide("Consolas").as_ptr());
        let old = SelectObject(canvas.dc(), font);
        SetBkMode(canvas.dc(), TRANSPARENT);
        SetTextColor(canvas.dc(), rgb(255, 255, 255));
        let mut rc = make_rect(0, 0, cw, h);
        let ws = wide(&ch.to_string());
        DrawTextW(canvas.dc(), ws.as_ptr(), -1, &mut rc,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX);
        SelectObject(canvas.dc(), old);
        DeleteObject(font);
    }
    canvas.bgra().to_vec()
}

/// 把合成时钟画到目标 HDC（清背景 + BitBlt）。
pub fn paint_clock(dc: HDC, w: i32, h: i32, text: &str) {
    let bgra = render_clock(text, w, h);
    if let Some(mem) = MemBitmap::from_bgra(&bgra, w, h) {
        mem.draw_to(dc, 0, 0, w, h);
    }
}
