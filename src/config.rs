//! 配置持久化：exe 同目录 GfQueueHelper.ini（key=value，UTF-8），键名与 C# 版逐一对应。

use std::fs;
use std::path::Path;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Region {
    pub fn is_valid(self) -> bool {
        self.w >= 8 && self.h >= 4
    }

    pub fn rect_text(&self) -> String {
        format!("x={}, y={}, {}×{}", self.x, self.y, self.w, self.h)
    }
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub clock_rect: Region,
    pub click_x: i32,
    pub click_y: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
    pub milli: i32,
    pub count: i32,
    pub interval: i32,
    /// 10 个数字模板的 base64 字符串（空串表示未学习）
    pub templates: [String; 10],
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            clock_rect: Region::default(),
            click_x: -1,
            click_y: -1,
            hour: 19,
            minute: 30,
            second: 0,
            milli: 0,
            count: 3,
            interval: 60,
            templates: std::array::from_fn(|_| String::new()),
        }
    }
}

fn clamp(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo { lo } else if v > hi { hi } else { v }
}

impl AppConfig {
    pub fn has_clock_rect(&self) -> bool {
        self.clock_rect.is_valid()
    }

    pub fn has_click_point(&self) -> bool {
        self.click_x >= 0 && self.click_y >= 0
    }

    pub fn parse(text: &str) -> Self {
        let mut cfg = Self::default();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for raw in text.lines() {
            let Some((k, v)) = raw.split_once('=') else { continue };
            let k = k.trim();
            let v = v.trim();
            match k {
                "rect" => {
                    let p: Vec<&str> = v.split(',').collect();
                    if p.len() == 4 {
                        if let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
                            p[0].trim().parse::<i32>(),
                            p[1].trim().parse::<i32>(),
                            p[2].trim().parse::<i32>(),
                            p[3].trim().parse::<i32>(),
                        ) {
                            if w > 0 && h > 0 {
                                cfg.clock_rect = Region { x, y, w, h };
                            }
                        }
                    }
                }
                "clickx" => {
                    if let Ok(t) = v.parse::<i32>() {
                        cfg.click_x = t;
                    }
                }
                "clicky" => {
                    if let Ok(t) = v.parse::<i32>() {
                        cfg.click_y = t;
                    }
                }
                "h" => {
                    if let Ok(t) = v.parse::<i32>() {
                        cfg.hour = clamp(t, 0, 23);
                    }
                }
                "m" => {
                    if let Ok(t) = v.parse::<i32>() {
                        cfg.minute = clamp(t, 0, 59);
                    }
                }
                "s" => {
                    if let Ok(t) = v.parse::<i32>() {
                        cfg.second = clamp(t, 0, 59);
                    }
                }
                "ms" => {
                    if let Ok(t) = v.parse::<i32>() {
                        cfg.milli = clamp(t, 0, 999);
                    }
                }
                "count" => {
                    if let Ok(t) = v.parse::<i32>() {
                        cfg.count = clamp(t, 1, 20);
                    }
                }
                "interval" => {
                    if let Ok(t) = v.parse::<i32>() {
                        cfg.interval = clamp(t, 10, 1000);
                    }
                }
                _ => {
                    if let Some(rest) = k.strip_prefix("tpl") {
                        if let Ok(d) = rest.parse::<usize>() {
                            if d < 10 && !v.is_empty() {
                                cfg.templates[d] = v.to_string();
                            }
                        }
                    }
                }
            }
        }
        cfg
    }

    pub fn load(path: &Path) -> Self {
        match fs::read(path) {
            Ok(bytes) => Self::parse(&String::from_utf8_lossy(&bytes)),
            Err(_) => Self::default(),
        }
    }

    pub fn to_text(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        lines.push(format!(
            "rect={},{},{},{}",
            self.clock_rect.x, self.clock_rect.y, self.clock_rect.w, self.clock_rect.h
        ));
        lines.push(format!("clickx={}", self.click_x));
        lines.push(format!("clicky={}", self.click_y));
        lines.push(format!("h={}", self.hour));
        lines.push(format!("m={}", self.minute));
        lines.push(format!("s={}", self.second));
        lines.push(format!("ms={}", self.milli));
        lines.push(format!("count={}", self.count));
        lines.push(format!("interval={}", self.interval));
        for d in 0..10 {
            if !self.templates[d].is_empty() {
                lines.push(format!("tpl{}={}", d, self.templates[d]));
            }
        }
        let mut out = lines.join("\r\n");
        out.push_str("\r\n");
        out
    }

    pub fn save(&self, path: &Path) {
        let text = self.to_text();
        let mut tmp_name = path.as_os_str().to_os_string();
        tmp_name.push(".tmp");
        let tmp = std::path::PathBuf::from(tmp_name);
        if fs::write(&tmp, text).is_ok() {
            let _ = fs::remove_file(path);
            let _ = fs::rename(&tmp, path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_csharp_style_ini() {
        let text = "\u{feff}# comment\r\nrect=10,20,170,40\r\nclickx=800\r\nclicky=600\r\nh=7\r\nm=65\r\ns=-3\r\nms=1200\r\ncount=99\r\ninterval=1\r\ntpl3=AQID\r\ntpl10=bad\r\ntpl8=\r\n";
        let c = AppConfig::parse(text);
        assert_eq!(c.clock_rect, Region { x: 10, y: 20, w: 170, h: 40 });
        assert_eq!(c.click_x, 800);
        assert_eq!(c.click_y, 600);
        assert_eq!(c.hour, 7);
        assert_eq!(c.minute, 59);
        assert_eq!(c.second, 0);
        assert_eq!(c.milli, 999);
        assert_eq!(c.count, 20);
        assert_eq!(c.interval, 10);
        assert_eq!(c.templates[3], "AQID");
        assert!(c.templates[8].is_empty());
    }

    #[test]
    fn roundtrips_and_omits_empty_templates() {
        let mut c = AppConfig::default();
        c.clock_rect = Region { x: 1, y: 2, w: 170, h: 40 };
        c.click_x = 500;
        c.click_y = 400;
        c.hour = 19;
        c.minute = 30;
        c.milli = 50;
        c.templates[0] = "abc=".to_string();
        c.templates[9] = "xyz".to_string();
        let t = c.to_text();
        assert!(t.contains("tpl0=abc=\r\n"));
        assert!(t.contains("tpl9=xyz\r\n"));
        assert!(!t.contains("tpl1="));
        let back = AppConfig::parse(&t);
        assert_eq!(back.clock_rect, c.clock_rect);
        assert_eq!(back.click_x, 500);
        assert_eq!(back.milli, 50);
        assert_eq!(back.templates[0], "abc=");
        assert_eq!(back.templates[9], "xyz");
    }

    #[test]
    fn defaults_and_invalid_rect_ignored() {
        let c = AppConfig::parse("rect=1,2,3,0\r\nclickx=abc\r\n");
        assert!(!c.has_clock_rect());
        assert!(!c.has_click_point());
        assert_eq!(c.hour, 19);
        assert_eq!(c.minute, 30);
        assert_eq!(c.count, 3);
        assert_eq!(c.interval, 60);
    }
}
