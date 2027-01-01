use std::cell::Cell;
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::autolearn::{self, AutoLearnOutcome};
use crate::calibration;
use crate::clock_ocr::{self, ClockTemplates};
use crate::config::AppConfig;
use crate::hrclock;
use crate::png;
use crate::region;
use crate::screen::{self, MemBitmap, MemoryCanvas};
use crate::win32::*;

pub const APP_NAME: &str = "攻防自动排队-获取游戏时间自定义时间版-Rust";

const NUM_COUNT: usize = 6;

#[derive(Clone, Debug)]
enum UiMsg {
    Log(String),
    CalibrationDone { ok: bool, offset: f64, flips: i32, err: String },
    ArmingDone { completed: bool, timing_ms: f64, count: i32, x: i32, y: i32, target: String },
    AutoLearnProgress { clusters: usize, labeled: usize, anchored: bool },
    AutoLearnDone { ok: bool, canceled: bool, err: String, elapsed_s: u32, tpl: Option<ClockTemplates> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Select,
    Learn,
    Auto,
    Calibrate,
    Grab,
    Start,
    Stop,
}

struct Fonts {
    title: HFONT,
    sub: HFONT,
    cap: HFONT,
    game: HFONT,
    countdown: HFONT,
    normal: HFONT,
    small: HFONT,
    num: HFONT,
    mono: HFONT,
    btn: HFONT,
    btn_bold: HFONT,
}

impl Fonts {
    fn make(pt: f32, weight: i32, mono: bool, f: f32) -> HFONT {
        unsafe {
            let px = -((pt * 96.0 / 72.0 * f).round() as i32);
            let face = wide(if mono { "Consolas" } else { "Microsoft YaHei UI" });
            CreateFontW(px, 0, 0, 0, weight, 0, 0, 0,
                DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY, DEFAULT_PITCH_FF_DONTCARE, face.as_ptr())
        }
    }
    fn new(f: f32) -> Self {
        Self {
            title: Self::make(16.0, FW_BOLD, false, f),
            sub: Self::make(9.5, FW_NORMAL, false, f),
            cap: Self::make(8.5, FW_NORMAL, false, f),
            game: Self::make(25.0, FW_BOLD, true, f),
            countdown: Self::make(10.5, FW_BOLD, false, f),
            normal: Self::make(9.5, FW_NORMAL, false, f),
            small: Self::make(8.5, FW_NORMAL, false, f),
            num: Self::make(13.0, FW_BOLD, true, f),
            mono: Self::make(9.0, FW_NORMAL, true, f),
            btn: Self::make(9.5, FW_NORMAL, false, f),
            btn_bold: Self::make(11.0, FW_BOLD, false, f),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for f in [self.title, self.sub, self.cap, self.game, self.countdown,
                self.normal, self.small, self.num, self.mono, self.btn, self.btn_bold] {
                DeleteObject(f);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Layout {
    title: RECT,
    sub: RECT,
    card1: RECT,
    game_cap: RECT,
    game_time: RECT,
    countdown: RECT,
    local_time: RECT,
    offset: RECT,
    ocr_status: RECT,
    card2: RECT,
    time_label: RECT,
    num_edits: [RECT; NUM_COUNT],
    colon1: RECT,
    colon2: RECT,
    dot: RECT,
    time_hint: RECT,
    count_label: RECT,
    interval_label: RECT,
    click_hint: RECT,
    note: RECT,
    btn_select: RECT,
    btn_learn: RECT,
    btn_auto: RECT,
    btn_cal: RECT,
    btn_grab: RECT,
    grab_hint: RECT,
    lbl_clock_rect: RECT,
    lbl_template: RECT,
    lbl_click_point: RECT,
    btn_start: RECT,
    btn_stop: RECT,
    log_box: RECT,
    footer: RECT,
    status_area: RECT,
}

impl Layout {
    fn build(f: f32) -> Self {
        let r = |x: i32, y: i32, w: i32, h: i32| scale_rect(make_rect(x, y, w, h), f);
        let (c1x, c1y) = (24, 64);
        let (c2x, c2y) = (24, 196);
        let in1 = |x, y, w, h| r(c1x + x, c1y + y, w, h);
        let in2 = |x, y, w, h| r(c2x + x, c2y + y, w, h);
        let num_edits = [
            in2(154, 12, 48, 26),
            in2(214, 12, 48, 26),
            in2(274, 12, 48, 26),
            in2(334, 12, 58, 26),
            in2(82, 52, 52, 26),
            in2(262, 52, 56, 26),
        ];
        Self {
            title: r(22, 8, 700, 30),
            sub: r(24, 40, 692, 20),
            card1: r(c1x, c1y, 692, 126),
            game_cap: in1(14, 8, 400, 18),
            game_time: in1(12, 26, 330, 48),
            countdown: in1(14, 82, 664, 24),
            local_time: in1(350, 16, 330, 20),
            offset: in1(350, 42, 330, 20),
            ocr_status: in1(350, 68, 330, 20),
            card2: r(c2x, c2y, 692, 118),
            time_label: in2(14, 16, 140, 22),
            num_edits,
            colon1: in2(204, 14, 12, 24),
            colon2: in2(264, 14, 12, 24),
            dot: in2(324, 14, 12, 24),
            time_hint: in2(404, 17, 270, 20),
            count_label: in2(14, 56, 68, 22),
            interval_label: in2(158, 56, 100, 22),
            click_hint: in2(330, 57, 350, 20),
            note: in2(14, 90, 664, 20),
            btn_select: r(24, 326, 132, 34),
            btn_learn: r(162, 326, 86, 34),
            btn_auto: r(254, 326, 96, 34),
            btn_cal: r(356, 326, 102, 34),
            btn_grab: r(464, 326, 118, 34),
            grab_hint: r(588, 333, 128, 20),
            lbl_clock_rect: r(24, 372, 350, 20),
            lbl_template: r(380, 372, 336, 20),
            lbl_click_point: r(24, 394, 692, 20),
            btn_start: r(24, 420, 170, 42),
            btn_stop: r(206, 420, 100, 42),
            log_box: r(24, 470, 692, 126),
            footer: r(24, 604, 692, 22),
            status_area: r(24, 368, 692, 46),
        }
    }
}

fn edit_id(idx: usize) -> usize {
    idx + 1
}

fn num_limits(idx: usize) -> (i32, i32) {
    match idx {
        0 => (0, 23),
        1 => (0, 59),
        2 => (0, 59),
        3 => (0, 999),
        4 => (1, 20),
        _ => (10, 1000),
    }
}

fn wide_copy_to_buf(hwnd: HWND, cap: usize) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; len.min(cap.max(1)) + 1];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    }
}

fn set_edit_text(hwnd: HWND, s: &str) {
    unsafe {
        let ws = wide(s);
        SendMessageW(hwnd, WM_SETTEXT, 0, ws.as_ptr() as LPARAM);
    }
}

fn draw(dc: HDC, font: HFONT, text: &str, rc: &RECT, color: COLORREF, fmt: UINT) {
    unsafe {
        let old = SelectObject(dc, font);
        SetTextColor(dc, color);
        SetBkMode(dc, TRANSPARENT);
        let mut r = *rc;
        let ws = wide(text);
        DrawTextW(dc, ws.as_ptr(), -1, &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | fmt);
        SelectObject(dc, old);
    }
}

fn draw_multi(dc: HDC, font: HFONT, text: &str, rc: &RECT, color: COLORREF) {
    unsafe {
        let old = SelectObject(dc, font);
        SetTextColor(dc, color);
        SetBkMode(dc, TRANSPARENT);
        let mut r = *rc;
        let ws = wide(text);
        DrawTextW(dc, ws.as_ptr(), -1, &mut r, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
        SelectObject(dc, old);
    }
}

fn wrap_line(dc: HDC, font: HFONT, s: &str, max_w: i32) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    unsafe {
        let old = SelectObject(dc, font);
        for ch in s.chars() {
            let test = format!("{}{}", cur, ch);
            let ws = wide(&test);
            let mut sz = POINT::default();
            GetTextExtentPoint32W(dc, ws.as_ptr(), ws.len() as i32 - 1, &mut sz);
            if sz.x > max_w && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cur = ch.to_string();
            } else {
                cur = test;
            }
        }
        SelectObject(dc, old);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn chrono_time() -> String {
    let mut st = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut st); }
    format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
}

fn fmt_target(h: i32, m: i32, s: i32, ms: i32) -> String {
    format!("{:02}:{:02}:{:02}.{:03}", h, m, s, ms)
}

fn fmt_seconds_ms(sec: f64) -> String {
    format!("{:.0}", sec * 1000.0)
}

thread_local! {
    static MAIN_INIT_PARAM: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
    static LEARN_INIT_PARAM: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

struct MainForm {
    hwnd: HWND,
    ini_path: PathBuf,
    cfg: AppConfig,
    tpl: ClockTemplates,
    f: f32,
    layout: Layout,
    fonts: Fonts,
    edits: [HWND; NUM_COUNT],
    log_edit: HWND,
    updating_edits: bool,
    hover: Option<Btn>,
    pressed: Option<Btn>,
    game_offset: Option<f64>,
    running: bool,
    calibrating: bool,
    autolearning: bool,
    learn_status: String,
    learn_cancel: Arc<AtomicBool>,
    grab_deadline: Option<Instant>,
    target_sec: f64,
    running_flag: Arc<AtomicBool>,
    tx: Sender<UiMsg>,
    rx: Receiver<UiMsg>,
    logs: Vec<String>,
    cached_clock_rect: String,
    cached_template: String,
    cached_click_point: String,
    cached_offset: String,
    cached_ocr_status: String,
    cached_local: String,
    cached_game: String,
    cached_countdown: String,
}

impl MainForm {
    fn new(hwnd: HWND, ini_path: PathBuf) -> Self {
        let cfg = AppConfig::load(&ini_path);
        let mut tpl = ClockTemplates::new();
        tpl.load_from_strings(&cfg.templates);
        let f = dpi_factor(hwnd);
        let (tx, rx) = mpsc::channel();
        let mut form = Self {
            hwnd, ini_path, cfg, tpl, f,
            layout: Layout::build(f),
            fonts: Fonts::new(f),
            edits: [ptr::null_mut(); NUM_COUNT],
            log_edit: ptr::null_mut(),
            updating_edits: false,
            hover: None, pressed: None,
            game_offset: None,
            running: false, calibrating: false, autolearning: false,
            learn_status: String::new(),
            learn_cancel: Arc::new(AtomicBool::new(true)),
            grab_deadline: None,
            target_sec: 0.0,
            running_flag: Arc::new(AtomicBool::new(false)),
            tx, rx,
            logs: Vec::new(),
            cached_clock_rect: String::new(),
            cached_template: String::new(),
            cached_click_point: String::new(),
            cached_offset: String::new(),
            cached_ocr_status: String::new(),
            cached_local: String::new(),
            cached_game: String::new(),
            cached_countdown: String::new(),
        };
        form.log("就绪。步骤：① 框选时钟区域 → 自动学习（或 学习数字） → ② 校准时钟 → ③ 抓取确定键（5 秒倒计时） → ④ 开始待命。");
        form.log("提示：时钟区域框在游戏内“时:分:秒”数字的位置；自动学习/校准/待命期间游戏时钟画面必须可见。");
        form.refresh_labels();
        form
    }

    fn log(&mut self, msg: &str) {
        let line = format!("[{}] {}\r\n", chrono_time(), msg);
        let total: usize = self.logs.iter().map(|l| l.len()).sum::<usize>() + line.len();
        if total > 14000 {
            self.logs.clear();
            if !self.log_edit.is_null() {
                unsafe { SendMessageW(self.log_edit, WM_SETTEXT, 0, 0); }
            }
        }
        self.logs.push(line.trim_end_matches(['\r', '\n']).to_string());
        if !self.log_edit.is_null() {
            unsafe {
                SendMessageW(self.log_edit, EM_SETSEL, usize::MAX, -1isize);
                let ws = wide(&line);
                SendMessageW(self.log_edit, EM_REPLACESEL, 0, ws.as_ptr() as LPARAM);
            }
        }
    }

    fn drain_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                UiMsg::Log(s) => self.log(&s),
                UiMsg::CalibrationDone { ok, offset, flips, err } => {
                    self.calibrating = false;
                    if ok {
                        self.game_offset = Some(offset);
                        let dir = if offset >= 0.0 { "快" } else { "慢" };
                        self.log(&format!("校准完成：捕捉 {} 次秒翻转，游戏时钟比本机{} {} ms",
                            flips, dir, fmt_seconds_ms(offset.abs())));
                    } else {
                        self.log(&format!("校准失败：{}", err));
                        self.warn(&format!(
                            "校准失败：\n{}\n\n请确认：① 时钟区域框到了游戏内时:分:秒；② 已学习数字且读数正确；③ 游戏时钟画面当前可见；④ 时钟此刻在走动（秒在变化）。",
                            err));
                    }
                    self.refresh_labels();
                    self.update_button_states();
                }
                UiMsg::AutoLearnProgress { clusters, labeled, anchored } => {
                    if self.autolearning {
                        self.learn_status = if anchored {
                            format!("正在自动学习：已标注 {}/10 位，请保持游戏时钟画面可见…", labeled.min(10))
                        } else {
                            format!("正在自动学习：已识别 {}/10 类字形，等待分钟进位锚点…", clusters.min(10))
                        };
                    }
                }
                UiMsg::AutoLearnDone { ok, canceled, err, elapsed_s, tpl } => {
                    self.autolearning = false;
                    self.learn_status.clear();
                    if ok {
                        if let Some(t) = tpl {
                            self.tpl = t;
                            self.save_config();
                            self.log(&format!("自动学习完成：数字模板 {}/10（用时约 {} 秒），已写入配置。",
                                self.tpl.count(), elapsed_s));
                        }
                    } else if canceled {
                        self.log("自动学习已取消。");
                    } else {
                        self.log(&format!("自动学习失败：{}", err));
                        self.warn(&format!(
                            "自动学习失败：\n{}\n\n请保持游戏时钟画面清晰可见后重试，或点击“学习数字”手动学习模板。",
                            err));
                    }
                    self.refresh_labels();
                    self.update_button_states();
                    self.invalidate_card1();
                }
                UiMsg::ArmingDone { completed, timing_ms, count, x, y, target } => {
                    self.running = false;
                    if completed {
                        let sign = if timing_ms >= 0.0 { "+" } else { "" };
                        self.log(&format!("已到点触发：目标 {}，首击偏差 {}{:.1} ms，连点 {} 次，坐标 ({},{})",
                            target, sign, timing_ms, count, x, y));
                    } else {
                        self.log("待命已停止，未触发。");
                    }
                    self.refresh_labels();
                    self.update_button_states();
                    self.invalidate_status();
                }
            }
        }
    }

    fn invalidate(&self, rc: &RECT) {
        unsafe { InvalidateRect(self.hwnd, rc, FALSE); }
    }

    fn invalidate_status(&self) {
        self.invalidate(&self.layout.status_area);
    }

    fn invalidate_card1(&self) {
        self.invalidate(&self.layout.card1);
    }

    fn save_config(&mut self) {
        self.cfg.templates = self.tpl.save_to_strings();
        self.cfg.save(&self.ini_path);
    }

    fn cfg_num(&self, idx: usize) -> i32 {
        match idx {
            0 => self.cfg.hour,
            1 => self.cfg.minute,
            2 => self.cfg.second,
            3 => self.cfg.milli,
            4 => self.cfg.count,
            _ => self.cfg.interval,
        }
    }

    fn set_cfg_num(&mut self, idx: usize, v: i32) {
        match idx {
            0 => self.cfg.hour = v,
            1 => self.cfg.minute = v,
            2 => self.cfg.second = v,
            3 => self.cfg.milli = v,
            4 => self.cfg.count = v,
            _ => self.cfg.interval = v,
        }
    }

    fn write_num_edit(&mut self, idx: usize, v: i32) {
        if self.edits[idx].is_null() {
            return;
        }
        self.updating_edits = true;
        set_edit_text(self.edits[idx], &v.to_string());
        self.updating_edits = false;
    }

    fn load_cfg_to_edits(&mut self) {
        for idx in 0..NUM_COUNT {
            let v = self.cfg_num(idx);
            self.write_num_edit(idx, v);
        }
    }

    fn on_edit_change(&mut self, idx: usize) {
        if self.updating_edits || self.edits[idx].is_null() {
            return;
        }
        let raw = wide_copy_to_buf(self.edits[idx], 16);
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return;
        }
        let Ok(parsed) = digits.parse::<i32>() else { return };
        let (lo, hi) = num_limits(idx);
        let v = parsed.clamp(lo, hi);
        self.set_cfg_num(idx, v);
        if v != parsed || digits != v.to_string() {
            self.write_num_edit(idx, v);
        }
        self.save_config();
    }

    fn on_edit_kill_focus(&mut self, idx: usize) {
        if self.edits[idx].is_null() {
            return;
        }
        let raw = wide_copy_to_buf(self.edits[idx], 16);
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        let (lo, hi) = num_limits(idx);
        let v = digits.parse::<i32>().map(|n| n.clamp(lo, hi)).unwrap_or(self.cfg_num(idx));
        self.set_cfg_num(idx, v);
        self.write_num_edit(idx, v);
        self.save_config();
    }

    fn set_edits_enabled(&self, enabled: bool) {
        for &h in &self.edits {
            if !h.is_null() {
                unsafe { EnableWindow(h, if enabled { TRUE } else { FALSE }); }
            }
        }
    }

    fn button_enabled(&self, b: Btn) -> bool {
        match b {
            Btn::Stop => self.running || self.autolearning,
            Btn::Auto => self.autolearning
                || (!self.running && !self.calibrating && self.grab_deadline.is_none()),
            _ => !self.running && !self.calibrating && !self.autolearning && self.grab_deadline.is_none(),
        }
    }

    fn button_rect(&self, b: Btn) -> RECT {
        let l = &self.layout;
        match b {
            Btn::Select => l.btn_select,
            Btn::Learn => l.btn_learn,
            Btn::Auto => l.btn_auto,
            Btn::Calibrate => l.btn_cal,
            Btn::Grab => l.btn_grab,
            Btn::Start => l.btn_start,
            Btn::Stop => l.btn_stop,
        }
    }

    fn button_at(&self, x: i32, y: i32) -> Option<Btn> {
        for b in [Btn::Select, Btn::Learn, Btn::Auto, Btn::Calibrate, Btn::Grab, Btn::Start, Btn::Stop] {
            if point_in(&self.button_rect(b), x, y) {
                return Some(b);
            }
        }
        None
    }

    fn update_button_states(&mut self) {
        let l = &self.layout;
        self.invalidate(&l.btn_select);
        self.invalidate(&l.btn_learn);
        self.invalidate(&l.btn_auto);
        self.invalidate(&l.btn_cal);
        self.invalidate(&l.btn_grab);
        self.invalidate(&l.btn_start);
        self.invalidate(&l.btn_stop);
        let idle = !self.running && !self.calibrating && !self.autolearning
            && self.grab_deadline.is_none();
        self.set_edits_enabled(idle);
    }

    fn refresh_labels(&mut self) {
        let clock_rect = if self.cfg.has_clock_rect() {
            format!("时钟区域：{}", self.cfg.clock_rect.rect_text())
        } else {
            "时钟区域：未框选".to_string()
        };
        let template = format!("数字模板：{}/10", self.tpl.count());
        let click_point = if self.cfg.has_click_point() {
            format!("确定键坐标：({}, {})（可重新抓取覆盖）", self.cfg.click_x, self.cfg.click_y)
        } else {
            "确定键坐标：未设置 —— 点“③ 抓取确定键”，5 秒内把鼠标移到游戏【确定】按钮上保持不动".to_string()
        };
        let offset = match self.game_offset {
            None => "时钟偏差：未校准".to_string(),
            Some(off) => {
                let dir = if off >= 0.0 { "快" } else { "慢" };
                format!("时钟偏差：游戏时钟比本机{} {} ms", dir, fmt_seconds_ms(off.abs()))
            }
        };
        let ocr_status = if !self.cfg.has_clock_rect() {
            "时钟识别：未框选区域".to_string()
        } else if self.tpl.count() == 0 {
            "时钟识别：未学习数字".to_string()
        } else {
            format!("时钟识别：模板 {}/10，{}", self.tpl.count(),
                if self.game_offset.is_none() { "待校准" } else { "已校准" })
        };
        let mut changed = false;
        if clock_rect != self.cached_clock_rect { self.cached_clock_rect = clock_rect; changed = true; }
        if template != self.cached_template { self.cached_template = template; changed = true; }
        if click_point != self.cached_click_point { self.cached_click_point = click_point; changed = true; }
        if offset != self.cached_offset { self.cached_offset = offset; changed = true; }
        if ocr_status != self.cached_ocr_status {
            self.cached_ocr_status = ocr_status;
            self.invalidate_card1();
        }
        if changed {
            self.invalidate_status();
        }
    }

    fn target_text(&self) -> String {
        fmt_target(self.cfg.hour, self.cfg.minute, self.cfg.second, self.cfg.milli)
    }

    fn warn(&self, msg: &str) {
        unsafe {
            let t = wide(msg);
            let c = wide(APP_NAME);
            MessageBoxW(self.hwnd, t.as_ptr(), c.as_ptr(), MB_ICONINFORMATION);
        }
    }

    fn confirm(&self, msg: &str, caption: &str) -> bool {
        unsafe {
            let t = wide(msg);
            let c = wide(caption);
            MessageBoxW(self.hwnd, t.as_ptr(), c.as_ptr(), MB_YESNO | MB_ICONQUESTION) == IDYES
        }
    }

    fn on_mouse_move(&mut self, x: i32, y: i32) {
        let h = self.button_at(x, y);
        if h != self.hover {
            let old = self.hover;
            self.hover = h;
            if let Some(b) = old { self.invalidate(&self.button_rect(b)); }
            if let Some(b) = h { self.invalidate(&self.button_rect(b)); }
        }
    }

    fn on_mouse_down(&mut self, x: i32, y: i32) {
        let b = self.button_at(x, y);
        self.pressed = b.filter(|b| self.button_enabled(*b));
    }

    fn on_mouse_up(&mut self, x: i32, y: i32) {
        let pressed = self.pressed.take();
        if let Some(b) = pressed {
            self.invalidate(&self.button_rect(b));
            if self.button_at(x, y) == Some(b) && self.button_enabled(b) {
                self.on_button(b);
            }
        }
    }

    fn on_button(&mut self, b: Btn) {
        match b {
            Btn::Select => self.on_select_clock(),
            Btn::Learn => self.on_learn(),
            Btn::Auto => self.on_auto_learn(),
            Btn::Calibrate => self.on_calibrate(),
            Btn::Grab => self.on_grab_click(),
            Btn::Start => self.on_start(),
            Btn::Stop => self.on_stop(),
        }
    }

    fn on_select_clock(&mut self) {
        if self.running || self.calibrating || self.autolearning {
            return;
        }
        unsafe { ShowWindow(self.hwnd, SW_HIDE); }
        std::thread::sleep(Duration::from_millis(140));
        match region::select_region() {
            Ok(Some(picked)) => {
                if picked.w >= 6 {
                    self.cfg.clock_rect = picked;
                    self.save_config();
                    self.log(&format!("已框选时钟区域：{}。请点击“学习数字”确认能正确切分。",
                        picked.rect_text()));
                }
            }
            Ok(None) => {}
            Err(e) => self.log(&format!("框选失败：{}", e)),
        }
        unsafe {
            ShowWindow(self.hwnd, SW_SHOW);
            SetForegroundWindow(self.hwnd);
        }
        self.refresh_labels();
        self.invalidate(&self.layout.card1);
    }

    fn on_learn(&mut self) {
        if self.running || self.calibrating || self.autolearning {
            return;
        }
        let _ = self.show_learn_dialog();
    }

    fn on_auto_learn(&mut self) {
        if self.autolearning {
            // 再点一次 = 取消
            self.learn_cancel.store(false, Ordering::Relaxed);
            self.log("正在取消自动学习…");
            return;
        }
        if self.running || self.calibrating || self.grab_deadline.is_some() {
            return;
        }
        if !self.cfg.has_clock_rect() {
            self.warn("请先点击“① 框选时钟区域”，框住游戏内的时钟（时:分:秒）。");
            return;
        }
        self.autolearning = true;
        self.learn_status = "正在自动学习：准备采样…".to_string();
        self.learn_cancel.store(true, Ordering::Relaxed);
        self.update_button_states();
        self.log("开始自动学习：连续采样时钟区域，自动标注 0-9 数字（约 10–70 秒，期间请保持游戏时钟画面可见、不要遮挡）…");
        self.invalidate_card1();
        let rect = self.cfg.clock_rect;
        let cancel = Arc::clone(&self.learn_cancel);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                autolearn::run(rect, autolearn::DEFAULT_TIME_LIMIT_MS, &cancel, |p| {
                    let _ = tx.send(UiMsg::AutoLearnProgress {
                        clusters: p.clusters,
                        labeled: p.labeled,
                        anchored: p.anchored,
                    });
                })
            }));
            let msg = match res {
                Ok(AutoLearnOutcome::Done { tpl, elapsed_ms }) => UiMsg::AutoLearnDone {
                    ok: true, canceled: false, err: String::new(),
                    elapsed_s: ((elapsed_ms as f64) / 1000.0).round() as u32,
                    tpl: Some(tpl),
                },
                Ok(AutoLearnOutcome::Canceled) => UiMsg::AutoLearnDone {
                    ok: false, canceled: true, err: String::new(), elapsed_s: 0, tpl: None,
                },
                Ok(AutoLearnOutcome::Failed(e)) => UiMsg::AutoLearnDone {
                    ok: false, canceled: false, err: e, elapsed_s: 0, tpl: None,
                },
                Err(_) => UiMsg::AutoLearnDone {
                    ok: false, canceled: false, err: "自动学习线程异常".to_string(),
                    elapsed_s: 0, tpl: None,
                },
            };
            let _ = tx.send(msg);
        });
    }

    fn show_learn_dialog(&mut self) -> bool {
        if !self.cfg.has_clock_rect() {
            self.warn("请先点击“① 框选时钟区域”，框住游戏内的时钟（时:分:秒）。");
            return false;
        }
        let r = self.cfg.clock_rect;
        let shot = match screen::grab_rect(r.x, r.y, r.w, r.h) {
            Some(s) => s,
            None => {
                self.warn("截屏失败：无法截取时钟区域画面");
                return false;
            }
        };
        let outcome = learn_dialog::run(self.hwnd, self.f, shot, r.w, r.h, self.tpl.clone());
        match outcome {
            Some(o) if o.learned => {
                self.tpl = o.tpl;
                self.save_config();
                self.log(&format!("数字模板：{}/10（{}）", self.tpl.count(), o.message));
                self.refresh_labels();
                true
            }
            _ => false,
        }
    }

    fn on_calibrate(&mut self) {
        if self.running || self.calibrating || self.autolearning {
            return;
        }
        if !self.cfg.has_clock_rect() {
            self.warn("请先点击“① 框选时钟区域”。");
            return;
        }
        if self.tpl.count() == 0 {
            self.warn("还没有数字模板：请先点“自动学习”（或“学习数字”）学习模板。");
            if !self.show_learn_dialog() {
                return;
            }
        }
        self.calibrating = true;
        self.update_button_states();
        self.log("开始校准时钟（约 4.5 秒采样，请保持游戏时钟画面可见、不要遮挡时钟区域）…");
        self.invalidate_card1();
        let rect = self.cfg.clock_rect;
        let tpl = self.tpl.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                calibration::run_calibration(rect, &tpl, 4500)
            }));
            let msg = match res {
                Ok(Ok((off, flips))) => UiMsg::CalibrationDone { ok: true, offset: off, flips, err: String::new() },
                Ok(Err(e)) => UiMsg::CalibrationDone { ok: false, offset: 0.0, flips: 0, err: e },
                Err(_) => UiMsg::CalibrationDone { ok: false, offset: 0.0, flips: 0, err: "校准线程异常".to_string() },
            };
            let _ = tx.send(msg);
        });
    }

    fn on_grab_click(&mut self) {
        if self.running || self.calibrating || self.autolearning || self.grab_deadline.is_some() {
            return;
        }
        self.grab_deadline = Some(Instant::now() + Duration::from_secs(5));
        self.log("5 秒后记录鼠标位置：请把鼠标移到游戏内【确定】按钮上并保持不动。");
        self.update_button_states();
    }

    fn record_grab_point(&mut self) {
        let mut p = POINT::default();
        let ok = unsafe { GetCursorPos(&mut p) != FALSE };
        if !ok {
            self.log("抓点失败：无法获取鼠标当前位置");
            return;
        }
        self.cfg.click_x = p.x;
        self.cfg.click_y = p.y;
        self.save_config();
        self.log(&format!("已记录确定键坐标：({}, {})（按钮 5 秒倒计时抓取）", p.x, p.y));
        self.refresh_labels();
    }

    fn on_start(&mut self) {
        if self.running || self.calibrating || self.autolearning {
            return;
        }
        if !self.cfg.has_clock_rect() {
            self.warn("请先点击“① 框选时钟区域”，框住游戏内显示时:分:秒 的时钟。");
            return;
        }
        if !self.cfg.has_click_point() {
            self.warn("请先点击“③ 抓取确定键”：点按钮后 5 秒内把鼠标移到游戏内【确定】按钮上并保持不动，倒计时结束自动记录坐标。");
            return;
        }
        if self.tpl.count() == 0 {
            self.warn("还没有数字模板：请先点“自动学习”（或“学习数字”），再点“② 校准时钟”。");
            return;
        }
        let Some(offset) = self.game_offset else {
            self.warn("还没有校准时钟：请先点“② 校准时钟”（游戏画面保持可见，约 4.5 秒）。");
            return;
        };

        self.target_sec = self.cfg.hour as f64 * 3600.0
            + self.cfg.minute as f64 * 60.0
            + self.cfg.second as f64
            + self.cfg.milli as f64 / 1000.0;
        let local = hrclock::local_sec_of_day();
        let game = local + offset;
        let g_day = hrclock::mod_positive(game, 86400.0);
        let delta = self.target_sec - g_day;
        if delta <= 0.02 {
            self.warn(&format!(
                "今日的目标时间 {} 已过。\n当前游戏时间（推算）：{}\n请调整目标时间（时/分/秒/毫秒）后再开始。",
                self.target_text(), hrclock::format_sec_no_ms(g_day)));
            return;
        }
        if delta > 20.0 * 3600.0 {
            let q = format!("距目标还有 {:.1} 小时，确定要一直待命吗？", delta / 3600.0);
            if !self.confirm(&q, "确认目标时间") {
                return;
            }
        }

        let trigger_local = local + delta;
        self.running = true;
        self.update_button_states();
        self.log(&format!("开始待命：目标 {}，当前游戏时间 {}，距触发 {:.3} 秒",
            self.target_text(), hrclock::format_sec(game), delta));
        self.invalidate_card1();

        let x = self.cfg.click_x;
        let y = self.cfg.click_y;
        let count = self.cfg.count;
        let interval = self.cfg.interval;
        let target = self.target_text();
        self.running_flag.store(true, Ordering::Relaxed);
        let flag = Arc::clone(&self.running_flag);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_arming(trigger_local, x, y, count, interval, target.clone(), flag, tx.clone())
            }));
            if res.is_err() {
                let _ = tx.send(UiMsg::Log("待命线程异常".to_string()));
                let _ = tx.send(UiMsg::ArmingDone {
                    completed: false, timing_ms: 0.0, count, x, y, target,
                });
            }
        });
    }

    fn on_stop(&mut self) {
        if self.autolearning {
            self.learn_cancel.store(false, Ordering::Relaxed);
            self.log("收到停止请求，正在取消自动学习…");
        }
        if self.running {
            self.running_flag.store(false, Ordering::Relaxed);
            self.log("收到停止请求，等待待命线程退出…");
        }
    }

    fn tick(&mut self) {
        self.drain_messages();

        if let Some(deadline) = self.grab_deadline {
            if Instant::now() >= deadline {
                self.grab_deadline = None;
                self.record_grab_point();
                self.update_button_states();
            }
        }

        // 更新状态卡片的时间显示（每 100ms）
        let local = hrclock::local_sec_of_day();
        let local_text = format!("本机时间：{}", hrclock::format_sec(local));
        let game_text = match self.game_offset {
            Some(off) => hrclock::format_sec(local + off),
            None => "--:--:--.---".to_string(),
        };
        let countdown_text = if let Some(deadline) = self.grab_deadline {
            let rem = (deadline - Instant::now()).as_secs_f64().max(0.0);
            format!("抓取确定键：{:.1} 秒后记录鼠标位置…", rem)
        } else if self.autolearning {
            if self.learn_status.is_empty() {
                "正在自动学习：准备采样…".to_string()
            } else {
                self.learn_status.clone()
            }
        } else if self.calibrating {
            "正在校准时钟（约 4.5 秒，保持游戏画面可见）…".to_string()
        } else if self.running {
            if let Some(off) = self.game_offset {
                let remain = (self.target_sec - hrclock::mod_positive(local + off, 86400.0)).max(0.0);
                format!("距触发：{}", hrclock::format_sec(remain))
            } else {
                "距触发：--".to_string()
            }
        } else {
            "距触发：--".to_string()
        };
        let changed = local_text != self.cached_local
            || game_text != self.cached_game
            || countdown_text != self.cached_countdown;
        self.cached_local = local_text;
        self.cached_game = game_text;
        self.cached_countdown = countdown_text;
        if changed {
            self.invalidate_card1();
        }
    }

    fn paint(&self, dc: HDC, cw: i32, ch: i32, draw_edits: bool) {
        let l = &self.layout;
        unsafe {
            let bg = CreateSolidBrush(rgb(243, 245, 248));
            FillRect(dc, &make_rect(0, 0, cw, ch), bg);
            DeleteObject(bg);

            draw(dc, self.fonts.title, APP_NAME, &l.title, rgb(28, 34, 44), DT_LEFT);
            draw(dc, self.fonts.sub,
                "剑网三 · 阵营攻防进图排队 · 截屏识别游戏时钟 → 到点自动点击游戏内【确定】",
                &l.sub, rgb(110, 118, 130), DT_LEFT);

            // 状态卡片
            self.card(dc, &l.card1);
            draw(dc, self.fonts.cap, "游戏服务器时间（截屏识别校准 + 推算）",
                &l.game_cap, rgb(120, 126, 138), DT_LEFT);
            let game_text = if self.game_offset.is_some() {
                self.cached_game.clone()
            } else {
                "--:--:--.---".to_string()
            };
            draw(dc, self.fonts.game, &game_text, &l.game_time, rgb(24, 46, 86), DT_LEFT);

            let (countdown_color, countdown) = if let Some(deadline) = self.grab_deadline {
                let rem = (deadline - Instant::now()).as_secs_f64().max(0.0);
                (rgb(255, 140, 0), format!("抓取确定键：{:.1} 秒后记录鼠标位置…", rem))
            } else if self.autolearning {
                let t = if self.learn_status.is_empty() {
                    "正在自动学习：准备采样…".to_string()
                } else {
                    self.learn_status.clone()
                };
                (rgb(255, 140, 0), t)
            } else if self.calibrating {
                (rgb(255, 140, 0), "正在校准时钟（约 4.5 秒，保持游戏画面可见）…".to_string())
            } else if self.running {
                match self.game_offset {
                    Some(off) => {
                        let remain = (self.target_sec
                            - hrclock::mod_positive(hrclock::local_sec_of_day() + off, 86400.0))
                            .max(0.0);
                        let color = if remain < 10.0 { rgb(178, 34, 34) } else { rgb(0, 120, 70) };
                        (color, format!("距触发：{}", hrclock::format_sec(remain)))
                    }
                    None => (rgb(128, 128, 128), "距触发：--".to_string()),
                }
            } else {
                (rgb(128, 128, 128), "距触发：--".to_string())
            };
            draw(dc, self.fonts.countdown, &countdown, &l.countdown, countdown_color, DT_LEFT);

            draw(dc, self.fonts.normal, &self.cached_local, &l.local_time, rgb(28, 34, 44), DT_LEFT);
            draw(dc, self.fonts.normal, &self.cached_offset, &l.offset, rgb(28, 34, 44), DT_LEFT);
            draw(dc, self.fonts.normal, &self.cached_ocr_status, &l.ocr_status, rgb(80, 88, 100), DT_LEFT);

            // 参数卡片
            self.card(dc, &l.card2);
            draw(dc, self.fonts.normal, "目标时间（游戏时钟）", &l.time_label, rgb(28, 34, 44), DT_LEFT);
            if draw_edits {
                let vals = [
                    self.cfg.hour.to_string(),
                    self.cfg.minute.to_string(),
                    self.cfg.second.to_string(),
                    self.cfg.milli.to_string(),
                    self.cfg.count.to_string(),
                    self.cfg.interval.to_string(),
                ];
                for i in 0..NUM_COUNT {
                    self.edit_box(dc, &l.num_edits[i], &vals[i], true);
                }
            }
            draw(dc, self.fonts.num, ":", &l.colon1, rgb(28, 34, 44), DT_CENTER);
            draw(dc, self.fonts.num, ":", &l.colon2, rgb(28, 34, 44), DT_CENTER);
            draw(dc, self.fonts.num, ".", &l.dot, rgb(28, 34, 44), DT_CENTER);
            draw(dc, self.fonts.small, "毫秒 0-999，可手动微调", &l.time_hint, rgb(120, 126, 138), DT_LEFT);

            draw(dc, self.fonts.normal, "点击次数", &l.count_label, rgb(28, 34, 44), DT_LEFT);
            draw(dc, self.fonts.normal, "点击间隔(ms)", &l.interval_label, rgb(28, 34, 44), DT_LEFT);
            draw(dc, self.fonts.small, "到点后在 1 秒窗口内连点 N 次，间隔为两次点击起点的间隔",
                &l.click_hint, rgb(120, 126, 138), DT_LEFT);
            draw(dc, self.fonts.small,
                "目标时间按游戏服务器时间手动设置；毫秒可填 0-999（例 19:30:00.050 = 整秒后第 50 毫秒），供你调试实际开抢点。",
                &l.note, rgb(120, 126, 138), DT_LEFT);

            // 操作按钮
            self.button(dc, &l.btn_select, "① 框选时钟区域", Btn::Select, false);
            self.button(dc, &l.btn_learn, "学习数字", Btn::Learn, false);
            self.button(dc, &l.btn_auto, if self.autolearning { "取消学习" } else { "自动学习" }, Btn::Auto, false);
            self.button(dc, &l.btn_cal, "② 校准时钟", Btn::Calibrate, false);
            self.button(dc, &l.btn_grab, "③ 抓取确定键", Btn::Grab, false);
            draw(dc, self.fonts.small, "点击后 5 秒倒计时抓取", &l.grab_hint, rgb(120, 126, 138), DT_LEFT);
            self.button(dc, &l.btn_start, "④ 开始待命", Btn::Start, true);
            self.button(dc, &l.btn_stop, "停止", Btn::Stop, false);

            draw(dc, self.fonts.normal, &self.cached_clock_rect, &l.lbl_clock_rect, rgb(28, 34, 44), DT_LEFT);
            draw(dc, self.fonts.normal, &self.cached_template, &l.lbl_template, rgb(28, 34, 44), DT_LEFT);
            draw(dc, self.fonts.normal, &self.cached_click_point, &l.lbl_click_point, rgb(28, 34, 44), DT_LEFT);

            if draw_edits {
                let logbg = CreateSolidBrush(rgb(252, 252, 253));
                FillRect(dc, &l.log_box, logbg);
                DeleteObject(logbg);
                let border = CreateSolidBrush(rgb(205, 210, 218));
                FrameRect(dc, &l.log_box, border);
                DeleteObject(border);
                let line_h = ((16.0 * self.f).round() as i32).max(14);
                let avail = l.log_box.width() - 12;
                let mut wrapped: Vec<String> = Vec::new();
                for line in &self.logs {
                    wrapped.extend(wrap_line(dc, self.fonts.mono, line, avail));
                }
                let rows = ((l.log_box.height() - 6) / line_h).max(1) as usize;
                let start = wrapped.len().saturating_sub(rows);
                let mut y = l.log_box.top + 4;
                for line in &wrapped[start..] {
                    draw(dc, self.fonts.mono, line,
                        &make_rect(l.log_box.left + 6, y, avail, line_h),
                        rgb(45, 52, 62), DT_LEFT);
                    y += line_h;
                }
            }

            draw(dc, self.fonts.small,
                "需管理员权限运行（已自动提权）；校准与待命期间游戏时钟画面必须可见，不能被最小化或遮挡；建议窗口化 / 窗口化全屏。",
                &l.footer, rgb(130, 136, 148), DT_LEFT);
        }
    }

    fn card(&self, dc: HDC, rc: &RECT) {
        unsafe {
            let w = CreateSolidBrush(rgb(255, 255, 255));
            FillRect(dc, rc, w);
            DeleteObject(w);
            let b = CreateSolidBrush(rgb(200, 206, 215));
            FrameRect(dc, rc, b);
            DeleteObject(b);
        }
    }

    fn edit_box(&self, dc: HDC, rc: &RECT, text: &str, center: bool) {
        unsafe {
            let w = CreateSolidBrush(rgb(255, 255, 255));
            FillRect(dc, rc, w);
            DeleteObject(w);
            let b = CreateSolidBrush(rgb(182, 192, 206));
            FrameRect(dc, rc, b);
            DeleteObject(b);
            let fmt = if center { DT_CENTER } else { DT_LEFT };
            draw(dc, self.fonts.normal, text, rc, rgb(28, 34, 44), fmt);
        }
    }

    fn button(&self, dc: HDC, rc: &RECT, text: &str, id: Btn, primary: bool) {
        let en = self.button_enabled(id);
        let hover = self.hover == Some(id) && en;
        let pressed = self.pressed == Some(id) && en;
        let bg = if !en {
            rgb(232, 235, 240)
        } else if primary {
            if pressed { rgb(0, 120, 72) } else if hover { rgb(0, 168, 100) } else { rgb(0, 150, 90) }
        } else if pressed {
            rgb(208, 216, 228)
        } else if hover {
            rgb(225, 233, 244)
        } else {
            rgb(245, 247, 250)
        };
        let fg = if !en {
            rgb(150, 155, 165)
        } else if primary {
            rgb(255, 255, 255)
        } else {
            rgb(28, 34, 44)
        };
        unsafe {
            let br = CreateSolidBrush(bg);
            FillRect(dc, rc, br);
            DeleteObject(br);
            if !primary {
                let border = CreateSolidBrush(if !en { rgb(215, 220, 227) } else { rgb(190, 197, 208) });
                FrameRect(dc, rc, border);
                DeleteObject(border);
            }
        }
        draw(dc, if primary { self.fonts.btn_bold } else { self.fonts.btn },
            text, rc, fg, DT_CENTER);
    }
}

