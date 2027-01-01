//! 时钟偏差估计：检测显示秒的翻转，取多次翻转的中点估计“游戏时钟 − 本机时钟”。
//! 时钟读数由内嵌 PP-OCR 逐帧识别（无需数字模板）。

use std::thread;
use std::time::Duration;

use crate::config::Region;
use crate::hrclock;
use crate::ocr;
use crate::screen::ScreenCapture;

#[derive(Clone, Copy, Debug)]
pub struct FlipSample {
    /// 观测到的本地当日秒（含小数）
    pub local_sec: f64,
    /// 该帧识别到的游戏时钟当日秒（整秒）
    pub game_sec: i32,
}

pub fn normalize_offset(mut off: f64) -> f64 {
    off %= 86400.0;
    if off > 43200.0 {
        off -= 86400.0;
    }
    if off <= -43200.0 {
        off += 86400.0;
    }
    off
}

/// 返回 (偏差秒, 捕捉到的翻转次数)
pub fn estimate_offset(samples: &[FlipSample]) -> Result<(f64, i32), String> {
    if samples.len() < 2 {
        return Err("采样点不足".to_string());
    }
    let mut offs: Vec<f64> = Vec::new();
    for i in 1..samples.len() {
        let a = samples[i - 1];
        let b = samples[i];
        if b.local_sec <= a.local_sec {
            continue;
        }
        if b.local_sec - a.local_sec > 0.30 {
            continue; // 中间断了太久，翻转时刻估计不可信
        }
        let d = ((b.game_sec - a.game_sec) % 86400 + 86400) % 86400;
        if d != 1 {
            continue;
        }
        let t_flip = (a.local_sec + b.local_sec) * 0.5;
        let off = normalize_offset(b.game_sec as f64 - t_flip);
        offs.push(off);
    }
    let flips = offs.len() as i32;
    if offs.len() < 2 {
        return Err("捕捉到的秒翻转不足（可能识别失败或采样过短）".to_string());
    }
    offs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Ok((offs[offs.len() / 2], flips))
}

/// 后台采样：对时钟区域连续截屏并用 OCR 识别，喂给 estimate_offset。
/// 返回 (偏差秒, 翻转次数)；失败返回面向用户的原因。
pub fn run_calibration(rect: Region, duration_ms: u32) -> Result<(f64, i32), String> {
    ocr::ensure_ready().map_err(|e| format!("OCR 引擎加载失败：{}", e))?;
    let cap = ScreenCapture::new(rect.w, rect.h).ok_or_else(|| "采样期间无法截屏：无法创建截图缓冲".to_string())?;
    let mut samples: Vec<FlipSample> = Vec::new();
    let end = hrclock::local_sec_of_day() + duration_ms as f64 / 1000.0;
    let mut total = 0usize;
    let mut fail = 0usize;
    let mut last_err = String::new();

    while hrclock::local_sec_of_day() < end {
        let t0 = hrclock::local_sec_of_day();
        if cap.grab(rect.x, rect.y) {
            let r = ocr::recognize_clock(cap.bgra(), rect.w, rect.h);
            let t1 = hrclock::local_sec_of_day();
            total += 1;
            match r {
                Ok(rd) => {
                    samples.push(FlipSample {
                        local_sec: (t0 + t1) * 0.5,
                        game_sec: rd.sec_of_day,
                    });
                }
                Err(e) => {
                    fail += 1;
                    last_err = e;
                }
            }
        } else {
            fail += 1;
            last_err = "截屏失败".to_string();
        }
        thread::sleep(Duration::from_millis(8));
    }

    if total == 0 {
        return Err(format!("采样期间无法截屏：{}", last_err));
    }

    match estimate_offset(&samples) {
        Ok((off, flips)) => Ok((off, flips)),
        Err(mut e) => {
            if fail > 0 && !last_err.is_empty() {
                e.push_str("；最近一次识别失败原因：");
                e.push_str(&last_err);
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_known_offset_from_synthetic_samples() {
        for &true_offset in &[0.137f64, -0.234f64] {
            let base = if true_offset > 0.0 { 100.0 } else { 200.5 };
            let mut samples = Vec::new();
            let mut t = base;
            while t < base + 5.0 {
                samples.push(FlipSample {
                    local_sec: t,
                    game_sec: (t + true_offset).floor() as i32,
                });
                t += 0.015;
            }
            let (off, flips) = estimate_offset(&samples).expect("ok");
            assert!(flips >= 4, "flips={flips}");
            assert!((off - true_offset).abs() <= 0.012, "off={off} true={true_offset}");
        }
    }

    #[test]
    fn drops_gap_samples() {
        let samples = vec![
            FlipSample { local_sec: 10.0, game_sec: 100 },
            FlipSample { local_sec: 12.0, game_sec: 101 },
        ];
        assert!(estimate_offset(&samples).is_err());
    }

    #[test]
    fn normalizes_offset_to_signed_half_day() {
        assert!((normalize_offset(86399.0) - (-1.0)).abs() < 1e-9);
        assert!((normalize_offset(43201.0) - (-43199.0)).abs() < 1e-9);
    }
}
