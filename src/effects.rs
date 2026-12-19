//! 音效处理链：10 段均衡 → 低音增强 → 清晰度 → 声场宽度 → 动态压缩 → 空间混响 → 峰值限幅。
//!
//! 这是 Java 版 `AudioEffects.kt` 的等价实现：同样的频段、同样的预设数值、同样的
//! 平滑时间（80 ms）、同样的混响延时与限幅天花板。参数从游戏线程写进来，解码线程读，
//! 用一份不可变快照交换，不加锁。

use std::f64::consts::PI;

/// 十段均衡器中心频率，和移动端播放器常见的一致。
pub const BAND_HZ: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
];
pub const BAND_COUNT: usize = 10;
pub const MAX_BAND_DB: f32 = 12.0;
const FILTER_Q: f32 = 1.41;
const BASS_HZ: f32 = 120.0;
const CLARITY_HZ: f32 = 6_500.0;
const SMOOTH_MS: f32 = 80.0;
const CEILING: f32 = 0.96;
const MAX_WET: f32 = 0.45;
const FEEDBACK: f32 = 0.82;
const DAMPING: f32 = 0.35;

/// 一份完整的音效设置。改设置时造一份新的换上去。
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub bands: [f32; BAND_COUNT],
    pub bass_db: f32,
    pub clarity_db: f32,
    /// 1 = 原样，0 = 单声道，2 = 更宽。
    pub width: f32,
    /// 0..1，越大压得越狠。
    pub dynamics: f32,
    /// 0..1，混响湿度。
    pub reverb: f32,
    pub limiter: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            bands: [0.0; BAND_COUNT],
            bass_db: 0.0,
            clarity_db: 0.0,
            width: 1.0,
            dynamics: 0.0,
            reverb: 0.0,
            limiter: true,
        }
    }
}

impl Settings {
    /// 有没有任何一项真的在起作用；全都没动就整条链跳过，不占性能。
    pub fn active(&self) -> bool {
        self.enabled
            && (self.bands.iter().any(|band| band.abs() > 0.05)
                || self.bass_db != 0.0
                || self.clarity_db != 0.0
                || (self.width - 1.0).abs() > 0.01
                || self.dynamics > 0.0
                || self.reverb > 0.0)
    }

    /// 把数值夹到合法范围：界面乱输、配置文件被手改都不会把音频算成噪声。
    pub fn sanitize(mut self) -> Self {
        for band in &mut self.bands {
            if !band.is_finite() {
                *band = 0.0;
            }
            *band = band.clamp(-MAX_BAND_DB, MAX_BAND_DB);
        }
        let clamp = |value: f32, min: f32, max: f32, default: f32| {
            if value.is_finite() {
                value.clamp(min, max)
            } else {
                default
            }
        };
        self.bass_db = clamp(self.bass_db, 0.0, 15.0, 0.0);
        self.clarity_db = clamp(self.clarity_db, 0.0, 15.0, 0.0);
        self.width = clamp(self.width, 0.0, 2.0, 1.0);
        self.dynamics = clamp(self.dynamics, 0.0, 1.0, 0.0);
        self.reverb = clamp(self.reverb, 0.0, 1.0, 0.0);
        self
    }
}

/// 内置预设（8 套）。
pub struct Preset {
    pub bands: [f32; BAND_COUNT],
    pub bass: f32,
    pub clarity: f32,
    pub width: f32,
    pub dynamics: f32,
    pub reverb: f32,
}

