#![windows_subsystem = "windows"]

mod calibration;
mod config;
mod e2e;
mod elevate;
mod hrclock;
mod ocr;
mod png;
mod region;
mod screen;
mod selftest;
mod synth;
mod ui;
mod win32;

use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;

use crate::win32::*;

const INI_NAME: &str = "ClockClicker.ini";
const LEGACY_INI_NAME: &str = "GfQueueHelper.ini";

fn ini_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("时钟识别定时点击.exe"));
    let dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let new_path = dir.join(INI_NAME);
    if !new_path.exists() {
        let legacy = dir.join(LEGACY_INI_NAME);
        if legacy.exists() && fs::rename(&legacy, &new_path).is_err() {
            return legacy;
        }
    }
    new_path
}

fn main() {
    win32::set_dpi_awareness();
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("");
    if mode.eq_ignore_ascii_case("--selftest") {
        unsafe { AttachConsole(u32::MAX); }
        std::process::exit(selftest::run());
    }
    if mode.eq_ignore_ascii_case("--e2e") {
        unsafe { AttachConsole(u32::MAX); }
        std::process::exit(e2e::run());
    }
    if mode.eq_ignore_ascii_case("--smoke") {
        unsafe { AttachConsole(u32::MAX); }
        let tmp = std::env::temp_dir().join("clock_clicker_smoke.ini");
        let _ = fs::remove_file(&tmp);
        std::process::exit(ui::run(tmp, true));
    }

    std::panic::set_hook(Box::new(|info| {
        let mut msg = format!("{}", info);
        if let Ok(dir) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(dir).join("ClockClicker");
            let _ = fs::create_dir_all(&p);
            let _ = fs::write(p.join("crash.log"), format!("{}\r\n", msg));
        }
        unsafe {
            let t = wide(&msg);
            let c = wide(ui::APP_NAME);
            MessageBoxW(ptr::null_mut(), t.as_ptr(), c.as_ptr(), MB_ICONERROR);
        }
        msg.clear();
    }));

    elevate::ensure_admin();
    std::process::exit(ui::run(ini_path(), false));
}
