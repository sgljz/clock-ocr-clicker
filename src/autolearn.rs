//! 自动学习数字模板（免输入读数）：
//! 连续抓取时钟区域，对“秒的个位”字形聚类；当检测到分钟位字形变化（秒走过 59→00）时，
//! 锚定该帧秒为 00，随后按秒递增顺序把各字形簇自动标注为 0-9，凑齐 10 个数字模板。
//! 依赖：时钟带秒且在走动；秒十位/分钟位与秒个位同字体（与现有全局 0-9 模板一致）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::clock_ocr::{self, ClockTemplates, MASK_LEN};
use crate::config::Region;
use crate::hrclock;
use crate::screen::ScreenCapture;

/// 字形归入同一簇的相似度阈值（与 decode 的识别阈值一致）
pub const CLUSTER_SIM: f64 = 0.80;
/// 抓帧间隔
pub const CAPTURE_INTERVAL_MS: u64 = 80;
/// 单次自动学习的时限（秒），超时判失败
pub const DEFAULT_TIME_LIMIT_MS: u32 = 180_000;
const MAX_CLUSTERS: usize = 16;
const MAX_FRAME_GAP_SEC: f64 = 0.60;

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub clusters: usize,
    pub labeled: usize,
    pub anchored: bool,
}

pub enum AutoLearnOutcome {
    Done { tpl: ClockTemplates, elapsed_ms: u64 },
    Canceled,
    Failed(String),
}

struct Cluster {
    sum: Vec<u16>,
    count: u32,
}

impl Cluster {
    fn new(mask: &[u8]) -> Self {
        let sum = mask.iter().map(|&v| if v != 0 { 1u16 } else { 0u16 }).collect();
        Self { sum, count: 1 }
    }
    fn add(&mut self, mask: &[u8]) {
        if self.sum.len() != MASK_LEN || mask.len() != MASK_LEN {
            return;
        }
        for i in 0..MASK_LEN {
            if mask[i] != 0 {
                self.sum[i] = self.sum[i].saturating_add(1);
            }
        }
        self.count = self.count.saturating_add(1);
    }
    /// 逐像素多数表决得到簇的代表掩码
    fn mask(&self) -> Vec<u8> {
        (0..MASK_LEN)
            .map(|i| if (self.sum[i] as u32) * 2 >= self.count { 1 } else { 0 })
            .collect()
    }
}

fn sim(a: &[u8], b: &[u8]) -> f64 {
    if a.len() != MASK_LEN || b.len() != MASK_LEN {
        return 0.0;
    }
    let mut same = 0usize;
    for i in 0..MASK_LEN {
        if (a[i] != 0) == (b[i] != 0) {
            same += 1;
        }
    }
    same as f64 / MASK_LEN as f64
}

fn classify(clusters: &mut Vec<Cluster>, mask: &[u8]) -> usize {
    let mut best: Option<(usize, f64)> = None;
    for (i, c) in clusters.iter().enumerate() {
        let s = sim(mask, &c.mask());
        if best.map_or(true, |(_, bs)| s > bs) {
            best = Some((i, s));
        }
    }
    if let Some((i, s)) = best {
        if s >= CLUSTER_SIM {
            clusters[i].add(mask);
            return i;
        }
    }
    if clusters.len() >= MAX_CLUSTERS {
        // 簇数已满：归入最近的簇，避免无限增长
        if let Some((i, _)) = best {
            clusters[i].add(mask);
            return i;
        }
    }
    clusters.push(Cluster::new(mask));
    clusters.len() - 1
}

struct Run {
    /// 自锚点起的秒递增计数
    count: u32,
    last_o: usize,
    o_labels: Vec<Option<u8>>,
    t_labels: Vec<Option<u8>>,
    seen: u16,
}