fn run_arming(
    trigger_local: f64, x: i32, y: i32, count: i32, interval_ms: i32, target: String,
    flag: Arc<AtomicBool>, tx: Sender<UiMsg>,
) {
    let mut completed = false;
    let mut timing_ms = 0f64;
    unsafe { timeBeginPeriod(1); }
    while flag.load(Ordering::Relaxed) && hrclock::local_sec_of_day() < trigger_local - 1.2 {
        std::thread::sleep(Duration::from_millis(5));
    }
    if flag.load(Ordering::Relaxed) {
        unsafe { SetCursorPos(x, y); }
        while flag.load(Ordering::Relaxed) && hrclock::local_sec_of_day() < trigger_local - 0.012 {
            std::thread::sleep(Duration::from_millis(1));
        }
        while flag.load(Ordering::Relaxed) && hrclock::local_sec_of_day() < trigger_local {
            std::hint::spin_loop();
        }
        if flag.load(Ordering::Relaxed) {
            let t0 = hrclock::local_sec_of_day();
            timing_ms = (t0 - trigger_local) * 1000.0;
            let mut i = 0;
            while i < count && flag.load(Ordering::Relaxed) {
                click_at(x, y);
                if i < count - 1 {
                    std::thread::sleep(Duration::from_millis(interval_ms.max(0) as u64));
                }
                i += 1;
            }
            completed = true;
        }
    }
    unsafe { timeEndPeriod(1); }
    let _ = tx.send(UiMsg::ArmingDone { completed, timing_ms, count, x, y, target });
}