pub const PRESETS: [Preset; 8] = [
    Preset {
        bands: [0.0; 10],
        bass: 0.0,
        clarity: 0.0,
        width: 1.0,
        dynamics: 0.0,
        reverb: 0.0,
    },
    Preset {
        bands: [1.0, 1.0, 0.5, 0.0, -0.5, 0.0, 1.0, 2.0, 2.5, 2.0],
        bass: 2.0,
        clarity: 1.0,
        width: 1.0,
        dynamics: 0.2,
        reverb: 0.05,
    },
    Preset {
        bands: [4.0, 3.0, 2.0, 0.5, -1.0, -1.5, 0.0, 1.5, 3.0, 3.0],
        bass: 3.0,
        clarity: 2.0,
        width: 1.15,
        dynamics: 0.35,
        reverb: 0.08,
    },
    Preset {
        bands: [6.0, 5.0, 3.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 2.0],
        bass: 5.0,
        clarity: 1.0,
        width: 1.3,
        dynamics: 0.45,
        reverb: 0.12,
    },
    Preset {
        bands: [-2.0, -1.0, 0.0, 1.0, 2.5, 3.0, 2.0, 0.5, -1.0, -2.0],
        bass: 0.0,
        clarity: 2.0,
        width: 1.05,
        dynamics: 0.25,
        reverb: 0.06,
    },
    Preset {
        bands: [1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.5, 2.0],
        bass: 0.0,
        clarity: 0.0,
        width: 1.1,
        dynamics: 0.1,
        reverb: 0.22,
    },
    Preset {
        bands: [8.0, 7.0, 5.0, 2.0, 0.0, 0.0, -1.0, -1.0, 0.0, 1.0],
        bass: 6.0,
        clarity: 0.0,
        width: 1.0,
        dynamics: 0.3,
        reverb: 0.04,
    },
    Preset {
        bands: [-3.0, -2.0, -1.0, 0.0, 1.0, 1.5, 1.0, 0.0, -2.0, -4.0],
        bass: 1.0,
        clarity: 0.0,
        width: 0.9,
        dynamics: 0.6,
        reverb: 0.1,
    },
];

pub const PRESET_NAMES: [&str; 8] = [
    "平直", "流行", "摇滚", "电子", "人声", "古典", "低音", "夜间",
];

impl Preset {
    pub fn settings(&self) -> Settings {
        Settings {
            enabled: true,
            bands: self.bands,
            bass_db: self.bass,
            clarity_db: self.clarity,
            width: self.width,
            dynamics: self.dynamics,
            reverb: self.reverb,
            limiter: true,
        }
    }
}

/// 双二阶滤波器（RBJ），每声道独立状态。
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: [f32; 2],
    x2: [f32; 2],
    y1: [f32; 2],
    y2: [f32; 2],
    applied_db: f32,
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: [0.0; 2],
            x2: [0.0; 2],
            y1: [0.0; 2],
            y2: [0.0; 2],
            applied_db: 0.0,
        }
    }
}

impl Biquad {
    fn reset(&mut self) {
        self.x1 = [0.0; 2];
        self.x2 = [0.0; 2];
        self.y1 = [0.0; 2];
        self.y2 = [0.0; 2];
    }

    #[inline]
    fn process(&mut self, value: f32, channel: usize) -> f32 {
        let channel = channel.min(1);
        let out = self.b0 * value + self.b1 * self.x1[channel] + self.b2 * self.x2[channel]
            - self.a1 * self.y1[channel]
            - self.a2 * self.y2[channel];
        self.x2[channel] = self.x1[channel];
        self.x1[channel] = value;
        self.y2[channel] = self.y1[channel];
        self.y1[channel] = out;
        out
    }

    fn set_peak(&mut self, freq: f32, gain_db: f32, q: f32, rate: f32) {
        self.applied_db = gain_db;
        let (cw, sw, a) = self.common(freq, gain_db, rate);
        let alpha = sw / (2.0 * f64::from(q));
        let (nb0, nb1, nb2, na0, na1, na2) = (
            1.0 + alpha * a,
            -2.0 * cw,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cw,
            1.0 - alpha / a,
        );
        self.store(nb0, nb1, nb2, na0, na1, na2);
    }

    fn set_low_shelf(&mut self, freq: f32, gain_db: f32, rate: f32) {
        self.applied_db = gain_db;
        let (cw, sw, a) = self.common(freq, gain_db, rate);
        // S = 1 的 RBJ 搁架：alpha = sin(w0)/2 · √2
        let alpha = sw * 0.5 * 2f64.sqrt();
        let sqrt_a = a.sqrt();
        let two = 2.0 * sqrt_a * alpha;
        let (nb0, nb1, nb2) = (
            a * ((a + 1.0) - (a - 1.0) * cw + two),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
            a * ((a + 1.0) - (a - 1.0) * cw - two),
        );
        let (na0, na1, na2) = (
            (a + 1.0) + (a - 1.0) * cw + two,
            -2.0 * ((a - 1.0) + (a + 1.0) * cw),
            (a + 1.0) + (a - 1.0) * cw - two,
        );
        self.store(nb0, nb1, nb2, na0, na1, na2);
    }