impl Run {
    fn new(o_len: usize, t_len: usize, oi: usize, ti: usize) -> Self {
        let mut o_labels = vec![None; o_len.max(oi + 1)];
        let mut t_labels = vec![None; t_len.max(ti + 1)];
        o_labels[oi] = Some(0);
        t_labels[ti] = Some(0);
        Self { count: 0, last_o: oi, o_labels, t_labels, seen: 1 }
    }
    fn labeled(&self) -> usize {
        self.seen.count_ones() as usize
    }
}

/// 给标签表的一项赋标签：同一簇必须一致，且同一标签不能分给两个不同的簇。
fn label_unique_ok(labels: &mut Vec<Option<u8>>, idx: usize, v: u8) -> bool {
    if idx >= labels.len() {
        labels.resize(idx + 1, None);
    }
    match labels[idx] {
        Some(e) => e == v,
        None => {
            if labels.iter().enumerate().any(|(i, l)| i != idx && *l == Some(v)) {
                return false;
            }
            labels[idx] = Some(v);
            true
        }
    }
}

pub struct AutoLearner {
    o_clusters: Vec<Cluster>,
    t_clusters: Vec<Cluster>,
    last_min: Option<Vec<u8>>,
    last_time: Option<f64>,
    run: Option<Run>,
    result: Option<ClockTemplates>,
    rejected: u32,
    frames: usize,
}

impl Default for AutoLearner {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoLearner {
    pub fn new() -> Self {
        Self {
            o_clusters: Vec::new(),
            t_clusters: Vec::new(),
            last_min: None,
            last_time: None,
            run: None,
            result: None,
            rejected: 0,
            frames: 0,
        }
    }

    pub fn is_done(&self) -> bool {
        self.result.is_some()
    }

    pub fn take_result(&mut self) -> Option<ClockTemplates> {
        self.result.take()
    }

    pub fn progress(&self) -> Progress {
        match &self.run {
            Some(r) => Progress { clusters: self.o_clusters.len(), labeled: r.labeled(), anchored: true },
            None => Progress { clusters: self.o_clusters.len(), labeled: 0, anchored: false },
        }
    }

    /// 喂入一帧：`t_sec` 为本机当日秒（含小数，来自 QPC），`masks` 为 6 位数字归一化掩码（时十/时个/分十/分个/秒十/秒个）。
    pub fn push(&mut self, t_sec: f64, masks: &[Vec<u8>]) {
        if self.result.is_some() || masks.len() < 6 {
            return;
        }
        self.frames += 1;
        let ones = &masks[5];
        let tens = &masks[4];
        let min_ones = &masks[3];
        if ones.len() != MASK_LEN || tens.len() != MASK_LEN || min_ones.len() != MASK_LEN {
            return;
        }

        let prev_time = self.last_time.replace(t_sec);
        let gap_bad = prev_time.map_or(false, |pt| t_sec - pt > MAX_FRAME_GAP_SEC || t_sec < pt);
        let minute_changed = match &self.last_min {
            Some(prev) => sim(prev, min_ones) < CLUSTER_SIM,
            None => false,
        };
        self.last_min = Some(min_ones.clone());

        let oi = classify(&mut self.o_clusters, ones);
        let ti = classify(&mut self.t_clusters, tens);
        let o_len = self.o_clusters.len();
        let t_len = self.t_clusters.len();

        if gap_bad {
            // 采样中断：当前锚定不可信，丢弃本次标注
            if self.run.take().is_some() {
                self.rejected += 1;
            }
            return;
        }

        match self.run.as_mut() {
            None => {
                if minute_changed {
                    self.run = Some(Run::new(o_len, t_len, oi, ti));
                }
            }
            Some(run) => {
                if run.o_labels.len() < o_len {
                    run.o_labels.resize(o_len, None);
                }
                if run.t_labels.len() < t_len {
                    run.t_labels.resize(t_len, None);
                }
                if minute_changed {
                    // 新的分钟进位：以此为新锚点重启标注（旧标注未完成，作废）
                    self.rejected += 1;
                    self.run = Some(Run::new(o_len, t_len, oi, ti));
                    return;
                }
                if oi != run.last_o {
                    run.count += 1;
                    run.last_o = oi;
                    let d = (run.count % 10) as u8;
                    let td = ((run.count / 10) % 6) as u8;
                    if !label_unique_ok(&mut run.o_labels, oi, d)
                        || !label_unique_ok(&mut run.t_labels, ti, td)
                    {
                        self.rejected += 1;
                        self.run = None;
                        return;
                    }
                    run.seen |= 1 << d;
                    if run.seen == 0x3FF {
                        let mut tpl = ClockTemplates::new();
                        for dd in 0..10usize {
                            if let Some(idx) =
                                run.o_labels.iter().position(|x| *x == Some(dd as u8))
                            {
                                tpl.masks[dd] = Some(self.o_clusters[idx].mask());
                            }
                        }
                        if tpl.count() == 10 {
                            self.result = Some(tpl);
                            self.run = None;
                        }
                    }
                } else {
                    // 同一秒内：仅校验秒十位标注一致
                    let td = ((run.count / 10) % 6) as u8;
                    if !label_unique_ok(&mut run.t_labels, ti, td) {
                        self.rejected += 1;
                        self.run = None;
                    }
                }
            }
        }
    }

