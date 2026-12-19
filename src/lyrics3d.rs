//! 3D 世界歌词：把当前歌词当成"悬挂在面前的广告牌文字"提交给世界渲染。
//!
//! 对齐 Java 版 `LyricsModule` 的世界模式：距离 / 大小 / 光晕 / 彩虹 / 抖动 / 分布角 /
//! 不落地 / 走近不糊脸（keep away）。Horizon 的 `WorldText` 天生朝镜头（等价 facePlayer），
//! 所以这里只负责算位置、颜色、缩放与逐字显现，不碰朝向。
//!
//! 所有计算都是纯函数，方便单测；渲染在 `lib.rs` 的 `submit_custom_geometry` 里做。

use crate::library::LyricLine;

/// Java 版常量：歌词中心最低只到眼睛下面这么多格（"不落地"）。
pub const GROUND_MARGIN: f64 = 0.5;
/// 弹簧系数（对齐 `SPRING = 12.0`）。
pub const SPRING: f64 = 12.0;
/// 主歌词颜色（`textColor 0xF7E1D7`）。
pub const TEXT_COLOR: u32 = 0xFFF7_E1D7;
/// 翻译行颜色（`translationColor 0x803D66`，补足不透明度）。
pub const TRANSLATION_COLOR: u32 = 0xFF80_3D66;
/// 单行最多多少字就折行。
const WRAP_CHARS: usize = 18;

/// 世界歌词的设置（对应 Java 版那一堆 `@ModuleValue`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// 总开关。
    pub enabled: bool,
    /// 字号倍率，0.5..=3。
    pub scale: f32,
    /// 距离，3..=40 格。
    pub distance: f32,
    /// 光晕（多画几层半透明大字）。
    pub glow: bool,
    /// 彩虹色流动。
    pub rainbow: bool,
    /// 翻译行（同一时间戳的第二行）。
    pub translation: bool,
    /// 抖动。
    pub wiggle: bool,
    /// 分布角：每行歌词随机偏开 ±spread 度。
    pub spread: f32,
    /// 不落地：歌词中心不低到眼睛下方 0.5 格以外。
    pub above_ground: bool,
    /// 走近时把歌词推开，别糊脸。
    pub keep_away: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: true,
            scale: 1.0,
            distance: 10.0,
            glow: true,
            rainbow: false,
            translation: true,
            wiggle: true,
            spread: 30.0,
            above_ground: false,
            keep_away: true,
        }
    }
}

impl Options {
    pub fn sanitize(mut self) -> Self {
        if !self.scale.is_finite() {
            self.scale = 1.0;
        }
        if !self.distance.is_finite() {
            self.distance = 10.0;
        }
        if !self.spread.is_finite() {
            self.spread = 30.0;
        }
        self.scale = self.scale.clamp(0.5, 3.0);
        self.distance = self.distance.clamp(3.0, 40.0);
        self.spread = self.spread.clamp(0.0, 60.0);
        self
    }
}

/// 镜头姿态（`host.camera()` 的裁剪版）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraInfo {
    pub eye: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
}

/// 一条要交给 `WorldDrawContext::text` 的文字。
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpec {
    pub at: [f64; 3],
    pub text: String,
    pub color: u32,
    pub scale: f32,
}

/// 跨帧动画状态：当前是第几行、这行的随机偏角、平滑后的锚点。
#[derive(Clone, Debug, Default)]
pub struct Anim {
    line: Option<usize>,
    start_ms: u64,
    yaw_offset: f32,
    anchor: Option<[f64; 3]>,
    last_ms: u64,
}

