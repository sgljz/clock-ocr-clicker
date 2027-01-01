//! 游戏内时钟识别：亮度 → Otsu 二值化 → 列投影切分字符 → 数字块归一化为 16×24 掩码 → 模板匹配。
//! 只处理 HH:MM:SS 形式的 6 个数字；与 C# 版 ClockOcr.cs 逐项对应。

pub const NORM_W: usize = 16;
pub const NORM_H: usize = 24;
pub const MASK_LEN: usize = NORM_W * NORM_H;

#[derive(Clone, Debug)]
pub struct ClockTemplates {
    pub masks: [Option<Vec<u8>>; 10],
}

impl Default for ClockTemplates {
    fn default() -> Self {
        Self { masks: std::array::from_fn(|_| None) }
    }
}

impl ClockTemplates {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn count(&self) -> usize {
        self.masks.iter().filter(|m| m.is_some()).count()
    }

    pub fn load_from_strings(&mut self, tpl: &[String; 10]) {
        self.masks = std::array::from_fn(|_| None);
        for d in 0..10 {
            if tpl[d].is_empty() {
                continue;
            }
            if let Some(b) = b64_decode(&tpl[d]) {
                if b.len() == MASK_LEN {
                    self.masks[d] = Some(b);
                }
            }
        }
    }

