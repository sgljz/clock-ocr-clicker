//! 高精度本地时基：用 std::time::Instant（QPC）走时 + GetSystemTimePreciseAsFileTime 锚定，
//! 得到带毫秒小数的“本地当日秒数”，避免 GetLocalTime / DateTime.Now 的毫秒量化误差。

use std::sync::OnceLock;
use std::time::Instant;

use crate::win32::*;

struct ClockBase {
    base_sec_of_day: f64,
    anchor: Instant,
}

static CLOCK: OnceLock<ClockBase> = OnceLock::new();

fn init_clock() -> ClockBase {
    let mut ft = FILETIME::default();
    let mut st_utc = SYSTEMTIME::default();
    let mut st_local = SYSTEMTIME::default();
    unsafe {
        GetSystemTimePreciseAsFileTime(&mut ft);
        let _ = FileTimeToSystemTime(&ft, &mut st_utc);
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &st_utc, &mut st_local) == FALSE {
            st_local = st_utc;
        }
    }
    let whole_ms = st_local.wHour as i64 * 3_600_000
        + st_local.wMinute as i64 * 60_000
        + st_local.wSecond as i64 * 1000
        + st_local.wMilliseconds as i64;
    // FILETIME 的 100ns 余数补回毫秒以下的部分
    let sub_ms = (ft.to_u64() % 10_000) as f64 / 10_000_000.0;
    ClockBase {
        base_sec_of_day: whole_ms as f64 / 1000.0 + sub_ms,
        anchor: Instant::now(),
    }
}

/// 本地时间自当日 0 点起的秒数（含毫秒小数）。
pub fn local_sec_of_day() -> f64 {
    let c = CLOCK.get_or_init(init_clock);
    c.base_sec_of_day + c.anchor.elapsed().as_secs_f64()
}

fn norm_day(v: f64) -> f64 {
    let mut s = v % 86400.0;
    if s < 0.0 {
        s += 86400.0;
    }
    s
}

/// 把当日秒数格式化为 HH:MM:SS.fff（自动对 86400 取模，四舍五入到毫秒）。
pub fn format_sec(sec_of_day: f64) -> String {
    let s = norm_day(sec_of_day);
    let mut ms = (s * 1000.0 + 0.5) as i64;
    if ms >= 86_400_000 {
        ms %= 86_400_000;
    }
    let ms_part = ms % 1000;
    ms /= 1000;
    let ss = ms % 60;
    ms /= 60;
    let mm = ms % 60;
    let hh = ms / 60;
    format!("{:02}:{:02}:{:02}.{:03}", hh, mm, ss, ms_part)
}

/// 把当日秒数格式化为 HH:MM:SS（截断到秒）。
pub fn format_sec_no_ms(sec_of_day: f64) -> String {
    let s = norm_day(sec_of_day);
    let t = s as i64;
    format!("{:02}:{:02}:{:02}", t / 3600, (t % 3600) / 60, t % 60)
}

/// 浮点取模（结果在 [0, m) 内），对应 C# 的 v - Math.Floor(v / m) * m。
pub fn mod_positive(v: f64, m: f64) -> f64 {
    v - (v / m).floor() * m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_seconds_with_wraparound() {
        assert_eq!(format_sec(19.0 * 3600.0 + 30.0 * 60.0 + 0.123), "19:30:00.123");
        assert_eq!(format_sec(23.0 * 3600.0 + 59.0 * 60.0 + 59.9996), "00:00:00.000");
        assert_eq!(format_sec_no_ms(23.0 * 3600.0 + 59.0 * 60.0 + 59.9), "23:59:59");
        assert_eq!(format_sec(-1.234), "23:59:58.766");
    }

    #[test]
    fn clock_advances_in_real_time() {
        let a = local_sec_of_day();
        std::thread::sleep(std::time::Duration::from_millis(120));
        let b = local_sec_of_day();
        let d = b - a;
        assert!(d > 0.09 && d < 0.4, "delta={d}");
    }
}