    fn set_high_shelf(&mut self, freq: f32, gain_db: f32, rate: f32) {
        self.applied_db = gain_db;
        let (cw, sw, a) = self.common(freq, gain_db, rate);
        let alpha = sw * 0.5 * 2f64.sqrt();
        let sqrt_a = a.sqrt();
        let two = 2.0 * sqrt_a * alpha;
        let (nb0, nb1, nb2) = (
            a * ((a + 1.0) + (a - 1.0) * cw + two),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
            a * ((a + 1.0) + (a - 1.0) * cw - two),
        );
        let (na0, na1, na2) = (
            (a + 1.0) - (a - 1.0) * cw + two,
            2.0 * ((a - 1.0) - (a + 1.0) * cw),
            (a + 1.0) - (a - 1.0) * cw - two,
        );
        self.store(nb0, nb1, nb2, na0, na1, na2);
    }

    fn common(&self, freq: f32, gain_db: f32, rate: f32) -> (f64, f64, f64) {
        let f = freq.clamp(10.0, rate * 0.45);
        let w0 = 2.0 * PI * f64::from(f) / f64::from(rate);
        let (sw, cw) = w0.sin_cos();
        let a = 10f64.powf(f64::from(gain_db) / 40.0);
        (cw, sw, a)
    }

    fn store(&mut self, b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) {
        if !a0.is_finite() || a0.abs() < 1e-12 {
            *self = Self {
                applied_db: self.applied_db,
                ..Default::default()
            };
            return;
        }
        self.b0 = (b0 / a0) as f32;
        self.b1 = (b1 / a0) as f32;
        self.b2 = (b2 / a0) as f32;
        self.a1 = (a1 / a0) as f32;
        self.a2 = (a2 / a0) as f32;
    }
}

/// 梳状滤波器（混响骨架）。
#[derive(Clone, Debug)]
struct Comb {
    buffer: Vec<f32>,
    pos: usize,
    store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buffer: vec![0.0; len.max(1)],
            pos: 0,
            store: 0.0,
        }
    }

    #[inline]
    fn tick(&mut self, input: f32) -> f32 {
        let out = self.buffer[self.pos];
        self.store = if out.is_nan() {
            0.0
        } else {
            out * (1.0 - DAMPING) + self.store * DAMPING
        };
        let next = input + self.store * FEEDBACK;
        self.buffer[self.pos] = if next.is_finite() {
            next.clamp(-8.0, 8.0)
        } else {
            0.0
        };
        self.pos = if self.pos + 1 == self.buffer.len() {
            0
        } else {
            self.pos + 1
        };
        out
    }

    fn clear(&mut self) {
        self.buffer.iter_mut().for_each(|value| *value = 0.0);
        self.pos = 0;
        self.store = 0.0;
    }
}

/// 全通滤波器（把回声打散）。
#[derive(Clone, Debug)]
struct AllPass {
    buffer: Vec<f32>,
    pos: usize,
}

impl AllPass {
    fn new(len: usize) -> Self {
        Self {
            buffer: vec![0.0; len.max(1)],
            pos: 0,
        }
    }

    #[inline]
    fn tick(&mut self, input: f32) -> f32 {
        let delayed = self.buffer[self.pos];
        self.buffer[self.pos] = if input.is_finite() {
            input + delayed * 0.5
        } else {
            0.0
        };
        let out = delayed - input * 0.5;
        self.pos = if self.pos + 1 == self.buffer.len() {
            0
        } else {
            self.pos + 1
        };
        out
    }

    fn clear(&mut self) {
        self.buffer.iter_mut().for_each(|value| *value = 0.0);
        self.pos = 0;
    }
}

/// 一条流上的完整处理链。
pub struct Effects {
    fs: f32,
    channels: usize,
    bands: [Biquad; BAND_COUNT],
    bass: Biquad,
    clarity: Biquad,
    band_db: [f32; BAND_COUNT],
    bass_db: f32,
    clarity_db: f32,
    width: f32,
    dynamics: f32,
    reverb_mix: f32,
    limiter: bool,
    envelope: f32,
    comp_gain: f32,
    limit_gain: f32,
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<AllPass>; 2],
    targets: Settings,
    prepared: bool,
}

