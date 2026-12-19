//! 播放引擎：symphonia 解码 → 游戏混音器的 PCM 音频流（`ClientHost::open_audio_stream`）。
//!
//! 每条曲目一个工作线程；暂停 / 跳转 / 音量通过原子量控制，不阻塞游戏线程。

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mod_api::{AudioStreamRef, ClientHost, SoundSource, StreamSpec};

use crate::effects::Effects;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

pub const NO_SEEK: u64 = u64::MAX;

/// 一条曲目的播放控制块，游戏线程与解码线程共享。
#[derive(Debug)]
pub struct Player {
    pub path: PathBuf,
    pub rate: u32,
    pub channels: u16,
    pub duration_ms: AtomicU64,
    pub stop: AtomicBool,
    pub paused: AtomicBool,
    pub seek_ms: AtomicU64,
    pub volume: AtomicU32,
    /// 已播放位置，毫秒。
    pub position_ms: AtomicU64,
    /// 解码到文件末尾（该切下一首）。
    pub finished: AtomicBool,
    /// 音效参数的版本号，变了就把新设置交给解码线程。
    fx_version: AtomicU64,
    fx_params: Mutex<crate::effects::Settings>,
}

impl Player {
    fn new(path: PathBuf, rate: u32, channels: u16, duration_ms: u64, volume: f32) -> Self {
        Self {
            path,
            rate,
            channels,
            duration_ms: AtomicU64::new(duration_ms),
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            seek_ms: AtomicU64::new(NO_SEEK),
            volume: AtomicU32::new(volume.to_bits()),
            position_ms: AtomicU64::new(0),
            finished: AtomicBool::new(false),
            fx_version: AtomicU64::new(0),
            fx_params: Mutex::new(crate::effects::Settings::default()),
        }
    }

    /// 提交一份新的音效设置；播放中调用会平滑过渡过去。
    pub fn set_effects(&self, settings: crate::effects::Settings) {
        let mut params = self
            .fx_params
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let next = settings.sanitize();
        if *params == next {
            return;
        }
        *params = next;
        self.fx_version.fetch_add(1, Ordering::Relaxed);
    }

    pub fn effects(&self) -> crate::effects::Settings {
        self.fx_params
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

}

/// 探测音频文件：采样率、声道数、总时长。
#[derive(Debug)]
pub struct Probe {
    pub rate: u32,
    pub channels: u16,
    pub duration_ms: u64,
}

pub fn probe(path: &Path) -> Result<Probe, String> {
    let (format, _decoder, track_id, spec) = open(path)?;
    let duration_ms = format
        .tracks()
        .iter()
        .find(|track| track.id == track_id)
        .and_then(|track| {
            track
                .codec_params
                .n_frames
                .map(|frames| (frames, track.codec_params.time_base))
        })
        .and_then(|(frames, time_base)| {
            let time_base = time_base?;
            Some((time_base.calc_time(frames).seconds as f64 * 1000.0) as u64)
        })
        .unwrap_or(0);
    Ok(Probe {
        rate: spec.rate,
        channels: spec.channels.count().clamp(1, 2) as u16,
        duration_ms,
    })
}

fn open(
    path: &Path,
) -> Result<
    (
        Box<dyn FormatReader>,
        Box<dyn symphonia::core::codecs::Decoder>,
        u32,
        symphonia::core::audio::SignalSpec,
    ),
    String,
> {
    let file = File::open(path).map_err(|err| format!("打开 {} 失败：{err}", path.display()))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| format!("无法识别音频格式：{err}"))?;
    let format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| "文件里没有可解码的音轨".to_string())?;
    let track_id = track.id;
    let spec = track
        .codec_params
        .sample_rate
        .zip(track.codec_params.channels)
        .map(|(rate, channels)| symphonia::core::audio::SignalSpec::new(rate, channels))
        .ok_or_else(|| "音轨缺少采样率或声道信息".to_string())?;
    let decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|err| format!("无法创建解码器：{err}"))?;
    Ok((format, decoder, track_id, spec))
}

