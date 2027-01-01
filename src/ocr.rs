//! PP-OCR 时钟识别引擎（rec-only，ONNX Runtime 动态加载，单 exe 内嵌运行库与模型）。
//!
//! 链路：BGRA 截屏帧（已框选的时钟区域）→ 亮像素行投影裁出文字带 → 双线性缩放到高 48 →
//! 主模型（PP-OCRv6 rec tiny，内嵌字典）CTC 解码 → 提取数字得到 HH:MM:SS；
//! 主模型无法解析为合法时间或平均字符置信度不足时，用复核模型（PP-OCRv4 rec）再识别一次。
//! 全程不需要学习任何数字模板。

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;

const ORT_DLL_NAME: &str = "onnxruntime.dll";
const TEMP_SUBDIR: &str = "GfQueueClockOcrV110";
const ASSET_ORT_DLL: &[u8] = include_bytes!("../assets/onnxruntime.dll");
const MODEL_FAST: &[u8] = include_bytes!("../assets/PP-OCRv6_rec_tiny.onnx");
const MODEL_VERIFY: &[u8] = include_bytes!("../assets/ch_PP-OCRv4_rec_infer.onnx");

/// 识别结果可采信所需的最低平均字符置信度（主模型与复核模型一致）
pub const CONF_THRESHOLD: f32 = 0.80;
/// 行带分割的「墨迹」亮度阈值
pub const INK_THRESHOLD: u32 = 110;
const REC_HEIGHT: usize = 48;
const CROP_PAD: usize = 6;
const BAND_MIN_HEIGHT: usize = 8;
const BAND_MAX_GAP: usize = 1;
const MAX_INPUT_W: usize = 2048;

#[derive(Clone, Debug)]
pub struct ClockReading {
    /// 6 位数字串（HHMMSS）
    pub digits: String,
    /// 识别得到的当日秒数（时*3600+分*60+秒）
    pub sec_of_day: i32,
    /// 模型原始文本（用于日志/排错）
    pub text: String,
    /// 平均字符置信度
    pub conf: f32,
    /// 是否走了复核模型
    pub escalated: bool,
}

#[derive(Clone, Copy)]
struct Band {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

struct SubEngine {
    sess: Session,
    dict: Vec<String>,
}

impl SubEngine {
    fn new(env: &ort::environment::Environment, model: &[u8], threads: usize, label: &str) -> Result<Self, String> {
        let sess = Session::builder(env)
            .map_err(|e| format!("{}：会话构建失败 {}", label, e))?
            .with_optimization_level(GraphOptimizationLevel::All)
            .map_err(|e| format!("{}：优化级别设置失败 {}", label, e))?
            .with_intra_threads(threads)
            .map_err(|e| format!("{}：线程数设置失败 {}", label, e))?
            .commit_from_memory(model)
            .map_err(|e| format!("{}：模型加载失败 {}", label, e))?;
        let dict_raw = {
            let meta = sess.metadata().map_err(|e| format!("{}：模型元数据读取失败 {}", label, e))?;
            meta.custom("character")
                .ok_or_else(|| format!("{}：模型缺少内嵌字典 character", label))?
        };
        let dict: Vec<String> = dict_raw.split('\n').map(|s| s.to_string()).collect();
        if dict.len() < 100 {
            return Err(format!("{}：内嵌字典异常（仅 {} 项）", label, dict.len()));
        }
        Ok(Self { sess, dict })
    }

    /// 对单个文字带做识别，返回（文本，平均字符置信度）
    fn run_line(&mut self, bgra: &[u8], w: usize, h: usize, band: &Band) -> Result<(String, f32), String> {
        let (data, nw) = build_input(bgra, w, h, band);
        if nw == 0 {
            return Ok((String::new(), 0.0));
        }
        let shape = [1usize, 3, REC_HEIGHT, nw];
        let tensor = Tensor::from_array((shape, data))
            .map_err(|e| format!("OCR 张量构造失败：{}", e))?;
        let outputs = self.sess.run(ort::inputs![tensor])
            .map_err(|e| format!("OCR 推理失败：{}", e))?;
        let (shape_ref, vals) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("OCR 输出解析失败：{}", e))?;
        let (line, conf, _n) = decode_ctc(shape_ref, vals, &self.dict);
        Ok((line, conf))
    }
}

struct Engine {
    _env: ort::environment::Environment,
    fast: SubEngine,
    verify: SubEngine,
}

struct OcrBridge {
    engine: Option<Engine>,
    desc: String,
}