    pub fn save_to_strings(&self) -> [String; 10] {
        std::array::from_fn(|d| match &self.masks[d] {
            Some(m) => b64_encode(m),
            None => String::new(),
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct ClockReadResult {
    pub ok: bool,
    pub error: String,
    pub digits: String,
    pub sec_of_day: i32,
}

impl ClockReadResult {
    pub fn fail(err: impl Into<String>) -> Self {
        Self { ok: false, error: err.into(), digits: String::new(), sec_of_day: 0 }
    }
}

#[derive(Clone, Copy)]
struct Seg {
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    fg: i32,
}

impl Seg {
    fn w(&self) -> i32 {
        self.x1 - self.x0 + 1
    }
    fn h(&self) -> i32 {
        self.y1 - self.y0 + 1
    }
}

/// 解码一整帧 BGRA 图像（top-down 32bpp）中的 HH:MM:SS。
pub fn decode(bgra: &[u8], w: i32, h: i32, tpl: &ClockTemplates) -> ClockReadResult {
    if tpl.count() == 0 {
        return ClockReadResult::fail("还没有数字模板，请先点击“学习数字”");
    }
    let masks = match extract_digit_masks(bgra, w, h) {
        Ok(m) => m,
        Err(e) => return ClockReadResult::fail(e),
    };

    let mut digits = String::new();
    for (i, mask) in masks.iter().enumerate() {
        let mut best: i32 = -1;
        let mut best_sim: i32 = -1;
        for d in 0..10 {
            let Some(m) = &tpl.masks[d] else { continue };
            let sim = similarity(mask, m);
            if sim > best_sim {
                best_sim = sim;
                best = d as i32;
            }
        }
        let ratio = best_sim as f64 / MASK_LEN as f64;
        if best < 0 {
            return ClockReadResult::fail("没有可用数字模板，请先学习数字");
        }
        if ratio < 0.80 {
            return ClockReadResult::fail(format!(
                "第 {} 位数字与模板差异过大（相似度 {:.2}），请重新学习数字",
                i + 1,
                ratio
            ));
        }
        digits.push_str(&best.to_string());
    }

    let hh: i32 = digits[0..2].parse().unwrap_or(-1);
    let mm: i32 = digits[2..4].parse().unwrap_or(-1);
    let ss: i32 = digits[4..6].parse().unwrap_or(-1);
    if !(0..=23).contains(&hh) || !(0..=59).contains(&mm) || !(0..=59).contains(&ss) {
        return ClockReadResult::fail(format!(
            "识别结果不是有效时间：{}:{}:{}",
            &digits[0..2],
            &digits[2..4],
            &digits[4..6]
        ));
    }
    ClockReadResult {
        ok: true,
        error: String::new(),
        digits,
        sec_of_day: hh * 3600 + mm * 60 + ss,
    }
}

/// 用截图上显示的时间读数学习数字模板。一次最多学习画面中出现的数字。
pub fn learn(bgra: &[u8], w: i32, h: i32, hhmmss: &str, tpl: &mut ClockTemplates) -> Result<usize, String> {
    let digits = parse_digits(hhmmss)
        .ok_or_else(|| "请输入当前时钟读数，格式 HH:MM:SS（例如 20:58:31）".to_string())?;
    let masks = extract_digit_masks(bgra, w, h)?;
    let mut n = 0usize;
    for i in 0..6 {
        let d = (digits.as_bytes()[i] - b'0') as usize;
        tpl.masks[d] = Some(masks[i].clone());
        n += 1;
    }
    Ok(n)
}

/// 解析用户输入的 HH:MM:SS（容忍全角冒号、空格、中文“时分秒”等写法），返回 6 位数字串。
pub fn parse_digits(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let mut s: String = trimmed
        .chars()
        .filter(|&c| c != ' ')
        .map(|c| match c {
            '：' => ':',
            '-' | '.' | '。' | '时' | '分' => ':',
            '秒' => '\0',
            other => other,
        })
        .filter(|&c| c != '\0')
        .collect();
    if s.is_empty() {
        return None;
    }
    s = s.replace('：', ":");
    let pure: String = s.chars().filter(|&c| c != ':').collect();
    if pure.len() != 6 || !pure.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if s.contains(':') {
        let p: Vec<&str> = s.split(':').filter(|x| !x.is_empty()).collect();
        if p.len() != 3 {
            return None;
        }
        if p.iter().any(|x| x.chars().count() > 2) {
            return None;
        }
        let pad = |x: &str| -> String {
            let mut t = x.to_string();
            while t.chars().count() < 2 {
                t.insert(0, '0');
            }
            t
        };
        Some(format!("{}{}{}", pad(p[0]), pad(p[1]), pad(p[2])))
    } else {
        Some(pure)
    }
}

fn similarity(a: &[u8], b: &[u8]) -> i32 {
    let mut same = 0i32;
    for i in 0..MASK_LEN {
        if a[i] == b[i] {
            same += 1;
        }
    }
    same
}

/// 提取一帧中 6 位数字的归一化掩码（时十/时个/分十/分个/秒十/秒个）；供自动学习使用。
pub fn digit_masks(bgra: &[u8], w: i32, h: i32) -> Result<Vec<Vec<u8>>, String> {
    extract_digit_masks(bgra, w, h)
}

fn extract_digit_masks(bgra: &[u8], w: i32, h: i32) -> Result<Vec<Vec<u8>>, String> {
    if w < 8 || h < 6 {
        return Err("时钟区域太小，请重新框选".to_string());
    }
    let (wu, hu) = (w as usize, h as usize);
    if bgra.len() < wu * hu * 4 {
        return Err("截图数据不完整".to_string());
    }
    let mut lum = vec![0u8; wu * hu];
    for y in 0..hu {
        let row = &bgra[y * wu * 4..(y + 1) * wu * 4];
        for x in 0..wu {
            let b = row[x * 4] as i32;
            let g = row[x * 4 + 1] as i32;
            let r = row[x * 4 + 2] as i32;
            lum[y * wu + x] = ((r * 77 + g * 150 + b * 29) >> 8) as u8;
        }
    }

    let mut hist = [0i32; 256];
    let mut min_l = 255i32;
    let mut max_l = 0i32;
    for &v in &lum {
        hist[v as usize] += 1;
        if (v as i32) < min_l {
            min_l = v as i32;
        }
        if (v as i32) > max_l {
            max_l = v as i32;
        }
    }
    if max_l - min_l < 24 {
        return Err("时钟区域画面过暗/无明显文字，请确认框选位置与游戏画面".to_string());
    }

    let total = (wu * hu) as i64;
    let mut sum_all = 0i64;
    for i in 0..256 {
        sum_all += i as i64 * hist[i] as i64;
    }
    let mut sum_b = 0f64;
    let mut w_b = 0i64;
    let mut var_max = -1f64;
    let mut thresh = min_l;
    for t in 0..256 {
        w_b += hist[t] as i64;
        if w_b == 0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0 {
            break;
        }
        sum_b += t as f64 * hist[t] as f64;
        let m_b = sum_b / w_b as f64;
        let m_f = (sum_all as f64 - sum_b) / w_f as f64;
        let between = w_b as f64 * w_f as f64 * (m_b - m_f) * (m_b - m_f);
        if between > var_max {
            var_max = between;
            thresh = t as i32;
        }
    }

    let mut fg = vec![false; wu * hu];
    for i in 0..lum.len() {
        fg[i] = lum[i] as i32 > thresh;
    }

    let mut col_cnt = vec![0i32; wu];
    for x in 0..wu {
        let mut c = 0;
        for y in 0..hu {
            if fg[y * wu + x] {
                c += 1;
            }
        }
        col_cnt[x] = c;
    }
    let col_min = ((h as f64 * 0.03) as i32).max(1);

    let mut segs: Vec<Seg> = Vec::new();
    let mut cx = 0i32;
    while cx < w {
        if col_cnt[cx as usize] < col_min {
            cx += 1;
            continue;
        }
        let x0 = cx;
        while cx < w && col_cnt[cx as usize] >= col_min {
            cx += 1;
        }
        let x1 = cx - 1;
        let mut y0 = h;
        let mut y1 = -1i32;
        let mut fgc = 0i32;
        for xx in x0..=x1 {
            for yy in 0..h {
                if fg[(yy * w + xx) as usize] {
                    fgc += 1;
                    if yy < y0 {
                        y0 = yy;
                    }
                    if yy > y1 {
                        y1 = yy;
                    }
                }
            }
        }
        if fgc >= 4 && y1 >= y0 && (y1 - y0 + 1) >= (h / 5).max(3) && (x1 - x0 + 1) >= 1 {
            segs.push(Seg { x0, x1, y0, y1, fg: fgc });
        }
    }

    if segs.len() < 6 {
        return Err(format!(
            "字符切分失败：只找到 {} 个字符块，请紧贴时钟重新框选或等画面稳定后重试",
            segs.len()
        ));
    }

    let mut digits: Vec<Seg> = Vec::new();
    if segs.len() == 6 {
        digits.extend_from_slice(&segs);
    } else if segs.len() == 7 {
        // 有一个冒号没被切出或漏检：去掉最“像冒号”的（前景像素最少的）一段
        let mut idx = 0usize;
        for i in 1..segs.len() {
            if segs[i].fg < segs[idx].fg {
                idx = i;
            }
        }
        let mut other_fg: Vec<i32> = Vec::new();
        for (i, s) in segs.iter().enumerate() {
            if i != idx {
                other_fg.push(s.fg);
            }
        }
        other_fg.sort();
        let median = other_fg[other_fg.len() / 2];
        if segs[idx].fg > (median as f64 * 0.6) as i32 {
            return Err("字符切分异常（7 段且无法判断冒号），请紧贴时钟重新框选".to_string());
        }
        for (i, s) in segs.iter().enumerate() {
            if i != idx {
                digits.push(*s);
            }
        }
    } else {
        // 8 段（含两个冒号）或更多：取前景量最大的 8 段，按 x 排序后按 d d : d d : d d 取数字位
        let mut top = segs.clone();
        top.sort_by(|a, b| b.fg.cmp(&a.fg));
        top.truncate(8);
        top.sort_by(|a, b| a.x0.cmp(&b.x0));
        let pick = [0usize, 1, 3, 4, 6, 7];
        if top.len() < 8 {
            return Err("字符切分结果不是 6 个数字，请紧贴时钟重新框选".to_string());
        }
        for &i in &pick {
            digits.push(top[i]);
        }
    }

    if digits.len() != 6 {
        return Err("字符切分结果不是 6 个数字，请紧贴时钟重新框选".to_string());
    }

    let mut masks = Vec::with_capacity(6);
    for seg in &digits {
        masks.push(normalize(*seg, &fg, wu));
    }
    Ok(masks)
}

/// 把字符块缩放到 NORM_W×NORM_H 的二值掩码（按面积覆盖率取前景，兼顾放大与缩小）。
fn normalize(s: Seg, fg: &[bool], img_w: usize) -> Vec<u8> {
    let mut mask = vec![0u8; MASK_LEN];
    let bw = s.w() as f64;
    let bh = s.h() as f64;
    for ty in 0..NORM_H {
        let sy0 = s.y0 as f64 + ty as f64 * bh / NORM_H as f64;
        let sy1 = s.y0 as f64 + (ty + 1) as f64 * bh / NORM_H as f64;
        let mut py0 = sy0.floor() as i32;
        let mut py1 = sy1.ceil() as i32 - 1;
        if py1 < py0 {
            py1 = py0;
        }
        if py0 < s.y0 {
            py0 = s.y0;
        }
        if py1 > s.y1 {
            py1 = s.y1;
        }
        for tx in 0..NORM_W {
            let sx0 = s.x0 as f64 + tx as f64 * bw / NORM_W as f64;
            let sx1 = s.x0 as f64 + (tx + 1) as f64 * bw / NORM_W as f64;
            let mut px0 = sx0.floor() as i32;
            let mut px1 = sx1.ceil() as i32 - 1;
            if px1 < px0 {
                px1 = px0;
            }
            if px0 < s.x0 {
                px0 = s.x0;
            }
            if px1 > s.x1 {
                px1 = s.x1;
            }
            let mut cnt = 0i32;
            let mut tot = 0i32;
            for yy in py0..=py1 {
                let row_base = yy as usize * img_w;
                for xx in px0..=px1 {
                    tot += 1;
                    if fg[row_base + xx as usize] {
                        cnt += 1;
                    }
                }
            }
            mask[ty * NORM_W + tx] = if cnt * 10 >= tot * 3 { 1 } else { 0 };
        }
    }
    mask
}

const B64_CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    let mut i = 0usize;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | data[i + 2] as u32;
        out.push(B64_CHARS[((n >> 18) & 63) as usize] as char);
        out.push(B64_CHARS[((n >> 12) & 63) as usize] as char);
        out.push(B64_CHARS[((n >> 6) & 63) as usize] as char);
        out.push(B64_CHARS[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let n = (data[i] as u32) << 16;
        out.push(B64_CHARS[((n >> 18) & 63) as usize] as char);
        out.push(B64_CHARS[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(B64_CHARS[((n >> 18) & 63) as usize] as char);
        out.push(B64_CHARS[((n >> 12) & 63) as usize] as char);
        out.push(B64_CHARS[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    let val = |c: u8| -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut i = 0usize;
    while i < clean.len() {
        let c0 = clean[i];
        let c1 = clean[i + 1];
        let c2 = clean[i + 2];
        let c3 = clean[i + 3];
        let v0 = val(c0)? as u32;
        let v1 = val(c1)? as u32;
        let pad2 = c2 == b'=';
        let pad3 = c3 == b'=';
        if pad2 && !pad3 {
            return None;
        }
        let v2 = if pad2 { 0 } else { val(c2)? as u32 };
        let v3 = if pad3 { 0 } else { val(c3)? as u32 };
        let n = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((n >> 16) & 0xFF) as u8);
        if !pad2 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if !pad3 {
            out.push((n & 0xFF) as u8);
        }
        i += 4;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip() {
        for len in [0usize, 1, 2, 3, 4, 5, 6, 383, 384] {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let enc = b64_encode(&data);
            let dec = b64_decode(&enc).expect("decode");
            assert_eq!(dec, data, "len={len}");
        }
        assert_eq!(b64_encode(b"Man"), "TWFu");
        assert_eq!(b64_encode(b"Ma"), "TWE=");
        assert_eq!(b64_encode(b"M"), "TQ==");
        assert!(b64_decode("abc").is_none());
        assert!(b64_decode("!!!!").is_none());
    }

    #[test]
    fn parses_clock_text_variants() {
        assert_eq!(parse_digits(" 20：58：31 ").as_deref(), Some("205831"));
        assert_eq!(parse_digits("20-58-31").as_deref(), Some("205831"));
        assert_eq!(parse_digits("20.58.31").as_deref(), Some("205831"));
        assert_eq!(parse_digits("9:5:3"), None); // 去掉冒号后不足 6 位，与 C# 版一致直接拒绝
        assert_eq!(parse_digits("09:05:03").as_deref(), Some("090503"));
        assert_eq!(parse_digits("205831").as_deref(), Some("205831"));
        assert_eq!(parse_digits("20时58分31秒").as_deref(), Some("205831"));
        assert_eq!(parse_digits("2:5:3"), None);
        assert_eq!(parse_digits("25:58:31"), Some("255831".to_string())); // 有效数字，交给 decode 校验时间范围
        assert_eq!(parse_digits("abcd"), None);
        assert_eq!(parse_digits(""), None);
    }

    #[test]
    fn templates_store_and_restore_base64() {
        let mut t = ClockTemplates::new();
        t.masks[3] = Some(vec![1u8; MASK_LEN]);
        let strings = t.save_to_strings();
        assert!(!strings[3].is_empty());
        assert!(strings[0].is_empty());
        let mut t2 = ClockTemplates::new();
        t2.load_from_strings(&strings);
        assert_eq!(t2.count(), 1);
        assert_eq!(t2.masks[3].as_deref(), Some(&vec![1u8; MASK_LEN][..]));
        // 长度不对的 base64 被忽略
        let bad: [String; 10] = std::array::from_fn(|i| if i == 1 { "AQID".to_string() } else { String::new() });
        t2.load_from_strings(&bad);
        assert_eq!(t2.count(), 0);
    }
}