    fn fail_reason(&self, total: usize, valid: usize, last_err: &str) -> String {
        let clusters = self.o_clusters.len();
        if valid == 0 {
            return format!(
                "采样期间未取得有效时钟画面（共抓取 {} 帧）：{}",
                total,
                if last_err.is_empty() { "无" } else { last_err }
            );
        }
        if clusters < 10 {
            return format!(
                "字形聚类不足：仅识别到 {} 类字形（需要 10 类），可能是切字不稳定或游戏时钟未在走动；最近错误：{}",
                clusters,
                if last_err.is_empty() { "无" } else { last_err }
            );
        }
        format!(
            "已识别 {} 类字形，但未能在限定时间内完成 0-9 标注（有效帧 {}，锚定失败重试 {} 次）；请确认游戏时钟的秒位在走动后重试",
            clusters, valid, self.rejected
        )
    }
}

/// 后台执行自动学习：连续抓取 `rect` 区域，直到凑齐 0-9 模板、取消或超时。
pub fn run(
    rect: Region,
    time_limit_ms: u32,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&Progress),
) -> AutoLearnOutcome {
    let Some(cap) = ScreenCapture::new(rect.w, rect.h) else {
        return AutoLearnOutcome::Failed("无法创建截图缓冲".to_string());
    };
    let mut learner = AutoLearner::new();
    let started = Instant::now();
    let limit_s = (time_limit_ms.max(5000) as f64) / 1000.0;
    let mut last_progress = Instant::now() - Duration::from_secs(1);
    let mut total = 0usize;
    let mut valid = 0usize;
    let mut last_err = String::new();

    loop {
        if !cancel.load(Ordering::Relaxed) {
            return AutoLearnOutcome::Canceled;
        }
        if started.elapsed().as_secs_f64() >= limit_s {
            break;
        }
        let now = hrclock::local_sec_of_day();
        if cap.grab(rect.x, rect.y) {
            total += 1;
            match clock_ocr::digit_masks(cap.bgra(), rect.w, rect.h) {
                Ok(masks) => {
                    valid += 1;
                    learner.push(now, &masks);
                    if let Some(tpl) = learner.take_result() {
                        return AutoLearnOutcome::Done {
                            tpl,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        };
                    }
                }
                Err(e) => last_err = e,
            }
        } else {
            last_err = "截屏失败".to_string();
        }
        if last_progress.elapsed() >= Duration::from_millis(400) {
            on_progress(&learner.progress());
            last_progress = Instant::now();
        }
        thread::sleep(Duration::from_millis(CAPTURE_INTERVAL_MS));
    }

    AutoLearnOutcome::Failed(learner.fail_reason(total, valid, &last_err))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造 10 个两两差异足够大的合成数字掩码（xorshift32 逐位生成，约 50% 前景）
    fn digit_mask(d: u8) -> Vec<u8> {
        let mut s: u32 = 0x9E37_79B9u32
            .wrapping_mul(d as u32 + 1)
            .wrapping_add(0x85EB_CA6B);
        (0..MASK_LEN)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                ((s >> 16) & 1) as u8
            })
            .collect()
    }

    fn frame_masks(hh: i32, mm: i32, ss: i32) -> Vec<Vec<u8>> {
        let digits: [u8; 6] = [
            ((hh / 10) % 10) as u8,
            (hh % 10) as u8,
            ((mm / 10) % 10) as u8,
            (mm % 10) as u8,
            ((ss / 10) % 10) as u8,
            (ss % 10) as u8,
        ];
        digits.iter().map(|&d| digit_mask(d)).collect()
    }

    fn all_pairwise_distinct() -> bool {
        for a in 0..10u8 {
            for b in (a + 1)..10u8 {
                if sim(&digit_mask(a), &digit_mask(b)) >= CLUSTER_SIM {
                    return false;
                }
            }
        }
        true
    }

    fn assert_templates_match(tpl: &ClockTemplates) {
        assert_eq!(tpl.count(), 10, "应有 10 个模板");
        for d in 0..10usize {
            assert_eq!(
                tpl.masks[d].as_deref(),
                Some(&digit_mask(d as u8)[..]),
                "数字 {} 的模板标签错误",
                d
            );
        }
    }

    #[test]
    fn synthetic_masks_are_distinct() {
        assert!(all_pairwise_distinct());
    }

    #[test]
    fn auto_learn_from_clean_stream() {
        let mut learner = AutoLearner::new();
        let start = 12.0 * 3600.0 + 34.0 * 60.0 + 57.0;
        for i in 0..=80u32 {
            let t = start + i as f64 * 0.25;
            let total = t as i64;
            let (hh, mm, ss) = (
                ((total / 3600) % 24) as i32,
                ((total / 60) % 60) as i32,
                (total % 60) as i32,
            );
            learner.push(t, &frame_masks(hh, mm, ss));
            if learner.is_done() {
                break;
            }
        }
        let tpl = learner.take_result().expect("应在 15 秒帧流内完成自动学习");
        assert_templates_match(&tpl);
    }

    #[test]
    fn auto_learn_rejects_spurious_minute_anchor() {
        let mut learner = AutoLearner::new();
        let start = 12.0 * 3600.0 + 34.0 * 60.0 + 57.0;
        for i in 0..=90u32 {
            let t = start + i as f64 * 0.25;
            let total = t as i64;
            let (hh, mm, ss) = (
                ((total / 3600) % 24) as i32,
                ((total / 60) % 60) as i32,
                (total % 60) as i32,
            );
            let mut masks = frame_masks(hh, mm, ss);
            // 在 12:34:45 注入一帧分钟位字形噪声，制造错误的“分钟变化”锚点
            if hh == 12 && mm == 34 && ss == 45 {
                masks[3] = digit_mask(7);
            }
            learner.push(t, &masks);
            if learner.is_done() {
                break;
            }
        }
        let tpl = learner.take_result().expect("噪声后仍应在真正的分钟进位处完成自动学习");
        assert_templates_match(&tpl);
    }

    #[test]
    fn auto_learn_reports_progress_and_anchor() {
        let mut learner = AutoLearner::new();
        let start = 12.0 * 3600.0 + 34.0 * 60.0 + 58.0;
        let mut saw_unanchored = false;
        let mut saw_anchored = false;
        for i in 0..=50u32 {
            let t = start + i as f64 * 0.25;
            let total = t as i64;
            let (hh, mm, ss) = (
                ((total / 3600) % 24) as i32,
                ((total / 60) % 60) as i32,
                (total % 60) as i32,
            );
            learner.push(t, &frame_masks(hh, mm, ss));
            let p = learner.progress();
            if p.anchored {
                saw_anchored = true;
            } else if p.clusters > 0 {
                saw_unanchored = true;
            }
            if learner.is_done() {
                break;
            }
        }
        assert!(learner.is_done());
        assert!(saw_unanchored && saw_anchored);
    }
}
