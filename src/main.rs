#![windows_subsystem = "windows"]

mod autolearn;
mod calibration;
mod clock_ocr;
mod config;
mod e2e;
mod elevate;
mod hrclock;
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

fn ini_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("GfQueueHelper.exe"));
    exe.parent()
        .unwrap_or_else(|| Path::new("."))
        .join("GfQueueHelper.ini")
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
        let tmp = std::env::temp_dir().join("gfq_clock_smoke.ini");
        let _ = fs::remove_file(&tmp);
        std::process::exit(ui::run(tmp, true));
    }

    std::panic::set_hook(Box::new(|info| {
        let mut msg = format!("{}", info);
        if let Ok(dir) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(dir).join("GfQueueHelper");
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