/// 开始播放：打开音频流并拉起解码线程。返回新的 `Player`。
pub fn start(
    host: &dyn ClientHost,
    path: &Path,
    probe: &Probe,
    volume: f32,
    player_slot: &mut Option<Arc<Player>>,
    stream_slot: &mut Option<AudioStreamRef>,
) -> Result<Arc<Player>, String> {
    if let Some(old) = player_slot.take() {
        old.stop.store(true, Ordering::Relaxed);
    }
    if let Some(old_stream) = stream_slot.take() {
        // 立刻静音上一条流，不等旧线程把缓冲放完。
        old_stream.stop();
    }

    let rate = probe.rate.clamp(StreamSpec::MIN_RATE, StreamSpec::MAX_RATE);
    let channels = if probe.channels >= 2 { 2 } else { 1 };
    let spec = StreamSpec::new(rate, channels, SoundSource::Music)
        .with_volume(volume.clamp(0.0, 1.0))
        .with_prebuffer_ms(120);
    let stream = host
        .open_audio_stream(&spec)
        .map_err(|refusal| format!("音频输出不可用：{refusal}"))?;

    let player = Arc::new(Player::new(
        path.to_path_buf(),
        rate,
        channels,
        probe.duration_ms,
        volume,
    ));
    *stream_slot = Some(stream.clone());
    *player_slot = Some(player.clone());

    let worker = player.clone();
    let thread_stream = stream.clone();
    std::thread::Builder::new()
        .name("gmp-decode".to_string())
        .spawn(move || decode_loop(worker, thread_stream))
        .map_err(|err| format!("无法启动解码线程：{err}"))?;
    Ok(player)
}

