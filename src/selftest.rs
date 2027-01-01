//! 无游戏环境自检：用合成时钟位图验证 时钟识别 / 模板学习 / 翻转校准 / 高精度时基。
//! 用法：攻防自动排队-获取游戏时间自定义时间版-Rust.exe --selftest（结果写 exe 目录 selftest.log）

use std::fs;
use std::path::PathBuf;

use crate::autolearn::AutoLearner;
use crate::calibration::{estimate_offset, FlipSample};
use crate::clock_ocr::{self, ClockTemplates};
use crate::hrclock;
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

pub fn run() -> i32 {
    let mut r = Report { text: String::new(), fails: 0 };
    r.line(&format!("=== {} 自检 ===", APP_NAME));
    test_clock(&mut r);
    test_ocr(&mut r);
    test_calibration(&mut r);
    test_auto_learn(&mut r);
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
    r.line("[2] 时钟识别（合成位图：Consolas 22px 白字深底）");
    let mut tpl = ClockTemplates::new();
    let b1 = draw_clock("23:59:58", 170, 40);
    match clock_ocr::learn(&b1, 170, 40, "23:59:58", &mut tpl) {
        Ok(n) => r.check(true, &format!("学习 23:59:58：记录 {} 位，累计 {}/10", n, tpl.count())),
        Err(e) => r.check(false, &format!("学习 23:59:58：{}", e)),
    }
    let b2 = draw_clock("10:46:27", 170, 40);
    match clock_ocr::learn(&b2, 170, 40, "10:46:27", &mut tpl) {
        Ok(n) => r.check(true, &format!("学习 10:46:27：记录 {} 位，累计 {}/10", n, tpl.count())),
        Err(e) => r.check(false, &format!("学习 10:46:27：{}", e)),
    }
    r.check(tpl.count() == 10, &format!("0-9 模板齐备（{}/10）", tpl.count()));

    let tests = ["19:30:00", "00:00:00", "08:07:06", "12:34:56", "11:11:11", "23:59:59", "09:18:27", "06:45:01"];
    for t in tests {
        let b = draw_clock(t, 170, 40);
        let res = clock_ocr::decode(&b, 170, 40, &tpl);
        let got = if res.ok {
            format!("{}:{}:{}", &res.digits[0..2], &res.digits[2..4], &res.digits[4..6])
        } else {
            format!("ERR {}", res.error)
        };
        r.check(res.ok && got == t, &format!("识别 {} → {}", t, got));
    }

    let dg = clock_ocr::parse_digits(" 20：58：31 ");
    r.check(dg.as_deref() == Some("205831"), "ParseDigits 全角冒号/空格容错");
    r.check(clock_ocr::parse_digits("2:5:3").is_none(), "ParseDigits 拒绝不完整输入 2:5:3");

    // 模板 base64 往返校验
    let strings = tpl.save_to_strings();
    let mut tpl2 = ClockTemplates::new();
    tpl2.load_from_strings(&strings);
    r.check(tpl2.count() == 10, "模板 base64 存档往返 10/10");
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

/// 自动学习（免读数自标定）：用逐秒推进的合成时钟帧流验证 0-9 标签与分钟进位锚点。
fn test_auto_learn(r: &mut Report) {
    r.line("[4] 自动学习（合成时钟帧流：秒循环 + 分钟进位自动标定 0-9）");
    let mut learner = AutoLearner::new();
    let start = 12.0 * 3600.0 + 34.0 * 60.0 + 56.0;
    let mut frames = 0usize;
    for i in 0..=64u32 {
        let t = start + i as f64 * 0.25;
        let total = t as i64;
        let text = format!(
            "{:02}:{:02}:{:02}",
            (total / 3600) % 24,
            (total / 60) % 60,
            total % 60
        );
        let img = draw_clock(&text, 170, 40);
        let masks = match clock_ocr::digit_masks(&img, 170, 40) {
            Ok(m) => m,
            Err(e) => {
                r.check(false, &format!("合成帧 {} 切字失败：{}", text, e));
                return;
            }
        };
        frames += 1;
        learner.push(t, &masks);
        if learner.is_done() {
            break;
        }
    }
    r.line(&format!("  帧流从 12:34:56 起走 {} 帧（0.25s/帧），{}",
        frames, if learner.is_done() { "已自行完成标注" } else { "未完成" }));
    match learner.take_result() {
        Some(tpl) => {
            r.check(tpl.count() == 10, &format!("自动学习得到 0-9 模板（{}/10）", tpl.count()));
            let mut ok_all = true;
            for t in ["19:30:00", "00:00:00", "08:07:06", "12:34:56", "23:59:59"] {
                let b = draw_clock(t, 170, 40);
                let res = clock_ocr::decode(&b, 170, 40, &tpl);
                let got = if res.ok {
                    format!("{}:{}:{}", &res.digits[0..2], &res.digits[2..4], &res.digits[4..6])
                } else {
                    format!("ERR {}", res.error)
                };
                if !res.ok || got != t {
                    ok_all = false;
                    r.line(&format!("  自动模板识别 {} 失败 → {}", t, got));
                }
            }
            r.check(ok_all, "自动学习得到的模板可正确识别 5 组时间");
        }
        None => r.check(false, "自动学习未在 15 秒合成帧流内完成"),
    }
}