impl OcrBridge {
    fn new() -> Self {
        Self { engine: None, desc: String::new() }
    }

    fn ensure_ready(&mut self) -> Result<String, String> {
        if self.engine.is_some() {
            return Ok(self.desc.clone());
        }
        let dll_path = extract_dll().map_err(|e| format!("OCR 运行库解包失败：{}", e))?;
        let env = ort::init_from(&dll_path)
            .map_err(|e| format!("OCR 运行库加载失败（{}）：{}", dll_path.display(), e))?
            .build()
            .map_err(|e| format!("OCR 运行环境初始化失败：{}", e))?;
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
        let fast = SubEngine::new(&env, MODEL_FAST, threads, "主识别 PP-OCRv6_rec_tiny")?;
        let verify = SubEngine::new(&env, MODEL_VERIFY, threads, "复核 PP-OCRv4_rec")?;
        self.desc = format!("PP-OCRv6 tiny + PP-OCRv4 复核（{} 线程）", threads);
        self.engine = Some(Engine { _env: env, fast, verify });
        Ok(self.desc.clone())
    }

    fn recognize(&mut self, bgra: &[u8], w: usize, h: usize) -> Result<ClockReading, String> {
        self.ensure_ready()?;
        let eng = self.engine.as_mut().ok_or_else(|| "OCR 引擎未就绪".to_string())?;
        let band = pick_band(bgra, w, h).unwrap_or(Band { x0: 0, y0: 0, x1: w, y1: h });

        let (fast_text, fast_conf) = eng.fast.run_line(bgra, w, h, &band)?;
        if let Some((digits, sec_of_day)) = parse_clock_text(&fast_text) {
            if fast_conf >= CONF_THRESHOLD {
                return Ok(ClockReading {
                    digits,
                    sec_of_day,
                    text: fast_text,
                    conf: fast_conf,
                    escalated: false,
                });
            }
        }
        // 主模型未得到可信结果：用复核模型再识别一次
        let (v_text, v_conf) = eng.verify.run_line(bgra, w, h, &band)?;
        if let Some((digits, sec_of_day)) = parse_clock_text(&v_text) {
            if v_conf >= CONF_THRESHOLD {
                return Ok(ClockReading {
                    digits,
                    sec_of_day,
                    text: v_text,
                    conf: v_conf,
                    escalated: true,
                });
            }
        }
        Err(format!(
            "OCR 识别失败：主模型读作「{}」（置信度 {:.2}），复核读作「{}」（置信度 {:.2}）",
            fast_text, fast_conf, v_text, v_conf
        ))
    }
}

static GLOBAL: OnceLock<Mutex<OcrBridge>> = OnceLock::new();

fn global() -> &'static Mutex<OcrBridge> {
    GLOBAL.get_or_init(|| Mutex::new(OcrBridge::new()))
}

/// 初始化 OCR 引擎（首次会解包 onnxruntime.dll 并加载两个模型），返回引擎描述。
pub fn ensure_ready() -> Result<String, String> {
    let mut g = global().lock().map_err(|_| "OCR 引擎锁异常".to_string())?;
    g.ensure_ready()
}

/// 识别一帧时钟区域（BGRA，top-down 32bpp）。不修改任何全局模板。
pub fn recognize_clock(bgra: &[u8], w: i32, h: i32) -> Result<ClockReading, String> {
    if w <= 0 || h <= 0 {
        return Err("时钟区域尺寸无效".to_string());
    }
    let (wu, hu) = (w as usize, h as usize);
    if bgra.len() < wu * hu * 4 {
        return Err("截图数据不完整".to_string());
    }
    let mut g = global().lock().map_err(|_| "OCR 引擎锁异常".to_string())?;
    g.recognize(bgra, wu, hu)
}

/// 从 OCR 文本中解析 HH:MM:SS：只取 ASCII 数字，要求恰好 6 位且时/分/秒范围合法。
pub fn parse_clock_text(text: &str) -> Option<(String, i32)> {
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 6 {
        return None;
    }
    let hh: i32 = digits[0..2].parse().ok()?;
    let mm: i32 = digits[2..4].parse().ok()?;
    let ss: i32 = digits[4..6].parse().ok()?;
    if !(0..=23).contains(&hh) || !(0..=59).contains(&mm) || !(0..=59).contains(&ss) {
        return None;
    }
    Some((digits, hh * 3600 + mm * 60 + ss))
}