impl Anim {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// 单帧产出：主歌词（可能折成多行）+ 翻译行 + 光晕副本。
pub fn frame(
    now_ms: u64,
    lines: &[LyricLine],
    camera: CameraInfo,
    options: &Options,
    anim: &mut Anim,
) -> Vec<TextSpec> {
    let options = *options;
    if !options.enabled || lines.is_empty() || !camera.eye.iter().all(|value| value.is_finite()) {
        anim.line = None;
        anim.anchor = None;
        return Vec::new();
    }
    let Some(index) = current_index(lines, now_ms) else {
        anim.line = None;
        return Vec::new();
    };
    let line = &lines[index];
    // 下一行的时间戳：跳过同时间戳的翻译行，否则"当前行"会立刻结束。
    let next_ms = lines
        .iter()
        .skip(index + 1)
        .find(|candidate| candidate.at_ms > line.at_ms)
        .map(|candidate| candidate.at_ms)
        .unwrap_or(line.at_ms + 4_000);

    // 换行：重设显现计时与随机偏角。
    if anim.line != Some(index) {
        anim.line = Some(index);
        anim.start_ms = now_ms;
        anim.yaw_offset = spread_offset(index, options.spread);
    }
    if line.text.trim().is_empty() {
        // 纯音乐的空行：保持"当前行"状态，但一个字都不提交。
        return Vec::new();
    }
    let span = next_ms.saturating_sub(line.at_ms).max(400);
    let elapsed = now_ms.saturating_sub(line.at_ms.min(now_ms));
    let progress = (elapsed as f32 / span as f32).clamp(0.0, 1.0);

    // 淡入 300ms、结尾 15% 淡出。
    let fade_in = (elapsed as f32 / 300.0).clamp(0.0, 1.0);
    let fade_out = if progress > 0.85 {
        ((1.0 - progress) / 0.15).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let alpha = (fade_in * fade_out * 255.0).round().clamp(0.0, 255.0) as u32;
    if alpha == 0 {
        // 完全透明就别提交了，省得占世界几何配额。
        return Vec::new();
    }

    let base = if options.rainbow {
        rainbow_color(now_ms)
    } else {
        TEXT_COLOR
    };
    let color = (base & 0x00FF_FFFF) | (alpha << 24);

    // 逐字显现：前 60% 的时间里把字一个个"打"出来。
    let reveal = ((elapsed as f32 / (span as f32 * 0.6).max(250.0)).clamp(0.0, 1.0)
        * line.text.chars().count() as f32)
        .ceil() as usize;
    let reveal = reveal.clamp(1, line.text.chars().count().max(1));
    let mut shown: String = line.text.chars().take(reveal).collect();
    if shown.trim().is_empty() && !line.text.trim().is_empty() {
        shown = line.text.clone();
    }

    let anchor = anchor_of(now_ms, camera, &options, anim);
    let scale = world_scale(&options);

    let mut out = Vec::new();
    // 折行：太长的句子拆成上下两三行，多少有点 Java 版 `lines` 的意思。
    let chunks = wrap(&shown, WRAP_CHARS);
    let line_height = 0.32 * (options.scale as f64) * 0.75 + 0.16;
    for (row, chunk) in chunks.iter().enumerate() {
        let at = [
            anchor[0],
            anchor[1] - line_height * row as f64,
            anchor[2],
        ];
        if options.glow {
            let glow_color = (base & 0x00FF_FFFF) | ((alpha as f32 * 0.22) as u32).min(alpha) << 24;
            let radius = 0.035 * options.scale as f64;
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                out.push(TextSpec {
                    at: [at[0] + dx * radius, at[1] + dy * radius, at[2]],
                    text: chunk.clone(),
                    color: glow_color,
                    scale: scale * 1.08,
                });
            }
        }
        out.push(TextSpec {
            at,
            text: chunk.clone(),
            color,
            scale,
        });
    }

    // 翻译行：同一时间戳的第二行，字号 0.72（对齐 TRANSLATION_SCALE）。
    if options.translation {
        if let Some(translation) = translation_of(lines, index) {
            let at = [
                anchor[0],
                anchor[1] - line_height * chunks.len() as f64 - 0.06,
                anchor[2],
            ];
            out.push(TextSpec {
                at,
                text: translation,
                color: (TRANSLATION_COLOR & 0x00FF_FFFF) | ((alpha as f32 * 0.85) as u32) << 24,
                scale: scale * 0.72,
            });
        }
    }

    anim.last_ms = now_ms;
    out
}

/// 当前该唱哪一行：最后一个 `at_ms <= now` 的行；还没开始就返回 None。
pub fn current_index(lines: &[LyricLine], now_ms: u64) -> Option<usize> {
    if lines.first().map(|line| line.at_ms).unwrap_or(0) > now_ms {
        return None;
    }
    let mut index = lines.iter().rposition(|line| line.at_ms <= now_ms)?;
    // 同一时间戳的多行（原文 + 翻译）算一行：回到这一组的第一行。
    while index > 0 && lines[index - 1].at_ms == lines[index].at_ms {
        index -= 1;
    }
    Some(index)
}

/// 同一时间戳的第二行当翻译（LRC 里双语歌词常见写法）。
fn translation_of(lines: &[LyricLine], index: usize) -> Option<String> {
    let line = lines.get(index)?;
    let next = lines.get(index + 1)?;
    if next.at_ms != line.at_ms {
        return None;
    }
    let text = next.text.trim();
    if text.is_empty() || text == line.text.trim() {
        None
    } else {
        Some(text.to_string())
    }
}

/// 每行的随机偏角：不用 rand，按行号打散成 [-spread, spread]。
fn spread_offset(index: usize, spread: f32) -> f32 {
    if spread <= 0.0 {
        return 0.0;
    }
    let mixed = (index as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .rotate_left(17);
    let unit = ((mixed >> 40) as f32) / ((1u32 << 24) as f32); // 0..1
    (unit * 2.0 - 1.0) * spread
}

/// 锚点：镜头前方 `distance` 格，带一点弹簧跟随，太远就拉回来。
fn anchor_of(now_ms: u64, camera: CameraInfo, options: &Options, anim: &mut Anim) -> [f64; 3] {
    let distance = options.distance as f64;
    let mut pitch = (camera.pitch - 4.0).clamp(-60.0, 30.0);
    if options.above_ground {
        // 别低于眼睛下方 GROUND_MARGIN 格：换算成该距离处最多能往下多少度。
        let limit = max_pitch(distance);
        pitch = pitch.min(limit);
    }
    let yaw = camera.yaw + anim.yaw_offset;
    let forward = forward_vector(yaw, pitch);
    let mut target = [
        camera.eye[0] + forward[0] * distance,
        camera.eye[1] + forward[1] * distance,
        camera.eye[2] + forward[2] * distance,
    ];
    if options.above_ground {
        let floor = camera.eye[1] - GROUND_MARGIN;
        if target[1] < floor {
            target[1] = floor;
        }
    }
    let mut point = match anim.anchor {
        Some(anchor) => anchor,
        None => target,
    };
    // 弹簧（临界阻尼的指数逼近）：帧率无关。
    let dt = if anim.last_ms == 0 {
        0.05
    } else {
        ((now_ms.saturating_sub(anim.last_ms)) as f64 / 1000.0).clamp(0.001, 0.25)
    };
    let k = 1.0 - (-SPRING * dt).exp();
    for axis in 0..3 {
        point[axis] += (target[axis] - point[axis]) * k;
    }

    // 距离夹紧：近了推开（keep away），远了拉回两倍距离内。
    let mut delta = [
        point[0] - camera.eye[0],
        point[1] - camera.eye[1],
        point[2] - camera.eye[2],
    ];
    let mut len = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
    if len < 1e-4 {
        point = target;
        delta = [
            point[0] - camera.eye[0],
            point[1] - camera.eye[1],
            point[2] - camera.eye[2],
        ];
        len = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2])
            .sqrt()
            .max(1e-4);
    }
    let min_distance = if options.keep_away {
        distance * 0.6
    } else {
        0.5
    };
    let max_distance = distance * 2.0;
    let clamped = len.clamp(min_distance, max_distance);
    if (clamped - len).abs() > 1e-6 {
        let scale = clamped / len;
        point = [
            camera.eye[0] + delta[0] * scale,
            camera.eye[1] + delta[1] * scale,
            camera.eye[2] + delta[2] * scale,
        ];
    }
    let mut point = animate_wiggle(now_ms, options, point);
    if options.above_ground {
        let floor = camera.eye[1] - GROUND_MARGIN;
        if point[1] < floor {
            point[1] = floor;
        }
    }
    anim.anchor = Some(point);
    point
}