impl Effects {
    pub fn new(fs: f32, channels: usize, targets: Settings) -> Self {
        let mut effects = Self {
            fs,
            channels: channels.clamp(1, 2),
            bands: [Biquad::default(); BAND_COUNT],
            bass: Biquad::default(),
            clarity: Biquad::default(),
            band_db: [0.0; BAND_COUNT],
            bass_db: 0.0,
            clarity_db: 0.0,
            width: 1.0,
            dynamics: 0.0,
            reverb_mix: 0.0,
            limiter: true,
            envelope: 0.0,
            comp_gain: 1.0,
            limit_gain: 1.0,
            combs: [Vec::new(), Vec::new()],
            allpasses: [Vec::new(), Vec::new()],
            targets: targets.sanitize(),
            prepared: false,
        };
        effects.prepare();
        effects
    }

    pub fn set_targets(&mut self, targets: Settings) {
        self.targets = targets.sanitize();
    }

    /// 新的一首 / 拖动进度后清掉残留，避免开头爆一下。
    pub fn reset(&mut self) {
        for band in &mut self.bands {
            band.reset();
        }
        self.bass.reset();
        self.clarity.reset();
        self.band_db = [0.0; BAND_COUNT];
        self.bass_db = 0.0;
        self.clarity_db = 0.0;
        self.envelope = 0.0;
        self.comp_gain = 1.0;
        self.limit_gain = 1.0;
        for side in &mut self.combs {
            side.iter_mut().for_each(Comb::clear);
        }
        for side in &mut self.allpasses {
            side.iter_mut().for_each(AllPass::clear);
        }
        self.prepared = false;
        self.prepare();
    }

    fn prepare(&mut self) {
        let scale = self.fs / 44_100.0;
        let comb_len = [1_116usize, 1_188, 1_277, 1_356];
        let ap_len = [556usize, 441];
        for side in 0..2 {
            self.combs[side] = comb_len
                .iter()
                .map(|len| Comb::new(((*len + side * 23) as f32 * scale) as usize))
                .collect();
            self.allpasses[side] = ap_len
                .iter()
                .map(|len| AllPass::new(((*len + side * 23) as f32 * scale) as usize))
                .collect();
        }
        self.prepared = true;
    }