fn extract_dll() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(TEMP_SUBDIR);
    fs::create_dir_all(&dir).map_err(|e| format!("创建临时目录失败：{}", e))?;
    let path = dir.join(ORT_DLL_NAME);
    let ok = fs::metadata(&path).map(|m| m.len() as usize == ASSET_ORT_DLL.len()).unwrap_or(false);
    if ok {
        return Ok(path);
    }
    let tmp = dir.join(format!("{}.{}.tmp", ORT_DLL_NAME, std::process::id()));
    fs::write(&tmp, ASSET_ORT_DLL).map_err(|e| format!("写入临时文件失败：{}", e))?;
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&tmp);
        let ok = fs::metadata(&path).map(|m| m.len() as usize == ASSET_ORT_DLL.len()).unwrap_or(false);
        if !ok {
            return Err("写入运行库失败（同名文件被占用或权限不足）".to_string());
        }
    }
    Ok(path)
}

/// 在时钟区域内用亮像素行投影裁出墨迹最重的一条文字带（单行时钟）；没有则返回 None（用整块区域）。
fn pick_band(bgra: &[u8], w: usize, h: usize) -> Option<Band> {
    if w == 0 || h == 0 || bgra.len() < w * h * 4 {
        return None;
    }
    let mut row_cnt = vec![0u32; h];
    let mut row_min = vec![u32::MAX; h];
    let mut row_max = vec![0u32; h];
    for y in 0..h {
        let base = y * w * 4;
        let mut cnt = 0u32;
        let mut mn = u32::MAX;
        let mut mx = 0u32;
        for x in 0..w {
            let p = base + x * 4;
            let b = bgra[p] as u32;
            let g = bgra[p + 1] as u32;
            let r = bgra[p + 2] as u32;
            let lum = (r * 77 + g * 150 + b * 29) >> 8;
            if lum >= INK_THRESHOLD {
                cnt += 1;
                if mn == u32::MAX {
                    mn = x as u32;
                }
                mx = x as u32;
            }
        }
        row_cnt[y] = cnt;
        row_min[y] = mn;
        row_max[y] = mx;
    }
    let mut best: Option<(u64, Band)> = None;
    let mut y = 0usize;
    while y < h {
        if row_cnt[y] == 0 {
            y += 1;
            continue;
        }
        let y0 = y;
        let mut y1 = y;
        let mut gap = 0usize;
        let mut yy = y + 1;
        while yy < h {
            if row_cnt[yy] > 0 {
                y1 = yy;
                gap = 0;
            } else {
                gap += 1;
                if gap > BAND_MAX_GAP {
                    break;
                }
            }
            yy += 1;
        }
        y = yy;
        if y1 + 1 - y0 < BAND_MIN_HEIGHT {
            continue;
        }
        let mut l = u32::MAX;
        let mut r = 0u32;
        let mut ink = 0u64;
        for row in y0..=y1 {
            if row_cnt[row] > 0 {
                ink += row_cnt[row] as u64;
                l = l.min(row_min[row]);
                r = r.max(row_max[row]);
            }
        }
        if l == u32::MAX || r + 1 - l < 4 {
            continue;
        }
        let x0 = (l as usize).saturating_sub(CROP_PAD);
        let x1 = (r as usize + 1 + CROP_PAD).min(w);
        let by0 = y0.saturating_sub(CROP_PAD);
        let by1 = (y1 + 1 + CROP_PAD).min(h);
        let band = Band { x0, y0: by0, x1, y1: by1 };
        if best.map_or(true, |(bi, _)| ink > bi) {
            best = Some((ink, band));
        }
    }
    best.map(|(_, b)| b)
}