// ---------------------------------------------------------------------------
// 窗口过程
// ---------------------------------------------------------------------------

unsafe extern "system" fn wndproc(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CREATE {
        let p = MAIN_INIT_PARAM.with(|c| c.get());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
        return 0;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MainForm;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let form = &mut *ptr;
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT {
                hdc: ptr::null_mut(), fErase: FALSE, rcPaint: RECT::default(),
                fRestore: FALSE, fIncUpdate: FALSE, rgbReserved: [0; 32],
            };
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            form.paint(dc, rc.width(), rc.height(), false);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            form.tick();
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp as usize & 0xFFFF) as i16 as i32;
            let y = ((lp as usize >> 16) & 0xFFFF) as i16 as i32;
            form.on_mouse_move(x, y);
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp as usize & 0xFFFF) as i16 as i32;
            let y = ((lp as usize >> 16) & 0xFFFF) as i16 as i32;
            form.on_mouse_down(x, y);
            0
        }
        WM_LBUTTONUP => {
            let x = (lp as usize & 0xFFFF) as i16 as i32;
            let y = ((lp as usize >> 16) & 0xFFFF) as i16 as i32;
            form.on_mouse_up(x, y);
            0
        }
        WM_COMMAND => {
            let id = (wp as u32) & 0xFFFF;
            let code = ((wp >> 16) & 0xFFFF) as u32;
            if (1..=NUM_COUNT as u32).contains(&id) {
                let idx = (id - 1) as usize;
                if code == EN_CHANGE {
                    form.on_edit_change(idx);
                } else if code == EN_KILLFOCUS {
                    form.on_edit_kill_focus(idx);
                }
            }
            0
        }
        WM_CLOSE => {
            form.running_flag.store(false, Ordering::Relaxed);
            form.learn_cancel.store(false, Ordering::Relaxed);
            form.save_config();
            unsafe { KillTimer(hwnd, 1); }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn run(ini_path: PathBuf, smoke: bool) -> i32 {
    unsafe {
        let hinst = GetModuleHandleW(ptr::null());
        let cls = wide("GfqClockMain");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(), lpszClassName: cls.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        RegisterClassExW(&wc);

        let f0 = dpi_factor(ptr::null_mut());
        let mut form = Box::new(MainForm::new(ptr::null_mut(), ini_path));
        MAIN_INIT_PARAM.with(|c| c.set(&mut *form as *mut MainForm as *mut c_void));
        let style = (WS_OVERLAPPEDWINDOW & !WS_THICKFRAME & !WS_MAXIMIZEBOX) | WS_CLIPCHILDREN;
        let mut outer = make_rect(0, 0, (740.0 * f0).round() as i32, (630.0 * f0).round() as i32);
        AdjustWindowRectEx(&mut outer, style, FALSE, 0);
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let x = (sw - outer.width()) / 2;
        let y = (sh - outer.height()) / 2;
        let hwnd = CreateWindowExW(0, cls.as_ptr(), wide(APP_NAME).as_ptr(),
            style, x, y, outer.width(), outer.height(),
            ptr::null_mut(), ptr::null_mut(), hinst, ptr::null_mut());
        if hwnd.is_null() {
            return 1;
        }
        form.hwnd = hwnd;
        form.f = dpi_factor(hwnd);
        form.layout = Layout::build(form.f);
        form.fonts = Fonts::new(form.f);

        // 按实际 DPI 修正客户区尺寸（与 C# ClientSize = 740×630 * DPI 缩放一致）
        let mut outer2 = make_rect(0, 0, (740.0 * form.f).round() as i32, (630.0 * form.f).round() as i32);
        AdjustWindowRectEx(&mut outer2, style, FALSE, 0);
        SetWindowPos(hwnd, ptr::null_mut(), x, y, outer2.width(), outer2.height(), 0x0002 | 0x0004);

        let mk_edit = |id: usize, rect: RECT, extra: u32, text: &str, font: HFONT, center: bool| -> HWND {
            let ws = wide(text);
            let style = WS_CHILD | WS_VISIBLE | WS_BORDER | WS_CLIPSIBLINGS | ES_AUTOHSCROLL | WS_TABSTOP
                | if center { ES_CENTER } else { ES_LEFT } | extra;
            let e = CreateWindowExW(0, wide("EDIT").as_ptr(), ws.as_ptr(), style,
                rect.left, rect.top, rect.width(), rect.height(),
                hwnd, id as HMENU, hinst, ptr::null_mut());
            if !e.is_null() {
                SendMessageW(e, WM_SETFONT, font as WPARAM, 1);
            }
            e
        };
        form.updating_edits = true;
        for i in 0..NUM_COUNT {
            let v = form.cfg_num(i);
            // 限制数字输入长度（H/M/S 2 位，ms 3 位，count 2 位，interval 4 位）
            let max_len = match i {
                3 => 3usize,
                5 => 4,
                _ => 2,
            };
            form.edits[i] = mk_edit(edit_id(i), form.layout.num_edits[i], ES_NUMBER,
                &v.to_string(), form.fonts.normal, true);
            if !form.edits[i].is_null() {
                SendMessageW(form.edits[i], 0x00C5, max_len, 0); // EM_SETLIMITTEXT
            }
        }
        form.updating_edits = false;
        form.load_cfg_to_edits();

        let lb = form.layout.log_box;
        let log_edit = CreateWindowExW(0, wide("EDIT").as_ptr(), ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_CLIPSIBLINGS | WS_VSCROLL | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL,
            lb.left, lb.top, lb.width(), lb.height(),
            hwnd, (NUM_COUNT + 1) as HMENU, hinst, ptr::null_mut());
        if !log_edit.is_null() {
            SendMessageW(log_edit, WM_SETFONT, form.fonts.mono as WPARAM, 1);
            let seed = form.logs.join("\r\n") + "\r\n";
            let ws = wide(&seed);
            SendMessageW(log_edit, WM_SETTEXT, 0, ws.as_ptr() as LPARAM);
        }
        form.log_edit = log_edit;
        SetTimer(hwnd, 1, 100, None);
        form.refresh_labels();

        if smoke {
            ShowWindow(hwnd, SW_SHOW);
            let end = Instant::now() + Duration::from_millis(700);
            let mut msg = MSG {
                hwnd: ptr::null_mut(), message: 0, wParam: 0, lParam: 0, time: 0, pt: POINT::default(),
            };
            while Instant::now() < end {
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, 1) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let sys_dpi = (form.f * 96.0).round() as i32;
            // 验证原生 EDIT 控件：真实 SetFocus + GetFocus + 数字读写回同步
            let ed0 = form.edits[0];
            let orig_hour = form.cfg.hour;
            SetFocus(ed0);
            let focus_ok = GetFocus() == ed0;
            let _ = orig_hour;
            {
                let ws = wide("07");
                SendMessageW(ed0, WM_SETTEXT, 0, ws.as_ptr() as LPARAM);
            }
            let text = wide_copy_to_buf(ed0, 8);
            // WM_SETTEXT 不会触发 EN_CHANGE，这里模拟用户输入：直接再发一条 EN_CHANGE
            let wp_cmd = (1usize) | (EN_CHANGE as usize) << 16;
            SendMessageW(hwnd, WM_COMMAND, wp_cmd, ed0 as isize);
            let text_ok = (text == "7" || text == "07") && form.cfg.hour == 7;
            {
                let ws = wide("19");
                SendMessageW(ed0, WM_SETTEXT, 0, ws.as_ptr() as LPARAM);
                let wp_cmd = (1usize) | (EN_CHANGE as usize) << 16;
                SendMessageW(hwnd, WM_COMMAND, wp_cmd, ed0 as isize);
            }
            let input_ok = focus_ok && text_ok && form.cfg.hour == 19;
            // 回归：校准完成（成功/失败）与待命结束后必须重新启用输入框与按钮（曾漏调 update_button_states）
            form.calibrating = true;
            form.update_button_states();
            let disabled_during = IsWindowEnabled(ed0) == FALSE;
            let _ = form.tx.send(UiMsg::CalibrationDone { ok: true, offset: 0.123, flips: 3, err: String::new() });
            form.drain_messages();
            let enabled_after_cal = IsWindowEnabled(ed0) != FALSE && !form.calibrating;
            form.running = true;
            form.update_button_states();
            let disabled_running = IsWindowEnabled(ed0) == FALSE;
            let _ = form.tx.send(UiMsg::ArmingDone {
                completed: false, timing_ms: 0.0, count: 3, x: 0, y: 0, target: "19:30:00.000".to_string(),
            });
            form.drain_messages();
            let enabled_after_arm = IsWindowEnabled(ed0) != FALSE && !form.running;
            let state_ok = disabled_during && enabled_after_cal && disabled_running && enabled_after_arm;
            // 回归：自动学习期间输入框禁用、「自动学习/停止」可用、可显示进度，结束后恢复
            let ac = &form.layout.btn_auto;
            let auto_hit = form.button_at(ac.left + ac.width() / 2, ac.top + ac.height() / 2) == Some(Btn::Auto);
            form.autolearning = true;
            form.update_button_states();
            let auto_inputs_disabled = IsWindowEnabled(ed0) == FALSE;
            let auto_buttons_ok = form.button_enabled(Btn::Stop) && form.button_enabled(Btn::Auto)
                && !form.button_enabled(Btn::Calibrate) && !form.button_enabled(Btn::Learn);
            let _ = form.tx.send(UiMsg::AutoLearnProgress { clusters: 8, labeled: 0, anchored: false });
            form.drain_messages();
            let auto_progress_shown = form.learn_status.contains("8/10");
            let _ = form.tx.send(UiMsg::AutoLearnDone {
                ok: false, canceled: true, err: String::new(), elapsed_s: 0, tpl: None,
            });
            form.drain_messages();
            let auto_restored = IsWindowEnabled(ed0) != FALSE && !form.autolearning
                && form.learn_status.is_empty();
            let auto_ok = auto_hit && auto_inputs_disabled && auto_buttons_ok
                && auto_progress_shown && auto_restored;
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let clip_ok = style & WS_CLIPCHILDREN != 0;
            form.refresh_labels();

            // 固定 96 DPI 基准 740×630 离屏渲染，供 README 截图与冒烟检查
            let preview_f = 1.0f32;
            let mut preview = Box::new(MainForm::new(ptr::null_mut(), std::env::temp_dir().join("gfq_clock_preview.ini")));
            preview.f = preview_f;
            preview.layout = Layout::build(preview_f);
            preview.fonts = Fonts::new(preview_f);
            preview.cached_local = "本机时间：19:29:58.234".to_string();
            preview.cached_game = "19:30:00.123".to_string();
            preview.game_offset = Some(0.137);
            preview.cached_countdown = "距触发：--".to_string();
            preview.cached_clock_rect = "时钟区域：x=120, y=80, 170×40".to_string();
            preview.cached_template = "数字模板：10/10".to_string();
            preview.cached_click_point = "确定键坐标：(802, 604)（可重新抓取覆盖）".to_string();
            preview.cached_offset = "时钟偏差：游戏时钟比本机快 137 ms".to_string();
            preview.cached_ocr_status = "时钟识别：模板 10/10，已校准".to_string();
            preview.logs = vec![
                "[19:29:50] 提示：时钟区域框在游戏内“时:分:秒”数字的位置；自动学习/校准/待命期间游戏时钟画面必须可见。".to_string(),
                "[19:29:52] 已框选时钟区域：x=120, y=80, 170×40。".to_string(),
                "[19:29:55] 自动学习完成：数字模板 10/10（用时约 23 秒），已写入配置。".to_string(),
                "[19:29:58] 校准完成：捕捉 4 次秒翻转，游戏时钟比本机快 137 ms".to_string(),
                "[19:29:59] 已记录确定键坐标：(802, 604)（按钮 5 秒倒计时抓取）".to_string(),
            ];
            let mut ok = false;
            if let Some(canvas) = MemoryCanvas::new(740, 630) {
                preview.paint(canvas.dc(), 740, 630, true);
                let (cw, ch) = canvas.size();
                if let Some(png) = png::encode_bgra(cw, ch, canvas.bgra()) {
                    let exe_dir = std::env::current_exe()
                        .ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
                        .unwrap_or_else(|| PathBuf::from("."));
                    ok = fs::write(exe_dir.join("smoke.png"), png).is_ok();
                }
            }
            let learn_ok = learn_dialog::smoke_render();
            let exe_dir = std::env::current_exe()
                .ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .unwrap_or_else(|| PathBuf::from("."));
            let line = if ok && learn_ok {
                format!("SMOKE OK DPI={} INPUT={} CLIP={} STATE={} AUTO={}\r\n", sys_dpi,
                    if input_ok { "OK" } else { "FAIL" },
                    if clip_ok { "OK" } else { "FAIL" },
                    if state_ok { "OK" } else { "FAIL" },
                    if auto_ok { "OK" } else { "FAIL" })
            } else {
                format!("SMOKE FAIL DPI={} INPUT={} CLIP={} STATE={} AUTO={} LEARN={}\r\n", sys_dpi,
                    if input_ok { "OK" } else { "FAIL" },
                    if clip_ok { "OK" } else { "FAIL" },
                    if state_ok { "OK" } else { "FAIL" },
                    if auto_ok { "OK" } else { "FAIL" },
                    if learn_ok { "OK" } else { "FAIL" })
            };
            let _ = fs::write(exe_dir.join("smoke.log"), line);
            DestroyWindow(hwnd);
            return if ok && learn_ok && input_ok && clip_ok && state_ok && auto_ok { 0 } else { 1 };
        }

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        UpdateWindow(hwnd);
        let mut msg = MSG {
            hwnd: ptr::null_mut(), message: 0, wParam: 0, lParam: 0, time: 0, pt: POINT::default(),
        };
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        0
    }
}

// ---------------------------------------------------------------------------
// 学习数字模板弹窗（模态）
// ---------------------------------------------------------------------------

pub struct LearnOutcome {
    pub learned: bool,
    pub message: String,
    pub tpl: ClockTemplates,
}

mod learn_dialog {
    use super::*;

    const CLIENT_W: i32 = 560;
    const CLIENT_H: i32 = 372;

    struct LearnState {
        hwnd: HWND,
        f: f32,
        shot: Vec<u8>,
        shot_w: i32,
        shot_h: i32,
        shot_mem: MemBitmap,
        tpl: ClockTemplates,
        edit: HWND,
        btn_ok: HWND,
        btn_cancel: HWND,
        result_text: String,
        result_error: bool,
        learned: bool,
        message: String,
        outcome: Option<LearnOutcome>,
        fonts: LearnFonts,
    }

    struct LearnFonts {
        normal: HFONT,
        small: HFONT,
        mono: HFONT,
        edit: HFONT,
        btn: HFONT,
    }

    impl LearnFonts {
        fn make(pt: f32, weight: i32, mono: bool, f: f32) -> HFONT {
            unsafe {
                let px = -((pt * 96.0 / 72.0 * f).round() as i32);
                let face = wide(if mono { "Consolas" } else { "Microsoft YaHei UI" });
                CreateFontW(px, 0, 0, 0, weight, 0, 0, 0,
                    DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY, DEFAULT_PITCH_FF_DONTCARE, face.as_ptr())
            }
        }
        fn new(f: f32) -> Self {
            Self {
                normal: Self::make(9.5, FW_NORMAL, false, f),
                small: Self::make(9.5, FW_NORMAL, false, f),
                mono: Self::make(9.5, FW_NORMAL, true, f),
                edit: Self::make(14.0, FW_BOLD, true, f),
                btn: Self::make(9.5, FW_NORMAL, false, f),
            }
        }
    }
    impl Drop for LearnFonts {
        fn drop(&mut self) {
            unsafe {
                for f in [self.normal, self.small, self.mono, self.edit, self.btn] {
                    DeleteObject(f);
                }
            }
        }
    }

    fn scale_pt(f: f32) -> f32 { f }

    impl LearnState {
        fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
            scale_rect(make_rect(x, y, w, h), self.f)
        }

        fn zoom_box(&self) -> RECT {
            let factor = (520 / self.shot_w.max(1)).min(140 / self.shot_h.max(1)).max(1);
            let zw = (self.shot_w * factor).min(528);
            let zh = (self.shot_h * factor).min(150);
            self.rect(16, 40, zw, zh)
        }

        fn paint(&self, dc: HDC, cw: i32, ch: i32) {
            unsafe {
                let bg = CreateSolidBrush(rgb(255, 255, 255));
                FillRect(dc, &make_rect(0, 0, cw, ch), bg);
                DeleteObject(bg);

                let r1 = self.rect(16, 12, 528, 22);
                draw(dc, self.fonts.normal,
                    "下面是刚截取的时钟区域（放大图）。请照着这张图读出时钟显示的时间填入下方：",
                    &r1, rgb(28, 34, 44), DT_LEFT);

                let pb = self.zoom_box();
                let black = CreateSolidBrush(rgb(0, 0, 0));
                FillRect(dc, &pb, black);
                DeleteObject(black);
                self.shot_mem.draw_stretched(dc, pb.left, pb.top, pb.width(), pb.height());
                let border = CreateSolidBrush(rgb(90, 96, 106));
                FrameRect(dc, &pb, border);
                DeleteObject(border);

                let r2 = self.rect(16, 212, 250, 24);
                draw(dc, self.fonts.normal, "读数（HH:MM:SS，如 20:58:31）：",
                    &r2, rgb(28, 34, 44), DT_LEFT);

                let rr = self.rect(16, 250, 528, 46);
                let color = if self.result_error { rgb(178, 34, 34) } else { rgb(105, 105, 105) };
                draw_multi(dc, self.fonts.small, &self.result_text, &rr, color);
            }
        }

        fn on_learn_click(&mut self) {
            let text = wide_copy_to_buf(self.edit, 32);
            let mut tpl = self.tpl.clone();
            match clock_ocr::learn(&self.shot, self.shot_w, self.shot_h, &text, &mut tpl) {
                Err(e) => {
                    self.result_error = true;
                    self.result_text = e;
                    self.invalidate_result();
                }
                Ok(learned) => {
                    self.tpl = tpl;
                    self.learned = true;
                    let r = clock_ocr::decode(&self.shot, self.shot_w, self.shot_h, &self.tpl);
                    if r.ok {
                        let d = &r.digits;
                        let formatted = format!("{}:{}:{}", &d[0..2], &d[2..4], &d[4..6]);
                        self.message = format!("已记录 {} 个数字位，回读校验通过（{}）", learned, formatted);
                    } else {
                        self.message = format!("已记录 {} 个数字位，但回读校验失败：{}。请检查读数是否与放大图一致。",
                            learned, r.error);
                    }
                    self.outcome = Some(LearnOutcome {
                        learned: true,
                        message: self.message.clone(),
                        tpl: self.tpl.clone(),
                    });
                    unsafe { DestroyWindow(self.hwnd); }
                }
            }
        }

        fn invalidate_result(&self) {
            let rr = self.rect(16, 250, 528, 46);
            unsafe { InvalidateRect(self.hwnd, &rr, FALSE); }
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_CREATE {
            let p = LEARN_INIT_PARAM.with(|c| c.get());
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
            return 0;
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LearnState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let st = &mut *ptr;
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT {
                    hdc: ptr::null_mut(), fErase: FALSE, rcPaint: RECT::default(),
                    fRestore: FALSE, fIncUpdate: FALSE, rgbReserved: [0; 32],
                };
                let dc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                GetClientRect(hwnd, &mut rc);
                st.paint(dc, rc.width(), rc.height());
                EndPaint(hwnd, &ps);
                0
            }
            WM_ERASEBKGND => 1,
            WM_COMMAND => {
                let id = (wp as u32) & 0xFFFF;
                let code = ((wp >> 16) & 0xFFFF) as u32;
                if code == BN_CLICKED {
                    if id == 1 {
                        st.on_learn_click();
                    } else if id == 2 {
                        DestroyWindow(hwnd);
                    }
                }
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }

    pub fn run(parent: HWND, f: f32, shot: Vec<u8>, w: i32, h: i32, tpl: ClockTemplates) -> Option<LearnOutcome> {
        unsafe {
            let hinst = GetModuleHandleW(ptr::null());
            let cls = wide("GfqClockLearn");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
                hIcon: ptr::null_mut(),
                hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(), lpszClassName: cls.as_ptr(),
                hIconSm: ptr::null_mut(),
            };
            RegisterClassExW(&wc);
            let shot_mem = MemBitmap::from_bgra(&shot, w, h)?;
            let initial_result = format!(
                "当前已学 {}/10 个数字。一次只能记录图里出现的数字；等几秒秒位变化后再学一次，把 0-9 学全会更稳。",
                tpl.count());
            let lf = LearnFonts::new(f);
            let mut st = Box::new(LearnState {
                hwnd: ptr::null_mut(), f,
                shot, shot_w: w, shot_h: h, shot_mem, tpl,
                edit: ptr::null_mut(), btn_ok: ptr::null_mut(), btn_cancel: ptr::null_mut(),
                result_text: initial_result, result_error: false,
                learned: false, message: String::new(), outcome: None,
                fonts: lf,
            });
            LEARN_INIT_PARAM.with(|c| c.set(&mut *st as *mut LearnState as *mut c_void));
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
            let mut outer = make_rect(0, 0, (CLIENT_W as f32 * f).round() as i32, (CLIENT_H as f32 * f).round() as i32);
            AdjustWindowRectEx(&mut outer, style, FALSE, 0);
            let mut pr = RECT::default();
            GetWindowRect(parent, &mut pr);
            let px = (pr.left + pr.right - outer.width()) / 2;
            let py = (pr.top + pr.bottom - outer.height()) / 2;
            let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT, cls.as_ptr(), wide("学习数字模板").as_ptr(),
                style | WS_CLIPCHILDREN, px, py, outer.width(), outer.height(),
                parent, ptr::null_mut(), hinst, ptr::null_mut());
            if hwnd.is_null() {
                return None;
            }
            st.hwnd = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut *st as *mut LearnState as isize);
            let er = scale_rect(make_rect(268, 208, 130, 28), f);
            let edit = CreateWindowExW(0, wide("EDIT").as_ptr(), ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL | ES_LEFT | WS_TABSTOP,
                er.left, er.top, er.width(), er.height(),
                hwnd, 10 as HMENU, hinst, ptr::null_mut());
            if !edit.is_null() {
                SendMessageW(edit, WM_SETFONT, st.fonts.edit as WPARAM, 1);
                SendMessageW(edit, 0x00C5, 12, 0); // EM_SETLIMITTEXT
            }
            st.edit = edit;
            let ok_r = scale_rect(make_rect(310, 320, 116, 36), f);
            let cancel_r = scale_rect(make_rect(436, 320, 88, 36), f);
            let btn_ok = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("校验并学习").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON,
                ok_r.left, ok_r.top, ok_r.width(), ok_r.height(),
                hwnd, 1 as HMENU, hinst, ptr::null_mut());
            let btn_cancel = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("取消").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON,
                cancel_r.left, cancel_r.top, cancel_r.width(), cancel_r.height(),
                hwnd, 2 as HMENU, hinst, ptr::null_mut());
            st.btn_ok = btn_ok;
            st.btn_cancel = btn_cancel;
            for b in [st.btn_ok, st.btn_cancel] {
                if !b.is_null() {
                    SendMessageW(b, WM_SETFONT, st.fonts.btn as WPARAM, 1);
                }
            }
            let _ = scale_pt;

            EnableWindow(parent, FALSE);
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            if !edit.is_null() {
                SetFocus(edit);
            }
            let mut msg = MSG {
                hwnd: ptr::null_mut(), message: 0, wParam: 0, lParam: 0, time: 0, pt: POINT::default(),
            };
            while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                if IsDialogMessageW(hwnd, &mut msg) == FALSE {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            EnableWindow(parent, TRUE);
            SetForegroundWindow(parent);
            st.outcome.take()
        }
    }

    /// 用合成时钟图离屏渲染学习弹窗，输出 smoke_learn.png。
    pub fn smoke_render() -> bool {
        let w = 170i32;
        let h = 38i32;
        let shot = crate::synth::render_clock("20:58:31", w, h);
        let shot_mem = match MemBitmap::from_bgra(&shot, w, h) {
            Some(m) => m,
            None => return false,
        };
        let f = 1.0f32;
        let fonts = LearnFonts::new(f);
        let tpl = ClockTemplates::new();
        let st = LearnState {
            hwnd: ptr::null_mut(), f,
            shot, shot_w: w, shot_h: h, shot_mem, tpl,
            edit: ptr::null_mut(), btn_ok: ptr::null_mut(), btn_cancel: ptr::null_mut(),
            result_text: "当前已学 0/10 个数字。一次只能记录图里出现的数字；等几秒秒位变化后再学一次，把 0-9 学全会更稳。".to_string(),
            result_error: false, learned: false, message: String::new(), outcome: None,
            fonts,
        };
        let mut ok = false;
        if let Some(cv) = MemoryCanvas::new(CLIENT_W, CLIENT_H) {
            st.paint(cv.dc(), CLIENT_W, CLIENT_H);
            // 离屏示意图补画输入框与两个按钮（真实运行时由原生控件绘制）
            unsafe {
                let bg = CreateSolidBrush(rgb(255, 255, 255));
                let er = st.rect(268, 208, 130, 28);
                FillRect(cv.dc(), &er, bg);
                let br = CreateSolidBrush(rgb(172, 172, 172));
                FrameRect(cv.dc(), &er, br);
                DeleteObject(br);
                for (id, rect) in [(1usize, st.rect(310, 320, 116, 36)), (2usize, st.rect(436, 320, 88, 36))] {
                    let _ = id;
                    let fill = CreateSolidBrush(rgb(240, 240, 240));
                    FillRect(cv.dc(), &rect, fill);
                    DeleteObject(fill);
                    let border = CreateSolidBrush(rgb(173, 173, 173));
                    FrameRect(cv.dc(), &rect, border);
                    DeleteObject(border);
                }
                DeleteObject(bg);
                let ok_rect = st.rect(310, 320, 116, 36);
                draw(cv.dc(), st.fonts.btn, "校验并学习", &ok_rect, rgb(28, 34, 44), DT_CENTER);
                let cancel_rect = st.rect(436, 320, 88, 36);
                draw(cv.dc(), st.fonts.btn, "取消", &cancel_rect, rgb(28, 34, 44), DT_CENTER);
            }
            let (cw, ch) = cv.size();
            if let Some(png) = png::encode_bgra(cw, ch, cv.bgra()) {
                let exe_dir = std::env::current_exe()
                    .ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
                    .unwrap_or_else(|| PathBuf::from("."));
                ok = fs::write(exe_dir.join("smoke_learn.png"), png).is_ok();
            }
        }
        ok
    }
}
