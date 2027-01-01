//! 端到端冒烟：用小窗口模拟游戏时钟（真实 GDI 渲染 + 真实屏幕抓取），
//! 走 学习模板 → 实时识别 → 翻转校准 的完整链路。命令行：--e2e

use std::cell::Cell;
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::ptr;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::calibration;
use crate::clock_ocr::{self, ClockTemplates};
use crate::config::Region;
use crate::hrclock;
use crate::screen::grab_rect;
use crate::ui::APP_NAME;
use crate::win32::*;

thread_local! {
    static SIM_INIT: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
}

const SIM_X: i32 = 80;
const SIM_Y: i32 = 80;
const SIM_W: i32 = 170;
const SIM_H: i32 = 40;

struct SimState {
    text: String,
    offset: f64,
}

unsafe extern "system" fn sim_wndproc(hwnd: HWND, msg: UINT, wp: WPARAM, _lp: LPARAM) -> LRESULT {
    if msg == WM_CREATE {
        let p = SIM_INIT.with(|c| c.get());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as isize);
        return 0;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SimState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, _lp);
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
            crate::synth::paint_clock(dc, rc.width(), rc.height(), &st.text);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            if wp == 1 {
                st.text = hrclock::format_sec_no_ms(hrclock::local_sec_of_day() + st.offset);
                InvalidateRect(hwnd, ptr::null(), FALSE);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, _lp),
    }
}

fn pump(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    let mut msg = MSG {
        hwnd: ptr::null_mut(), message: 0, wParam: 0, lParam: 0, time: 0, pt: POINT::default(),
    };
    unsafe {
        while Instant::now() < end {
            while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, 1) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

pub fn run() -> i32 {
    let mut sb = format!("=== {} 端到端自检 ===\r\n", APP_NAME);
    let mut fails = 0usize;
    let must = |cond: bool, what: &str, sb: &mut String, fails: &mut usize| {
        sb.push_str(&format!("  [{}] {}\r\n", if cond { "PASS" } else { "FAIL" }, what));
        if !cond {
            *fails += 1;
        }
    };
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
        unsafe {
            let hinst = GetModuleHandleW(ptr::null());
            let cls = wide("GfqClockSim");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(sim_wndproc),
                cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
                hIcon: ptr::null_mut(),
                hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(), lpszClassName: cls.as_ptr(),
                hIconSm: ptr::null_mut(),
            };
            RegisterClassExW(&wc);
            let mut st = Box::new(SimState { text: "23:59:58".to_string(), offset: 0.137 });
            SIM_INIT.with(|c| c.set(&mut *st as *mut SimState as *mut c_void));
            let hwnd = CreateWindowExW(WS_EX_TOPMOST, cls.as_ptr(), wide(APP_NAME).as_ptr(),
                WS_POPUP | WS_VISIBLE, SIM_X, SIM_Y, SIM_W, SIM_H,
                ptr::null_mut(), ptr::null_mut(), hinst, ptr::null_mut());
            if hwnd.is_null() {
                return Err("无法创建模拟时钟窗口".to_string());
            }
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
            pump(250);

            let mut tpl = ClockTemplates::new();
            let rect = Region { x: SIM_X, y: SIM_Y, w: SIM_W, h: SIM_H };
            let b = grab_rect(rect.x, rect.y, rect.w, rect.h).ok_or("首次截屏失败")?;
            clock_ocr::learn(&b, rect.w, rect.h, "23:59:58", &mut tpl)
                .map_err(|e| format!("学习 23:59:58 失败：{}", e))?;
            st.text = "10:46:27".to_string();
            InvalidateRect(hwnd, ptr::null(), FALSE);
            pump(250);
            let b = grab_rect(rect.x, rect.y, rect.w, rect.h).ok_or("第二次截屏失败")?;
            clock_ocr::learn(&b, rect.w, rect.h, "10:46:27", &mut tpl)
                .map_err(|e| format!("学习 10:46:27 失败：{}", e))?;
            sb.push_str(&format!("learned templates: {}/10\r\n", tpl.count()));
            must(tpl.count() == 10, "两张模拟时钟图学满 0-9 模板", &mut sb, &mut fails);

            // 运行模拟游戏时钟：显示 = floor(本机 + offset)
            SetTimer(hwnd, 1, 40, None);
            pump(1200);

            let b = grab_rect(rect.x, rect.y, rect.w, rect.h).ok_or("运行中截屏失败")?;
            let r = clock_ocr::decode(&b, rect.w, rect.h, &tpl);
            if r.ok {
                sb.push_str(&format!("decode now: {} ({}:{}:{})\r\n", r.digits,
                    &r.digits[0..2], &r.digits[2..4], &r.digits[4..6]));
                must(true, "运行中单帧识别成功", &mut sb, &mut fails);
            } else {
                sb.push_str(&format!("decode now: ERR {}\r\n", r.error));
                must(false, "运行中单帧识别成功", &mut sb, &mut fails);
            }

            // 后台校准 4 秒；主线程泵消息让模拟时钟继续走
            let true_offset = 0.137f64;
            let tpl_for_cal = tpl.clone();
            let (tx, rx) = mpsc::channel();
            let handle = thread::spawn(move || {
                let res = calibration::run_calibration(rect, &tpl_for_cal, 4000);
                let _ = tx.send(res);
            });
            while !handle.is_finished() {
                pump(5);
            }
            let cal = rx.recv().unwrap_or_else(|_| Err("校准线程无返回".to_string()));
            match cal {
                Ok((est, flips)) => {
                    let err_ms = (est - true_offset).abs() * 1000.0;
                    sb.push_str(&format!(
                        "calibration: ok=true est={:.3}s true={:.3}s err={:.1}ms flips={}\r\n",
                        est, true_offset, err_ms, flips));
                    must(err_ms <= 100.0 && flips >= 2, "校准偏差 ≤100ms 且翻转 ≥2 次", &mut sb, &mut fails);
                }
                Err(e) => {
                    sb.push_str(&format!("calibration: ok=false err={}\r\n", e));
                    must(false, "后台校准成功", &mut sb, &mut fails);
                }
            }

            KillTimer(hwnd, 1);
            DestroyWindow(hwnd);
            // 清掉关闭窗口产生的 WM_QUIT
            let mut msg = MSG {
                hwnd: ptr::null_mut(), message: 0, wParam: 0, lParam: 0, time: 0, pt: POINT::default(),
            };
            while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, 1) > 0 {}
            Ok(())
        }
    }));

    match res {
        Err(e) => {
            fails += 1;
            sb.push_str(&format!("E2E EXCEPTION: {:?}\r\n", e));
        }
        Ok(Err(e)) => {
            fails += 1;
            sb.push_str(&format!("E2E ERROR: {}\r\n", e));
        }
        Ok(Ok(())) => {}
    }
    let tail = if fails == 0 {
        "E2E: PASS\r\n".to_string()
    } else {
        format!("E2E: FAIL x{}\r\n", fails)
    };
    sb.push_str(&tail);
    print!("{}", sb);
    let exe_dir = std::env::current_exe()
        .ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let _ = fs::write(exe_dir.join("e2e.log"), &sb);
    if fails == 0 { 0 } else { 1 }
}