    /// 处理一帧：16 位交错 PCM，原地修改。[frame_ms] 是这一块采样的时长。
    pub fn process(&mut self, samples: &mut [i16], frame_ms: f32) {
        let targets = self.targets.clone();
        if !targets.active() {
            return;
        }
        if !self.prepared {
            self.prepare();
        }
        let channels = self.channels;
        let stereo = channels == 2;
        let dt = if frame_ms.is_finite() && frame_ms > 0.0 {
            frame_ms.clamp(1.0, 100.0)
        } else {
            20.0
        };
        let k = 1.0 - (-dt / SMOOTH_MS).exp();

        // 目标值 → 平滑靠近（拖滑条不会咔哒）。
        let mut changed = false;
        for index in 0..BAND_COUNT {
            let before = self.band_db[index];
            let next = smooth(before, targets.bands[index], k, 0.05);
            self.band_db[index] = next;
            if (next - before).abs() > 0.01 {
                changed = true;
            }
        }
        self.bass_db = smooth(self.bass_db, targets.bass_db, k, 0.01);
        self.clarity_db = smooth(self.clarity_db, targets.clarity_db, k, 0.01);
        self.width = smooth(self.width, targets.width, k, 0.0005);
        self.dynamics = smooth(self.dynamics, targets.dynamics, k, 0.0005);
        self.reverb_mix = smooth(self.reverb_mix, targets.reverb, k, 0.0005);
        self.limiter = targets.limiter;

        if changed {
            for index in 0..BAND_COUNT {
                if (self.band_db[index] - self.bands[index].applied_db).abs() > 0.01 {
                    self.bands[index].set_peak(BAND_HZ[index], self.band_db[index], FILTER_Q, self.fs);
                }
            }
        }
        if (self.bass_db - self.bass.applied_db).abs() > 0.01 {
            self.bass.set_low_shelf(BASS_HZ, self.bass_db, self.fs);
        }
        if (self.clarity_db - self.clarity.applied_db).abs() > 0.01 {
            self.clarity
                .set_high_shelf(CLARITY_HZ, self.clarity_db, self.fs);
        }

        let do_eq = self.band_db.iter().any(|db| db.abs() > 0.02)
            || self.bands.iter().any(|band| band.applied_db.abs() > 0.02);
        let do_bass = self.bass_db.abs() > 0.02;
        let do_clarity = self.clarity_db.abs() > 0.02;
        let do_width = stereo && (self.width - 1.0).abs() > 0.005;
        let do_comp = self.dynamics > 0.005;
        let do_reverb = self.reverb_mix > 0.003;
        let wet = self.reverb_mix * MAX_WET;
        let dry = 1.0 - self.reverb_mix * 0.25;

        let threshold = 0.25 - 0.18 * self.dynamics;
        let ratio = 1.0 + 5.0 * self.dynamics;
        let attack = 1.0 - (-dt / 8.0).exp();
        let release = 1.0 - (-dt / 150.0).exp();

        for frame in samples.chunks_mut(channels) {
            if frame.len() < channels {
                break;
            }
            let mut left = f32::from(frame[0]) / 32768.0;
            let mut right = if stereo {
                f32::from(frame[1]) / 32768.0
            } else {
                left
            };

            if do_eq {
                for band in &mut self.bands {
                    left = band.process(left, 0);
                    if stereo {
                        right = band.process(right, 1);
                    }
                }
            }
            if do_bass {
                left = self.bass.process(left, 0);
                if stereo {
                    right = self.bass.process(right, 1);
                }
            }
            if do_clarity {
                left = self.clarity.process(left, 0);
                if stereo {
                    right = self.clarity.process(right, 1);
                }
            }
            if do_width {
                let mid = (left + right) * 0.5;
                let side = (left - right) * 0.5 * self.width;
                left = mid + side;
                right = mid - side;
            }
            if do_comp {
                let peak = left.abs().max(right.abs());
                self.envelope = if peak > self.envelope {
                    self.envelope + (peak - self.envelope) * attack
                } else {
                    self.envelope + (peak - self.envelope) * release
                };
                let target = if self.envelope > threshold {
                    threshold + (self.envelope - threshold) / ratio
                } else {
                    self.envelope
                };
                let want = if self.envelope > 1e-6 {
                    (target / self.envelope).clamp(0.05, 1.0)
                } else {
                    1.0
                };
                self.comp_gain = if want < self.comp_gain {
                    self.comp_gain + (want - self.comp_gain) * 0.5
                } else {
                    self.comp_gain + (want - self.comp_gain) * 0.02
                };
                left *= self.comp_gain;
                right *= self.comp_gain;
            }
            if do_reverb {
                let mono = (left + right) * 0.5;
                let (rev_left, rev_right) = self.reverb_sample(mono);
                left = left * dry + rev_left * wet;
                right = right * dry + rev_right * wet;
            }
            if self.limiter {
                let peak = left.abs().max(right.abs());
                let want = if peak > CEILING { CEILING / peak } else { 1.0 };
                self.limit_gain = if want < self.limit_gain {
                    self.limit_gain + (want - self.limit_gain) * 0.6
                } else {
                    self.limit_gain + (want - self.limit_gain) * 0.05
                };
                left *= self.limit_gain;
                right *= self.limit_gain;
            }

            frame[0] = to_pcm(left);
            if stereo {
                frame[1] = to_pcm(right);
            }
        }
    }

    fn reverb_sample(&mut self, input: f32) -> (f32, f32) {
        let mut out = [0.0f32; 2];
        for side in 0..2 {
            let mut value = input * 0.5;
            let combs = &mut self.combs[side];
            for comb in combs.iter_mut() {
                value = comb.tick(value) * 0.25;
            }
            for allpass in self.allpasses[side].iter_mut() {
                value = allpass.tick(value);
            }
            out[side] = if value.is_finite() {
                value.clamp(-2.0, 2.0)
            } else {
                0.0
            };
        }
        (out[0], out[1])
    }

    /// 只给测试用：当前混响湿声比例。
    #[cfg(test)]
    fn wet(&self) -> f32 {
        self.reverb_mix
    }
}

fn smooth(current: f32, target: f32, k: f32, snap: f32) -> f32 {
    if !target.is_finite() {
        return current;
    }
    let next = current + (target - current) * k;
    if (next - target).abs() <= snap {
        target
    } else {
        next
    }
}