/// 抖动：每 1/8 秒换一次偏移（对齐 `wiggleFps 8`），幅度跟字号走。
fn animate_wiggle(now_ms: u64, options: &Options, point: [f64; 3]) -> [f64; 3] {
    if !options.wiggle {
        return point;
    }
    let step = now_ms / 125; // 8 fps
    let hash = step.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23);
    let unit = |shift: u32| ((hash >> shift) & 0xFF) as f64 / 255.0 * 2.0 - 1.0;
    let amount = 0.05 * options.scale as f64;
    [
        point[0] + unit(8) * amount,
        point[1] + unit(16) * amount,
        point[2] + unit(24) * amount,
    ]
}

/// 该距离处最多能往下多少度（Java 版 `maxPitch`）。
pub fn max_pitch(distance: f64) -> f32 {
    let ratio = (GROUND_MARGIN / distance).clamp(0.0, 1.0);
    ratio.asin().to_degrees() as f32
}

/// 世界字号：对齐 Java 的 `s = 0.03 * scale * (distance / 6.5)`，
/// 再换算成 Horizon `WorldText` 的"告示牌字号"（1.0 ≈ 原版名字牌）。
pub fn world_scale(options: &Options) -> f32 {
    (0.2256 * options.scale * options.distance).clamp(0.3, 6.0)
}

