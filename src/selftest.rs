//! 无游戏环境自检：用合成时钟位图验证 PP-OCR 时钟识别 / 翻转校准 / 高精度时基。
//! 用法：攻防自动排队-获取游戏时间自定义时间版-Rust.exe --selftest（结果写 exe 目录 selftest.log）

use std::fs;
use std::path::PathBuf;

use crate::calibration::{estimate_offset, FlipSample};
use crate::hrclock;
use crate::ocr;
use crate::ui::APP_NAME;

struct Report {
    text: String,
    fails: usize,
}

impl Report {
    fn line(&mut self, s: &str) {
        self.text.push_str(s);
        self.text.push_str("\r\n");
        println!("{}", s);
    }
    fn check(&mut self, cond: bool, what: &str) {
        if cond {
            self.line(&format!("  [PASS] {}", what));
        } else {
            self.fails += 1;
            self.line(&format!("  [FAIL] {}", what));
        }
    }
}

fn draw_clock(text: &str, w: i32, h: i32) -> Vec<u8> {
    crate::synth::render_clock(text, w, h)
}

fn sec_of(text: &str) -> i32 {
    let p: Vec<i32> = text.split(':').map(|x| x.parse().unwrap_or(0)).collect();
    p[0] * 3600 + p[1] * 60 + p[2]
}

pub fn run() -> i32 {
    let mut r = Report { text: String::new(), fails: 0 };
    r.line(&format!("=== {} 自检 ===", APP_NAME));
    test_clock(&mut r);
    test_ocr(&mut r);
    test_calibration(&mut r);
    r.line(if r.fails == 0 { "SELFTEST: ALL PASS" } else { "SELFTEST: FAIL" });
    let exe_dir = std::env::current_exe()
        .ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let _ = fs::write(exe_dir.join("selftest.log"), &r.text);
    if r.fails == 0 { 0 } else { 1 }
}

fn test_clock(r: &mut Report) {
    r.line("[1] 高精度时基");
    let a = hrclock::local_sec_of_day();
    std::thread::sleep(std::time::Duration::from_millis(120));
    let b = hrclock::local_sec_of_day();
    let d = b - a;
    r.line(&format!("  LocalSecOfDay 120ms 实测增量 = {:.3} s", d));
    r.check(d > 0.09 && d < 0.35, "时基按真实时间推进");
    let f = hrclock::format_sec(19.0 * 3600.0 + 30.0 * 60.0 + 0.123);
    r.check(f == "19:30:00.123", &format!("FormatSec(19:30:00.123) = {}", f));
    let f2 = hrclock::format_sec(23.0 * 3600.0 + 59.0 * 60.0 + 59.9996);
    r.check(f2 == "00:00:00.000", &format!("FormatSec 跨天进位 = {}", f2));
}

fn test_ocr(r: &mut Report) {
    r.line("[2] 时钟识别（内嵌 PP-OCR 模型，合成位图：Consolas 22px 白字深底）");
    match ocr::ensure_ready() {
        Ok(desc) => r.line(&format!("  引擎：{}", desc)),
        Err(e) => {
            r.check(false, &format!("OCR 引擎初始化失败：{}", e));
            return;
        }
    }
    let tests = [
        "19:30:00", "00:00:00", "08:07:06", "12:34:56", "11:11:11", "23:59:59", "09:18:27", "06:45:01",
    ];
    for t in tests {
        let b = draw_clock(t, 170, 40);
        let want_digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
        match ocr::recognize_clock(&b, 170, 40) {
            Ok(rd) => {
                let ok = rd.digits == want_digits && rd.sec_of_day == sec_of(t);
                if t == "19:30:00" || !ok {
                    r.line(&format!("  识别 {} → 「{}」（置信度 {:.3}{}）", t, rd.text, rd.conf,
                        if rd.escalated { "，复核" } else { "" }));
                }
                r.check(ok, &format!("识别 {} → {}", t, rd.digits));
            }
            Err(e) => r.check(false, &format!("识别 {} 失败：{}", t, e)),
        }
    }

    r.check(ocr::parse_clock_text("19:30:00").map(|x| x.1) == Some(19 * 3600 + 30 * 60),
        "ParseClockText 标准格式 HH:MM:SS");
    r.check(ocr::parse_clock_text(" 23：59：59 ").map(|x| x.0) == Some("235959".to_string()),
        "ParseClockText 容错全角冒号/空格");
    r.check(ocr::parse_clock_text("24:00:00").is_none(), "ParseClockText 拒绝越界时间 24:00:00");
    r.check(ocr::parse_clock_text("19:30:0").is_none(), "ParseClockText 拒绝不完整数字 19:30:0");
}

fn test_calibration(r: &mut Report) {
    r.line("[3] 翻转校准算法");
    for &true_offset in &[0.137f64, -0.234f64] {
        let mut samples: Vec<FlipSample> = Vec::new();
        let base = if true_offset > 0.0 { 100.0 } else { 200.5 };
        let mut t = base;
        while t < base + 5.0 {
            samples.push(FlipSample {
                local_sec: t,
                game_sec: (t + true_offset).floor() as i32,
            });
            t += 0.015;
        }
        match estimate_offset(&samples) {
            Ok((off, flips)) => {
                let err_ms = (off - true_offset).abs() * 1000.0;
                r.line(&format!("  真值 {:.3}s → 估计 {:.3}s，翻转 {} 次，误差 {:.1} ms",
                    true_offset, off, flips, err_ms));
                r.check(err_ms <= 12.0 && flips >= 4, "偏移估计在 ±12ms 内");
            }
            Err(e) => r.check(false, &format!("估计失败：{}", e)),
        }
    }
    let bad = vec![
        FlipSample { local_sec: 10.0, game_sec: 100 },
        FlipSample { local_sec: 12.0, game_sec: 101 },
    ];
    r.check(estimate_offset(&bad).is_err(), "断档样本被丢弃，不被误判为翻转");
}