/// 文字带裁剪 → 双线性缩放到高 48 → BGR 三通道归一化 [-1,1] 的 NCHW 输入。
fn build_input(bgra: &[u8], w: usize, h: usize, b: &Band) -> (Vec<f32>, usize) {
    let cw = b.x1.saturating_sub(b.x0);
    let ch = b.y1.saturating_sub(b.y0);
    if cw < 2 || ch < 2 || b.x1 > w || b.y1 > h {
        return (Vec::new(), 0);
    }
    let nw = (((REC_HEIGHT as f64) * cw as f64 / ch as f64).ceil() as usize).clamp(1, MAX_INPUT_W);
    let plane = REC_HEIGHT * nw;
    let mut data = vec![0f32; 3 * plane];
    let scale_x = cw as f32 / nw as f32;
    let scale_y = ch as f32 / REC_HEIGHT as f32;

    let mut xs0 = vec![0usize; nw];
    let mut xs1 = vec![0usize; nw];
    let mut xf = vec![0f32; nw];
    for dx in 0..nw {
        let f = ((dx as f32 + 0.5) * scale_x - 0.5).clamp(0.0, (cw - 1) as f32);
        let i0 = (f.floor() as usize).min(cw - 1);
        xs0[dx] = i0;
        xs1[dx] = (i0 + 1).min(cw - 1);
        xf[dx] = f - i0 as f32;
    }
    let inv = 1.0f32 / 127.5f32;
    for dy in 0..REC_HEIGHT {
        let f = ((dy as f32 + 0.5) * scale_y - 0.5).clamp(0.0, (ch - 1) as f32);
        let j0 = (f.floor() as usize).min(ch - 1);
        let j1 = (j0 + 1).min(ch - 1);
        let yf = f - j0 as f32;
        let row0 = (b.y0 + j0) * w;
        let row1 = (b.y0 + j1) * w;
        let out_base = dy * nw;
        for dx in 0..nw {
            let x0 = b.x0 + xs0[dx];
            let x1 = b.x0 + xs1[dx];
            let tx = xf[dx];
            let w00 = (1.0 - tx) * (1.0 - yf);
            let w10 = tx * (1.0 - yf);
            let w01 = (1.0 - tx) * yf;
            let w11 = tx * yf;
            let p00 = (row0 + x0) * 4;
            let p10 = (row0 + x1) * 4;
            let p01 = (row1 + x0) * 4;
            let p11 = (row1 + x1) * 4;
            let idx = out_base + dx;
            for c in 0..3 {
                let v = bgra[p00 + c] as f32 * w00
                    + bgra[p10 + c] as f32 * w10
                    + bgra[p01 + c] as f32 * w01
                    + bgra[p11 + c] as f32 * w11;
                data[c * plane + idx] = v * inv - 1.0;
            }
        }
    }
    (data, nw)
}

/// CTC 贪婪解码：blank=0，字典从 1 起，超界索引视为空格。
fn decode_ctc(shape: &[i64], vals: &[f32], dict: &[String]) -> (String, f32, usize) {
    if shape.len() < 3 {
        return (String::new(), 0.0, 0);
    }
    let t_len = shape[1] as usize;
    let classes = shape[2] as usize;
    if classes == 0 || t_len == 0 || vals.len() < t_len * classes {
        return (String::new(), 0.0, 0);
    }
    let mut out = String::new();
    let mut sum = 0f32;
    let mut cnt = 0usize;
    let mut prev = usize::MAX;
    for t in 0..t_len {
        let row = &vals[t * classes..(t + 1) * classes];
        let mut bi = 0usize;
        let mut bv = f32::MIN;
        for (i, &v) in row.iter().enumerate() {
            if v > bv {
                bv = v;
                bi = i;
            }
        }
        if bi != 0 && bi != prev {
            if bi - 1 < dict.len() {
                out.push_str(&dict[bi - 1]);
            } else {
                out.push(' ');
            }
            sum += bv;
            cnt += 1;
        }
        prev = bi;
    }
    let conf = if cnt > 0 { sum / cnt as f32 } else { 0.0 };
    (out, conf, cnt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_clock_text_variants() {
        assert_eq!(parse_clock_text("19:30:00"), Some(("193000".to_string(), 19 * 3600 + 30 * 60)));
        assert_eq!(parse_clock_text(" 23：59：59 "), Some(("235959".to_string(), 23 * 3600 + 59 * 60 + 59)));
        assert_eq!(parse_clock_text("00:00:00"), Some(("000000".to_string(), 0)));
        assert_eq!(parse_clock_text("0193000"), None); // 7 位数字
        assert_eq!(parse_clock_text("19 30 00"), Some(("193000".to_string(), 19 * 3600 + 1800)));
        assert_eq!(parse_clock_text("19:3:00"), None); // 5 位数字
        assert_eq!(parse_clock_text("24:00:00"), None); // 时越界
        assert_eq!(parse_clock_text("19:60:00"), None); // 分越界
        assert_eq!(parse_clock_text("19:30:60"), None); // 秒越界
        assert_eq!(parse_clock_text(""), None);
        assert_eq!(parse_clock_text("abc"), None);
        assert_eq!(parse_clock_text("时间19:30:00"), Some(("193000".to_string(), 19 * 3600 + 1800)));
    }
}