/// MC 的朝向向量（yaw 0 = +Z，pitch 正 = 向下）。
pub fn forward_vector(yaw: f32, pitch: f32) -> [f64; 3] {
    let yaw = (yaw as f64).to_radians();
    let pitch = (pitch as f64).to_radians();
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}

/// 彩虹色：20 秒一轮，纯色相环。
pub fn rainbow_color(now_ms: u64) -> u32 {
    let hue = (now_ms % 20_000) as f32 / 20_000.0;
    hsv_to_argb(hue, 0.65, 1.0)
}

/// HSV(0..1) → 0xAARRGGBB（alpha 固定 0xFF）。
pub fn hsv_to_argb(h: f32, s: f32, v: f32) -> u32 {
    let h = h.rem_euclid(1.0) * 6.0;
    let i = h.floor() as u32;
    let f = h - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    0xFF00_0000 | (channel(r) << 16) | (channel(g) << 8) | channel(b)
}

/// 按字数折行：优先在空格断，中日韩任意断。
pub fn wrap(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        current.push(ch);
        if current.chars().count() >= max_chars {
            if let Some(cut) = current.rfind(' ') {
                let head: String = current[..cut].to_string();
                let tail: String = current[cut + 1..].to_string();
                if !head.trim().is_empty() {
                    out.push(head.trim().to_string());
                }
                current = tail;
            } else {
                out.push(current.trim_end().to_string());
                current.clear();
            }
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    if out.is_empty() {
        out.push(text.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at_ms: u64, text: &str) -> LyricLine {
        LyricLine {
            at_ms,
            text: text.to_string(),
        }
    }

    fn camera() -> CameraInfo {
        CameraInfo {
            eye: [0.0, 65.0, 0.0],
            yaw: 0.0,
            pitch: 0.0,
        }
    }

    #[test]
    fn forward_follows_minecraft_yaw() {
        let forward = forward_vector(0.0, 0.0);
        assert!((forward[2] - 1.0).abs() < 1e-6, "+Z 是正前方");
        assert!(forward[0].abs() < 1e-6);
        let east = forward_vector(90.0, 0.0);
        assert!((east[0] + 1.0).abs() < 1e-6, "yaw 90 朝 -X");
        let down = forward_vector(0.0, 45.0);
        assert!(down[1] < 0.0, "pitch 为正朝下");
    }

    #[test]
    fn text_lands_in_front_of_the_camera() {
        let lines = vec![line(0, "第一句歌词"), line(5_000, "第二句")];
        let mut anim = Anim::default();
        let specs = frame(1_000, &lines, camera(), &Options::default(), &mut anim);
        let main = specs
            .iter()
            .find(|spec| spec.color >> 24 > 200)
            .expect("要有主歌词");
        assert!(main.at[2] > 3.0, "应在镜头前方，实测 z={}", main.at[2]);
        assert!((main.at[0]).abs() < 6.0, "分布角不该把它甩太远");
        assert!(main.text.starts_with('第'));
    }

    #[test]
    fn reveal_grows_with_time() {
        let lines = vec![line(0, "一二三四五六七八"), line(10_000, "下一句")];
        let early = {
            let mut anim = Anim::default();
            let specs = frame(100, &lines, camera(), &Options::default(), &mut anim);
            specs.last().map(|spec| spec.text.clone()).unwrap_or_default()
        };
        let late = {
            let mut anim = Anim::default();
            let specs = frame(6_000, &lines, camera(), &Options::default(), &mut anim);
            specs.last().map(|spec| spec.text.clone()).unwrap_or_default()
        };
        assert!(
            late.chars().count() >= early.chars().count(),
            "时间越靠后显示越多：{early} → {late}"
        );
    }

    #[test]
    fn nothing_before_the_first_timestamp() {
        let lines = vec![line(3_000, "以后才唱")];
        let mut anim = Anim::default();
        assert!(frame(1_000, &lines, camera(), &Options::default(), &mut anim).is_empty());
        assert!(frame(0, &[], camera(), &Options::default(), &mut anim).is_empty());
    }

    #[test]
    fn disabled_produces_nothing() {
        let lines = vec![line(0, "歌词")];
        let mut anim = Anim::default();
        let options = Options {
            enabled: false,
            ..Options::default()
        };
        assert!(frame(500, &lines, camera(), &options, &mut anim).is_empty());
    }

    #[test]
    fn rainbow_cycles_through_colours() {
        let a = rainbow_color(0);
        let b = rainbow_color(5_000);
        let c = rainbow_color(10_000);
        assert_ne!(a, b);
        assert_ne!(b, c);
        assert_eq!(a >> 24, 0xFF, "必须不透明");
    }

    #[test]
    fn above_ground_keeps_lyrics_up() {
        let options = Options {
            above_ground: true,
            distance: 5.0,
            ..Options::default()
        };
        let lines = vec![line(0, "别掉进地里")];
        let mut anim = Anim::default();
        let specs = frame(
            2_000,
            &lines,
            CameraInfo {
                eye: [0.0, 64.0, 0.0],
                yaw: 0.0,
                pitch: 90.0,
            },
            &options,
            &mut anim,
        );
        let main = specs
            .iter()
            .find(|spec| spec.color >> 24 > 100)
            .expect("有歌词");
        assert!(
            main.at[1] >= 64.0 - GROUND_MARGIN - 1e-6,
            "不能低于眼睛下方 0.5 格，实测 y={}",
            main.at[1]
        );
    }

    #[test]
    fn glow_adds_extra_copies() {
        let lines = vec![line(0, "光晕")];
        let mut with = Anim::default();
        let mut without = Anim::default();
        let glow = frame(2_000, &lines, camera(), &Options::default(), &mut with);
        let plain = frame(
            2_000,
            &lines,
            camera(),
            &Options {
                glow: false,
                ..Options::default()
            },
            &mut without,
        );
        assert_eq!(glow.len(), plain.len() + 4, "四向光晕");
    }

    #[test]
    fn translation_line_is_drawn_smaller() {
        let lines = vec![line(0, "hello world"), line(0, "你好世界")];
        let mut anim = Anim::default();
        let specs = frame(3_500, &lines, camera(), &Options::default(), &mut anim);
        let scaled: Vec<&TextSpec> = specs
            .iter()
            .filter(|spec| spec.text == "你好世界" && spec.color >> 24 > 120)
            .collect();
        assert_eq!(scaled.len(), 1, "翻译行只画一次（不含光晕副本）");
        let main = specs
            .iter()
            .find(|spec| spec.text == "hello world")
            .expect("主行");
        assert!(scaled[0].scale < main.scale);
        assert!(scaled[0].at[1] < main.at[1], "翻译在下面");
    }

    #[test]
    fn wrap_splits_long_lines() {
        assert_eq!(wrap("短句", 10), vec!["短句".to_string()]);
        let long = wrap("一二三四五六七八九十一二三四五六七八九十", 8);
        assert!(long.len() >= 3);
        assert!(long.iter().all(|chunk| chunk.chars().count() <= 10));
        let english = wrap("hello wonderful world of mine", 10);
        assert!(english.iter().all(|chunk| chunk.chars().count() <= 10));
    }

    #[test]
    fn scale_tracks_distance_like_java() {
        let near = world_scale(&Options {
            distance: 5.0,
            ..Options::default()
        });
        let far = world_scale(&Options {
            distance: 20.0,
            ..Options::default()
        });
        assert!(far > near);
        assert!(world_scale(&Options::default()) > 0.3);
    }

    #[test]
    fn keep_away_pushes_back_when_inside() {
        let options = Options {
            distance: 10.0,
            keep_away: true,
            ..Options::default()
        };
        let mut anim = Anim::default();
        let anchor = anchor_of(1_000, camera(), &options, &mut anim);
        let length = (anchor[0] * anchor[0]
            + (anchor[1] - 65.0) * (anchor[1] - 65.0)
            + anchor[2] * anchor[2])
            .sqrt();
        assert!(length >= 10.0 * 0.6 - 0.2, "实测 {length}");
    }

    #[test]
    fn blank_line_draws_nothing() {
        let lines = vec![line(0, "   ")];
        let mut anim = Anim::default();
        assert!(frame(2_000, &lines, camera(), &Options::default(), &mut anim).is_empty());
    }

    #[test]
    fn options_sanitize_clamps_ranges() {
        let options = Options {
            scale: 99.0,
            distance: f32::NAN,
            spread: -5.0,
            ..Options::default()
        }
        .sanitize();
        assert_eq!(options.distance, 10.0);
        assert!((options.scale - 3.0).abs() < 1e-6);
        assert_eq!(options.spread, 0.0);
    }
}