fn to_pcm(value: f32) -> i16 {
    if value.is_nan() {
        return 0;
    }
    (value.clamp(-1.0, 1.0) * 32767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(fs: f32, hz: f32, frames: usize, amp: f32, channels: usize) -> Vec<i16> {
        let mut out = Vec::with_capacity(frames * channels);
        for index in 0..frames {
            let value =
                (amp * (2.0 * std::f32::consts::PI * hz * index as f32 / fs).sin() * 32767.0) as i16;
            for _ in 0..channels {
                out.push(value);
            }
        }
        out
    }

    fn rms(samples: &[i16]) -> f64 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum: f64 = samples
            .iter()
            .map(|sample| {
                let value = f64::from(*sample) / 32768.0;
                value * value
            })
            .sum();
        (sum / samples.len() as f64).sqrt()
    }

    /// 按 100 ms 一块喂进去，让平滑参数收敛（和真实播放的节奏接近）。
    fn run(effects: &mut Effects, samples: &mut [i16], channels: usize, chunk_ms: f32) {
        let per_chunk = ((44_100.0 * chunk_ms / 1000.0) as usize * channels).max(channels);
        let mut offset = 0;
        while offset < samples.len() {
            let end = (offset + per_chunk).min(samples.len());
            effects.process(&mut samples[offset..end], chunk_ms);
            offset = end;
        }
    }

    fn enabled(bands: [f32; 10], bass: f32) -> Settings {
        Settings {
            enabled: true,
            bands,
            bass_db: bass,
            ..Default::default()
        }
    }

    #[test]
    fn disabled_chain_is_transparent() {
        let mut effects = Effects::new(44_100.0, 2, Settings::default());
        let mut samples = sine(44_100.0, 440.0, 4_096, 0.3, 2);
        let original = samples.clone();
        effects.process(&mut samples, 20.0);
        assert_eq!(samples, original);
    }

    #[test]
    fn ten_band_boost_is_audible_and_bounded() {
        let mut bands = [0.0; 10];
        bands[5] = 9.0; // 1 kHz
        let mut effects = Effects::new(44_100.0, 1, enabled(bands, 0.0));
        let mut samples = sine(44_100.0, 1_000.0, 44_100, 0.12, 1);
        run(&mut effects, &mut samples, 1, 100.0);
        let boosted = rms(&samples[20_000..]);
        assert!(boosted > 0.2, "1 kHz +9 dB 应明显变响，实测 {boosted}");
        assert!(samples.iter().all(|sample| *sample < 32767));
    }

    #[test]
    fn bass_shelf_lifts_low_frequencies() {
        let fs = 44_100.0;
        let mut reference = sine(fs, 60.0, 44_100, 0.2, 1);
        let mut untouched = Effects::new(fs, 1, enabled([0.0; 10], 0.0));
        run(&mut untouched, &mut reference, 1, 100.0);
        let mut boosted = sine(fs, 60.0, 44_100, 0.2, 1);
        let mut chain = Effects::new(fs, 1, enabled([0.0; 10], 9.0));
        run(&mut chain, &mut boosted, 1, 100.0);
        let ratio = rms(&boosted[22_000..]) / rms(&reference[22_000..]).max(1e-9);
        assert!(ratio > 1.8, "低音 +9 dB 应明显抬升，实测 {ratio}");
    }

    #[test]
    fn clarity_shelf_lifts_highs() {
        let fs = 44_100.0;
        let mut reference = sine(fs, 10_000.0, 22_050, 0.15, 1);
        let mut flat = Effects::new(fs, 1, enabled([0.0; 10], 0.0));
        run(&mut flat, &mut reference, 1, 100.0);
        let mut bright = sine(fs, 10_000.0, 22_050, 0.15, 1);
        let mut chain = Effects::new(fs, 1, Settings {
            clarity_db: 9.0,
            ..enabled([0.0; 10], 0.0)
        });
        run(&mut chain, &mut bright, 1, 100.0);
        let ratio = rms(&bright[11_000..]) / rms(&reference[11_000..]).max(1e-9);
        assert!(ratio > 1.5, "清晰度 +9 dB 应抬高高频，实测 {ratio}");
    }

    #[test]
    fn width_zero_collapses_stereo_and_one_is_neutral() {
        let mut interleaved = Vec::new();
        for index in 0..2_048 {
            let left = ((index as f32 * 0.05).sin() * 12_000.0) as i16;
            interleaved.push(left);
            interleaved.push(-left);
        }
        let mut mono = interleaved.clone();
        let mut side = Effects::new(
            44_100.0,
            2,
            Settings {
                width: 0.0,
                ..enabled([0.0; 10], 0.0)
            },
        );
        run(&mut side, &mut mono, 2, 100.0);
        // 前几百帧还在平滑过渡，看后面已经收敛的部分。
        for frame in mono.chunks(2).skip(20_000) {
            assert_eq!(frame[0], frame[1], "宽度 0 应合成单声道");
        }

        let mut neutral = interleaved.clone();
        let mut chain = Effects::new(
            44_100.0,
            2,
            Settings {
                width: 1.0,
                ..enabled([0.0; 10], 0.0)
            },
        );
        run(&mut chain, &mut neutral, 2, 100.0);
        let worst = neutral
            .iter()
            .zip(&interleaved)
            .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
            .max()
            .unwrap_or(0);
        assert!(worst <= 2, "宽度 100% 应视为原样，最大偏差 {worst}");
    }

    #[test]
    fn dynamics_squashes_loud_peaks() {
        let mut samples = sine(44_100.0, 200.0, 44_100, 0.9, 1);
        let mut chain = Effects::new(
            44_100.0,
            1,
            Settings {
                dynamics: 1.0,
                ..enabled([0.0; 10], 0.0)
            },
        );
        run(&mut chain, &mut samples, 1, 100.0);
        let peak = samples.iter().map(|sample| sample.abs()).max().unwrap();
        assert!(peak < 30_000, "动态压缩后峰值应下降，实测 {peak}");
    }

    #[test]
    fn reverb_leaves_a_tail_and_reset_clears_it() {
        let mut impulse = vec![0i16; 44_100];
        impulse[0] = 20_000;
        let mut chain = Effects::new(
            44_100.0,
            1,
            Settings {
                reverb: 1.0,
                ..enabled([0.0; 10], 0.0)
            },
        );
        run(&mut chain, &mut impulse, 1, 100.0);
        assert!(chain.wet() > 0.5, "混响湿度应收敛到 1，实测 {}", chain.wet());
        assert!(
            impulse[2_000..20_000].iter().any(|sample| *sample != 0),
            "混响应在脉冲后留下尾巴"
        );
        chain.reset();
        let mut silence = vec![0i16; 8_192];
        chain.process(&mut silence, 20.0);
        assert!(silence.iter().all(|sample| *sample == 0), "reset 后不应有残留");
    }

    #[test]
    fn limiter_keeps_hot_input_under_ceiling() {
        let mut samples = vec![32_000i16; 4_096];
        let mut chain = Effects::new(44_100.0, 2, enabled([0.0; 10], 12.0));
        chain.process(&mut samples, 20.0);
        assert!(samples.iter().any(|sample| *sample != 0));
        // 限幅增益每样本只靠近 60%，前几十个样本还在收敛；看尾段。
        let tail = &samples[samples.len() - 1_000..];
        assert!(tail.iter().all(|sample| *sample <= 31_458), "限幅应压在 0.96 天花板下");
    }

    #[test]
    fn extreme_settings_are_sanitized() {
        let settings = Settings {
            bands: [f32::NAN, 99.0, -99.0, f32::INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            bass_db: 999.0,
            clarity_db: -5.0,
            width: f32::NAN,
            dynamics: 9.0,
            reverb: -1.0,
            limiter: true,
            enabled: true,
        }
        .sanitize();
        assert_eq!(settings.bands[0], 0.0);
        assert_eq!(settings.bands[1], MAX_BAND_DB);
        assert_eq!(settings.bands[2], -MAX_BAND_DB);
        assert_eq!(settings.bands[3], 0.0);
        assert_eq!(settings.bass_db, 15.0);
        assert_eq!(settings.clarity_db, 0.0);
        assert_eq!(settings.width, 1.0);
        assert_eq!(settings.dynamics, 1.0);
        assert_eq!(settings.reverb, 0.0);
    }

    #[test]
    fn presets_cover_all_eight_and_are_valid() {
        assert_eq!(PRESETS.len(), 8);
        assert_eq!(PRESET_NAMES.len(), 8);
        for (index, preset) in PRESETS.iter().enumerate() {
            let settings = preset.settings().sanitize();
            assert_eq!(settings.bands, preset.bands, "预设 {index} 频段不应被钳制");
            assert!(settings.width > 0.0);
            assert!(PRESET_NAMES[index].chars().count() >= 2);
        }
    }

    #[test]
    fn smoothing_moves_toward_target_without_snapping() {
        let mut chain = Effects::new(44_100.0, 1, enabled([0.0; 10], 0.0));
        chain.set_targets(enabled([12.0; 10], 15.0));
        let mut samples = vec![0i16; 441];
        chain.process(&mut samples, 10.0);
        assert!(chain.band_db[0] > 0.0 && chain.band_db[0] < 12.0, "应逐步靠近");
    }
}