fn decode_loop(player: Arc<Player>, stream: AudioStreamRef) {
    let (mut format, mut decoder, track_id, _spec) = match open(&player.path) {
        Ok(parts) => parts,
        Err(err) => {
            log_error(&err);
            player.finished.store(true, Ordering::Relaxed);
            return;
        }
    };

    let mut sample_buf: Option<SampleBuffer<i16>> = None;
    let mut last_spec: Option<symphonia::core::audio::SignalSpec> = None;
    let mut written_ms: u64 = 0;
    let mut last_volume = f32::NAN;
    let mut effects: Option<Effects> = None;
    let mut fx_version: u64 = u64::MAX;
    let mut frame_ms_estimate: f32 = 20.0;
    let mut processed: Vec<i16> = Vec::new();
    let mut reset_filters = true;

    loop {
        if player.stop.load(Ordering::Relaxed) {
            stream.stop();
            return;
        }

        // 跳转请求。
        let seek = player.seek_ms.swap(NO_SEEK, Ordering::Relaxed);
        if seek != NO_SEEK {
            let target = Time::from(seek as f64 / 1000.0);
            match format.seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: target,
                    track_id: Some(track_id),
                },
            ) {
                Ok(_) => {
                    written_ms = seek;
                    player.position_ms.store(seek, Ordering::Relaxed);
                    reset_filters = true;
                }
                Err(_) => {
                    // 退化成从当前位置继续；位置以实际写入为准。
                }
            }
        }

        // 音量跟随；暂停时直接压到 0，缓冲里的余音也立刻静音。
        let paused_now = player.paused.load(Ordering::Relaxed);
        let volume = if paused_now {
            0.0
        } else {
            f32::from_bits(player.volume.load(Ordering::Relaxed))
        };
        if !last_volume.is_finite() || (volume - last_volume).abs() > f32::EPSILON {
            if stream.set_volume(volume.clamp(0.0, 2.0)) {
                last_volume = volume;
            }
        }

        if paused_now {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }

        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(symphonia::core::errors::Error::ResetRequired) => continue,
            Err(_) => {
                settle_duration(&player, written_ms);
                player.finished.store(true, Ordering::Relaxed);
                return;
            }
        };
        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(symphonia::core::errors::Error::DecodeError(err)) => {
                log_error(&format!("解码错误（已跳过）：{err}"));
                continue;
            }
            Err(err) => {
                log_error(&format!("解码失败：{err}"));
                player.finished.store(true, Ordering::Relaxed);
                return;
            }
        };

        let spec = *decoded.spec();
        let needed = decoded.capacity() as u64;
        let rebuild = match &sample_buf {
            Some(buf) => buf.capacity() < needed as usize || last_spec != Some(spec),
            None => true,
        };
        if rebuild {
            sample_buf = Some(SampleBuffer::<i16>::new(needed, spec));
            last_spec = Some(spec);
        }
        let buf = sample_buf.as_mut().expect("sample buffer");
        buf.copy_interleaved_ref(decoded);

        let source = buf.samples();
        let mono;
        let samples: &[i16] = if player.channels == 1 && spec.channels.count() > 1 {
            // 立体声下混成单声道。
            let count = spec.channels.count();
            let frames = source.len() / count;
            let mut down = Vec::with_capacity(frames);
            for frame in 0..frames {
                let mut sum = 0i32;
                for channel in 0..count {
                    sum += source[frame * count + channel] as i32;
                }
                down.push((sum / count as i32) as i16);
            }
            mono = down;
            &mono[..]
        } else {
            source
        };

        // 音效链：均衡 → 低音 → 清晰度 → 宽度 → 压缩 → 混响 → 限幅。
        // 跳转/起播时清一次状态，避免残留爆音；参数改了只换目标值，链自己平滑过去。
        let rate = spec.rate as f32;
        let channels = player.channels as usize;
        let settings = player.effects();
        let chain = effects.get_or_insert_with(|| {
            frame_ms_estimate = if spec.rate > 0 {
                let frames_in_block = (samples.len() / channels.max(1)) as f32;
                (frames_in_block / spec.rate as f32 * 1000.0).clamp(1.0, 100.0)
            } else {
                20.0
            };
            Effects::new(rate, channels, settings.clone())
        });
        let version = player.fx_version.load(Ordering::Relaxed);
        if version != fx_version {
            chain.set_targets(settings);
            fx_version = version;
        }
        if reset_filters {
            chain.reset();
            reset_filters = false;
        }
        processed.clear();
        processed.extend_from_slice(samples);
        chain.process(&mut processed, frame_ms_estimate);

        let frame_size = player.channels as usize;
        let mut offset = 0usize;
        while offset < processed.len() {
            if player.stop.load(Ordering::Relaxed) || player.paused.load(Ordering::Relaxed) {
                break;
            }
            let accepted = stream.push(&processed[offset..]);
            if accepted == 0 {
                if stream.state() == mod_api::AudioStreamState::Stopped {
                    // 流被宿主回收：当作这一首结束，交给上层切下一首，别卡死。
                    settle_duration(&player, written_ms);
                    player.finished.store(true, Ordering::Relaxed);
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            offset += accepted as usize * frame_size;
            written_ms =
                written_ms.saturating_add((accepted as u64) * 1000 / player.rate.max(1) as u64);
            let buffered = stream.buffered_ms() as u64;
            let played = written_ms.saturating_sub(buffered);
            let duration = player.duration_ms.load(Ordering::Relaxed);
            let position = if duration > 0 {
                played.min(duration)
            } else {
                played
            };
            player.position_ms.store(position, Ordering::Relaxed);
        }

        // 超过时长上限（或有文件尾元数据）时收尾。
        let duration = player.duration_ms.load(Ordering::Relaxed);
        if duration > 0 && written_ms >= duration + 500 {
            player.finished.store(true, Ordering::Relaxed);
            return;
        }

        // 让出时间片，别把一整个文件灌进缓冲区。
        if stream.buffered_ms() > 400 {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// 文件没有声明时长（如部分 WAV/流式容器）时，用实际写入量补上。
fn settle_duration(player: &Player, written_ms: u64) {
    if player.duration_ms.load(Ordering::Relaxed) == 0 {
        player
            .duration_ms
            .store(written_ms.max(1), Ordering::Relaxed);
    }
}

fn log_error(message: &str) {
    eprintln!("[gmp] {message}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// 生成一段 16-bit PCM 单声道 WAV（44.1 kHz，0.25 秒）。
    fn write_wav(path: &Path) {
        let rate = 44_100u32;
        let samples = rate / 4;
        let data_len = samples * 2;
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt ").unwrap();
        file.write_all(&16u32.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap();
        file.write_all(&rate.to_le_bytes()).unwrap();
        file.write_all(&(rate * 2).to_le_bytes()).unwrap();
        file.write_all(&2u16.to_le_bytes()).unwrap();
        file.write_all(&16u16.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_len.to_le_bytes()).unwrap();
        for index in 0..samples {
            let value =
                ((index as f32 / samples as f32) * 2.0 * std::f32::consts::PI).sin() * 8000.0;
            file.write_all(&(value as i16).to_le_bytes()).unwrap();
        }
    }

    #[test]
    fn probes_generated_wav() {
        let dir = std::env::temp_dir().join("gmp-engine-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("probe.wav");
        write_wav(&path);
        let probe = probe(&path).expect("probe wav");
        assert_eq!(probe.rate, 44_100);
        assert_eq!(probe.channels, 1);
        // WAV 头不一定声明帧数；0 表示交给播放时的 EOF 结算。
        assert!(probe.duration_ms == 0 || (200..=300).contains(&probe.duration_ms));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn probe_rejects_missing_file() {
        let error = probe(Path::new("/definitely/missing/gmp-track.mp3")).unwrap_err();
        assert!(error.contains("打开"));
    }
}
