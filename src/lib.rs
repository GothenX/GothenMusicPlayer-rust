//! Gothen Music Player（GMP）0.3.0 —— Horizon 原生客户端模组。
//!
//! 本地曲库 + 游戏混音器播放 + 10 段均衡 + 封面 + 收藏/搜索/播放模式 + 灵动岛 + 播放器面板。

mod cover;
mod effects;
mod engine;
mod library;
mod lyrics3d;
mod state;
mod theme;
mod ui;
mod wall;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use mod_api::{
    AudioStreamRef, ClientHost, ClientHttpResponseEvent, ClientStoppingEvent, ClientTickPreEvent, Flow,
    GuiRenderPostEvent, Hooks, Identifier, KeyRegistration, Registrar, RegistrationContext,
    ScreenCharTypedPreEvent, ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent,
    ScreenMouseScrolledPreEvent, ScreenRenderPostEvent, SettingSpec, SubmitCustomGeometryEvent,
    WorldDepth, WorldText,
};

use engine::Player;
use library::{LyricLine, Track};
use state::{PlayMode, State};
use theme::Theme;

const MOD_ID: &str = "gmp";
const COVER_ID: &str = "gmp:cover";
const THEME_SETTING: &str = "theme";
const VOLUME_SETTING: &str = "volume";
const ISLAND_SETTING: &str = "island";
const ISLAND_ANCHOR_SETTING: &str = "island_anchor";
const LYRICS_SETTING: &str = "lyrics";
const LYRICS3D_SETTING: &str = "lyrics3d";

/// 需要宿主（`&mut ClientHost`）的动作，先在钩子里记录，下一 tick 执行。
#[derive(Clone, Debug)]
enum Pending {
    Start(usize),
    Step(isize),
    TogglePlay,
    Seek(u64),
    SeekRel(i64),
    ToggleFavorite(Option<usize>),
    CycleMode,
    CycleEq,
    SetTab(usize),
    SetEq(usize, f32),
    /// 设置页调整：项目 id + 方向（+1 / -1）。
    Adjust(usize, i8),
    NewPlaylist,
    OpenPlaylist(Option<String>),
    AddCurrent,
    RemoveFromPlaylist(String, String),
    DeletePlaylist(String),
    Close,
}

struct Inner {
    state: State,
    tracks: Vec<Track>,
    scanning: bool,
    scanned: bool,
    /// 是否已经尝试恢复上次播放位置。
    restored: bool,
    current: Option<usize>,
    lyrics: Vec<LyricLine>,
    player: Option<Arc<Player>>,
    stream: Option<AudioStreamRef>,
    tab: usize,
    scroll: usize,
    query: String,
    searching: bool,
    /// 当前曲目的封面纹理是否可用。
    cover_ok: bool,
    /// 后台解出来、等着上传的封面：(曲目键, 宽, 高, RGBA)。
    cover_pending: Option<(String, u32, u32, Vec<u8>)>,
    last_size: [f32; 2],
    error: Option<String>,
    pending: Vec<Pending>,
    /// 上次读到的设置值，用来判断玩家是否真的改了设置，避免每秒覆盖面板里的手调。
    settings: Option<(usize, f32, bool, usize, bool, bool)>,
    dirty: bool,
    /// 状态文件是否已经读过（只读一次，重扫曲库不能覆盖内存里的改动）。
    loaded: bool,
    /// 已经由 "/" 触发搜索、需要吞掉紧随其后的那个 '/' 字符。
    skip_char: Option<char>,
    /// 打开中的歌单（歌单页里点进去的那一个）。
    playlist_open: Option<String>,
    /// 正在下载的在线曲目：(token, 曲目下标)。
    downloads: Vec<(u64, usize)>,
    ticks: u64,
    /// 3D 世界歌词的跨帧动画（当前行、锚点弹簧）。
    lyrics3d_anim: lyrics3d::Anim,
    /// 封面墙的动态纹理池。
    wall: wall::Store,
    /// 封面墙滚过的行数。
    wall_scroll: usize,
    /// 上次同步封面墙时的曲目指纹，用来判断曲库换没换。
    wall_synced: u64,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            state: State::default(),
            tracks: Vec::new(),
            scanning: false,
            scanned: false,
            restored: false,
            current: None,
            lyrics: Vec::new(),
            player: None,
            stream: None,
            tab: 0,
            scroll: 0,
            query: String::new(),
            searching: false,
            cover_ok: false,
            cover_pending: None,
            last_size: [320.0, 240.0],
            error: None,
            pending: Vec::new(),
            settings: None,
            dirty: false,
            loaded: false,
            skip_char: None,
            playlist_open: None,
            downloads: Vec::new(),
            ticks: 0,
            lyrics3d_anim: lyrics3d::Anim::default(),
            wall: wall::Store::default(),
            wall_scroll: 0,
            wall_synced: 0,
        }
    }
}

#[derive(Clone, Default)]
struct Gmp {
    inner: Arc<Mutex<Inner>>,
}

impl Gmp {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn sync_settings(&self, host: &dyn ClientHost) {
        let theme = host.setting_choice(THEME_SETTING).unwrap_or(0) as usize;
        let volume =
            (host.setting_f64(VOLUME_SETTING).unwrap_or(80.0) / 100.0).clamp(0.0, 1.0) as f32;
        let island = host.setting_bool(ISLAND_SETTING).unwrap_or(true);
        let anchor = host.setting_choice(ISLAND_ANCHOR_SETTING).unwrap_or(0) as usize;
        let lyrics = host.setting_bool(LYRICS_SETTING).unwrap_or(true);
        let lyrics3d = host.setting_bool(LYRICS3D_SETTING).unwrap_or(true);

        let mut inner = self.lock();
        let previous = inner.settings;
        if previous == Some((theme, volume, island, anchor, lyrics, lyrics3d)) {
            return;
        }
        inner.settings = Some((theme, volume, island, anchor, lyrics, lyrics3d));
        if previous.is_none() || previous.map(|value| value.0) != Some(theme) {
            inner.state.theme = theme;
        }
        if previous.is_none() || previous.map(|value| value.2) != Some(island) {
            inner.state.island = island;
        }
        if previous.is_none() || previous.map(|value| value.3) != Some(anchor) {
            inner.state.island_anchor = anchor.min(2);
        }
        if previous.is_none() || previous.map(|value| value.4) != Some(lyrics) {
            inner.state.lyrics = lyrics;
        }
        if previous.is_none() || previous.map(|value| value.5) != Some(lyrics3d) {
            inner.state.lyrics3d.enabled = lyrics3d;
        }
        // 只有玩家在 Options 里真的改了音量，才覆盖面板里的手调值。
        if previous
            .map(|value| (value.1 - volume).abs() > 0.001)
            .unwrap_or(false)
        {
            inner.state.volume = volume;
        }
    }

    /// 实例目录：进程工作目录就是实例目录，曲库固定在其下的 `gmp/music`。
    fn instance_dir() -> PathBuf {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    fn persist(&self) {
        let (state, loaded) = {
            let inner = self.lock();
            (inner.state.clone(), inner.loaded)
        };
        if !loaded {
            // 还没读到过玩家状态，不能拿默认值覆盖人家的文件。
            return;
        }
        if let Err(err) = state.save(&Self::instance_dir()) {
            eprintln!("[gmp] 保存状态失败：{err}");
        }
    }

    /// 加载曲库（首次）与状态（首次）。
    fn ensure_library(&self) {
        {
            let mut inner = self.lock();
            if inner.scanned || inner.scanning {
                return;
            }
            inner.scanning = true;
            if !inner.loaded {
                inner.state = State::load(&Self::instance_dir());
                inner.state.volume = inner.state.volume.clamp(0.0, 1.0);
                inner.loaded = true;
            }
        }
        let root = Self::instance_dir();
        let inner = self.inner.clone();
        let spawned = std::thread::Builder::new()
            .name("gmp-scan".to_string())
            .spawn(move || {
                let mut tracks = library::scan(&root);
                tracks.extend(library::read_online(&root));
                let mut state = inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state.tracks = tracks;
                state.scanned = true;
                state.scanning = false;
            });
        if spawned.is_err() {
            let mut state = self.lock();
            state.scanning = false;
            state.error = Some("无法启动曲库扫描线程".to_string());
        }
    }

    /// 当前页签下显示哪些曲目（已按搜索与收藏过滤）。
    fn visible(&self) -> Vec<usize> {
        let inner = self.lock();
        let favorites_only = inner.tab == 1;
        inner
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| {
                (!favorites_only || inner.state.is_favorite(&track.key))
                    && track.matches(&inner.query)
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn start_track(&self, host: &mut dyn ClientHost, index: usize) {
        let (path, key, volume, fx_settings, remote) = {
            let inner = self.lock();
            let Some(track) = inner.tracks.get(index) else {
                return;
            };
            (
                track.path.clone(),
                track.key.clone(),
                inner.state.volume,
                inner.state.fx.clone(),
                track.remote.clone(),
            )
        };
        // 在线曲目：缓存里没有就先下载，下载完在响应钩子里接着播。
        if remote.is_some() && !path.exists() {
            self.download(host, index);
            return;
        }

        let probe = match engine::probe(&path) {
            Ok(probe) => probe,
            Err(err) => {
                self.lock().error = Some(err);
                return;
            }
        };
        let lyrics = if self.lock().state.lyrics {
            library::load_lyrics(&path)
        } else {
            Vec::new()
        };

        let mut inner = self.lock();
        let mut player = inner.player.take();
        let mut stream = inner.stream.take();
        match engine::start(host, &path, &probe, volume, &mut player, &mut stream) {
            Ok(started) => {
                started.set_effects(fx_settings);
                inner.player = Some(started);
                inner.stream = stream;
                inner.current = Some(index);
                inner.lyrics = lyrics;
                inner.error = None;
                inner.scroll = 0;
                inner.state.last = Some(key.clone());
                inner.state.last_pos = 0;
                inner.dirty = true;
                inner.cover_ok = false;
                inner.cover_pending = None;
            }
            Err(err) => {
                inner.player = None;
                inner.stream = None;
                inner.error = Some(err);
            }
        }
        drop(inner);
        self.spawn_cover(key, path);
    }

    /// 发一个 HTTP GET 把在线曲目抓下来；回答在 `client_http_response` 里处理。
    fn download(&self, host: &mut dyn ClientHost, index: usize) {
        let (url, token) = {
            let mut inner = self.lock();
            let Some(track) = inner.tracks.get(index) else {
                return;
            };
            let Some(url) = track.remote.clone() else {
                return;
            };
            let label = track.label();
            let token = index as u64 + 1;
            if inner.downloads.iter().any(|(_, existing)| *existing == index) {
                return;
            }
            inner.downloads.push((token, index));
            inner.error = Some(format!("正在下载：{label}"));
            (url, token)
        };
        if let Err(refusal) = host.http_get(&url, token) {
            let mut inner = self.lock();
            inner.downloads.retain(|(existing, _)| *existing != token);
            inner.error = Some(match refusal {
                mod_api::HttpRefusal::NotPermitted | mod_api::HttpRefusal::NotInMod => {
                    "在线播放需要给模组开 HTTP 权限（horizon-mod.toml 的 http = true）".to_string()
                }
                mod_api::HttpRefusal::InvalidUrl => "在线音频地址不合法（只支持公网 http/https）".to_string(),
                mod_api::HttpRefusal::HostNotAllowed => "这个域名不在允许列表里".to_string(),
                mod_api::HttpRefusal::TooMany => "同时下载的任务太多，稍后再试".to_string(),
                _ => "在线播放请求被拒绝".to_string(),
            });
        }
    }

    /// 下载完成：写进缓存，然后从头播放。
    fn finish_download(&self, host: &mut dyn ClientHost, token: u64, status: u16, body: &[u8], failure: Option<String>) {
        let index = {
            let mut inner = self.lock();
            let index = inner
                .downloads
                .iter()
                .find(|(existing, _)| *existing == token)
                .map(|(_, index)| *index);
            inner.downloads.retain(|(existing, _)| *existing != token);
            index
        };
        let Some(index) = index else { return };
        if let Some(reason) = failure {
            self.lock().error = Some(format!("下载失败：{reason}"));
            return;
        }
        if status != 200 {
            self.lock().error = Some(format!("下载失败：HTTP {status}（多数平台会拒绝匿名直链）"));
            return;
        }
        let path = {
            let inner = self.lock();
            inner.tracks.get(index).map(|track| track.path.clone())
        };
        let Some(path) = path else { return };
        if let Some(parent) = path.parent() {
            if let Err(err) = std::fs::create_dir_all(parent) {
                self.lock().error = Some(format!("缓存目录创建失败：{err}"));
                return;
            }
        }
        if let Err(err) = std::fs::write(&path, body) {
            self.lock().error = Some(format!("写入缓存失败：{err}"));
            return;
        }
        self.start_track(host, index);
    }

    /// 当前页签的行表。绘制、点击、滚动都只认这一份，保证行号一致。
    fn build_rows(&self, inner: &Inner) -> Vec<ui::RowSpec> {
        let mut rows = Vec::new();
        match inner.tab {
            0 | 1 => {
                let favorites_only = inner.tab == 1;
                for (index, track) in inner.tracks.iter().enumerate() {
                    if favorites_only && !inner.state.is_favorite(&track.key) {
                        continue;
                    }
                    if !track.matches(&inner.query) {
                        continue;
                    }
                    let star = if inner.state.is_favorite(&track.key) {
                        "* "
                    } else {
                        ""
                    };
                    rows.push(ui::RowSpec {
                        group: track.group.clone(),
                        label: format!("{star}{}", track.label()),
                        action: ui::RowAction::Start(index),
                        highlight: inner.current == Some(index),
                    });
                }
            }
            2 => match inner.playlist_open.clone() {
                None => {
                    rows.push(ui::RowSpec {
                        group: String::new(),
                        label: "＋ 新建歌单".to_string(),
                        action: ui::RowAction::NewPlaylist,
                        highlight: false,
                    });
                    for (name, keys) in &inner.state.playlists {
                        rows.push(ui::RowSpec {
                            group: String::new(),
                            label: format!("{name}（{} 首）", keys.len()),
                            action: ui::RowAction::OpenPlaylist(name.clone()),
                            highlight: false,
                        });
                    }
                }
                Some(name) => {
                    rows.push(ui::RowSpec {
                        group: String::new(),
                        label: "＋ 把正在播放的加进来".to_string(),
                        action: ui::RowAction::AddCurrent,
                        highlight: false,
                    });
                    if let Some(keys) = inner.state.playlists.get(&name) {
                        for key in keys {
                            let found = inner.tracks.iter().position(|track| &track.key == key);
                            let (label, action) = match found {
                                Some(index) => (
                                    inner.tracks[index].label(),
                                    ui::RowAction::Start(index),
                                ),
                                None => (format!("（找不到）{key}"), ui::RowAction::None),
                            };
                            rows.push(ui::RowSpec {
                                group: String::new(),
                                label,
                                action,
                                highlight: found == inner.current,
                            });
                        }
                    }
                    rows.push(ui::RowSpec {
                        group: String::new(),
                        label: "‹ 返回歌单列表".to_string(),
                        action: ui::RowAction::ClosePlaylist,
                        highlight: false,
                    });
                }
            },
            5 => {
                if inner.query.is_empty() {
                    rows = Self::setting_rows(&inner.state);
                } else {
                    rows = Self::setting_rows(&inner.state)
                        .into_iter()
                        .filter(|row| row.label.to_lowercase().contains(&inner.query.to_lowercase()))
                        .collect();
                }
            }
            _ => {}
        }
        rows
    }

    /// 把内存里的音效设置推给播放器（播放中会平滑过渡），并安排写盘。
    fn apply_effects(&self) {
        let (player, settings) = {
            let mut inner = self.lock();
            inner.state.fx = inner.state.fx.clone().sanitize();
            inner.dirty = true;
            (inner.player.clone(), inner.state.fx.clone())
        };
        if let Some(player) = player {
            player.set_effects(settings);
        }
        self.persist();
    }

    /// 设置页的一项被点了：`dir` 为 +1 或 -1。
    fn adjust(&self, id: usize, dir: i8) {
        let mut apply = false;
        {
            let mut inner = self.lock();
            let delta = f32::from(dir);
            match id {
                0 => {
                    let count = Theme::ALL.len();
                    let index = inner.state.theme as i32 + i32::from(dir);
                    inner.state.theme = index.rem_euclid(count as i32) as usize;
                    inner.dirty = true;
                }
                1 => {
                    inner.state.volume = (inner.state.volume + delta * 0.05).clamp(0.0, 1.0);
                    inner.dirty = true;
                }
                2 => {
                    let count = effects::PRESETS.len();
                    let index = (inner.state.eq_preset as i32 + i32::from(dir))
                        .rem_euclid(count as i32) as usize;
                    inner.state.eq_preset = index;
                    inner.state.eq_custom = false;
                    let mut settings = effects::PRESETS[index].settings();
                    settings.limiter = inner.state.fx.limiter;
                    inner.state.fx = settings;
                    apply = true;
                }
                3 => {
                    inner.state.mode = inner.state.mode.next();
                    inner.dirty = true;
                }
                4 => {
                    inner.state.fx.enabled = !inner.state.fx.enabled;
                    apply = true;
                }
                5 => {
                    inner.state.fx.bass_db =
                        (inner.state.fx.bass_db + delta).clamp(0.0, 15.0);
                    inner.state.fx.enabled = true;
                    inner.state.eq_custom = true;
                    apply = true;
                }
                6 => {
                    inner.state.fx.clarity_db =
                        (inner.state.fx.clarity_db + delta).clamp(0.0, 15.0);
                    inner.state.fx.enabled = true;
                    inner.state.eq_custom = true;
                    apply = true;
                }
                7 => {
                    inner.state.fx.width = (inner.state.fx.width + delta * 0.05).clamp(0.0, 2.0);
                    inner.state.fx.enabled = true;
                    inner.state.eq_custom = true;
                    apply = true;
                }
                8 => {
                    inner.state.fx.dynamics =
                        (inner.state.fx.dynamics + delta * 0.05).clamp(0.0, 1.0);
                    inner.state.fx.enabled = true;
                    inner.state.eq_custom = true;
                    apply = true;
                }
                9 => {
                    inner.state.fx.reverb =
                        (inner.state.fx.reverb + delta * 0.05).clamp(0.0, 1.0);
                    inner.state.fx.enabled = true;
                    inner.state.eq_custom = true;
                    apply = true;
                }
                10 => {
                    inner.state.fx.limiter = !inner.state.fx.limiter;
                    apply = true;
                }
                11 => {
                    inner.state.island = !inner.state.island;
                    inner.dirty = true;
                }
                12 => {
                    inner.state.lyrics3d.enabled = !inner.state.lyrics3d.enabled;
                    inner.state.lyrics3d = inner.state.lyrics3d.sanitize();
                    inner.lyrics3d_anim.reset();
                    inner.dirty = true;
                }
                13 => {
                    let scale = inner.state.lyrics3d.scale + delta * 0.25;
                    inner.state.lyrics3d.scale = scale.clamp(0.5, 3.0);
                    inner.dirty = true;
                }
                14 => {
                    let distance = inner.state.lyrics3d.distance + delta;
                    inner.state.lyrics3d.distance = distance.clamp(3.0, 40.0);
                    inner.dirty = true;
                }
                15 => {
                    inner.state.lyrics3d.glow = !inner.state.lyrics3d.glow;
                    inner.dirty = true;
                }
                16 => {
                    inner.state.lyrics3d.rainbow = !inner.state.lyrics3d.rainbow;
                    inner.dirty = true;
                }
                17 => {
                    inner.state.lyrics3d.translation = !inner.state.lyrics3d.translation;
                    inner.dirty = true;
                }
                18 => {
                    inner.state.lyrics3d.wiggle = !inner.state.lyrics3d.wiggle;
                    inner.dirty = true;
                }
                19 => {
                    let spread = inner.state.lyrics3d.spread + delta * 5.0;
                    inner.state.lyrics3d.spread = spread.clamp(0.0, 60.0);
                    inner.dirty = true;
                }
                20 => {
                    inner.state.lyrics3d.above_ground = !inner.state.lyrics3d.above_ground;
                    inner.dirty = true;
                }
                21 => {
                    let columns = inner.state.wall_columns as i32 + i32::from(dir);
                    inner.state.wall_columns = columns.clamp(2, 4) as usize;
                    inner.wall_scroll = 0;
                    inner.dirty = true;
                }
                _ => {}
            }
        }
        if apply {
            self.apply_effects();
        } else {
            self.persist();
        }
    }

    fn setting_rows(state: &State) -> Vec<ui::RowSpec> {
        let preset_name = if state.eq_custom {
            "自定义"
        } else {
            effects::PRESET_NAMES[state.eq_preset.min(effects::PRESET_NAMES.len() - 1)]
        };
        let percent = |value: f32| (value * 100.0).round() as i32;
        let labels = [
            format!("主题：{}", Theme::from_index(state.theme).name()),
            format!("音量：{:>3}%", percent(state.volume)),
            format!("音效预设：{preset_name}"),
            format!("播放模式：{}", mode_text(state.mode)),
            format!(
                "音效链：{}",
                if state.fx.enabled { "开" } else { "关" }
            ),
            format!("低音：+{:.0} dB", state.fx.bass_db),
            format!("清晰度：+{:.0} dB", state.fx.clarity_db),
            format!("环绕：{}%（100 为原样）", percent(state.fx.width)),
            format!("动态：{}%", percent(state.fx.dynamics)),
            format!("混响：{}%", percent(state.fx.reverb)),
            format!(
                "限幅：{}",
                if state.fx.limiter { "开" } else { "关" }
            ),
            format!(
                "灵动岛：{}",
                if state.island { "开" } else { "关" }
            ),
            format!(
                "3D 世界歌词：{}",
                if state.lyrics3d.enabled { "开" } else { "关" }
            ),
            format!("歌词大小：{:.2}×", state.lyrics3d.scale),
            format!("歌词距离：{:.0} 格", state.lyrics3d.distance),
            format!(
                "歌词光晕：{}",
                if state.lyrics3d.glow { "开" } else { "关" }
            ),
            format!(
                "歌词彩虹：{}",
                if state.lyrics3d.rainbow { "开" } else { "关" }
            ),
            format!(
                "歌词翻译：{}",
                if state.lyrics3d.translation { "开" } else { "关" }
            ),
            format!(
                "歌词抖动：{}",
                if state.lyrics3d.wiggle { "开" } else { "关" }
            ),
            format!("歌词分布角：{:.0}°", state.lyrics3d.spread),
            format!(
                "歌词不落地：{}",
                if state.lyrics3d.above_ground { "开" } else { "关" }
            ),
            format!("封面墙列数：{}", state.wall_columns),
        ];
        labels
            .into_iter()
            .enumerate()
            .map(|(index, label)| ui::RowSpec {
                group: String::new(),
                label,
                action: ui::RowAction::Setting(index),
                highlight: false,
            })
            .collect()
    }

    /// 后台解封面，解好后由 tick 上传成动态纹理。
    fn spawn_cover(&self, key: String, path: PathBuf) {
        let inner = self.inner.clone();
        let spawned = std::thread::Builder::new()
            .name("gmp-cover".to_string())
            .spawn(move || {
                let decoded = cover::load(&path);
                let mut state = inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                // 期间又切歌了就丢弃这份。
                if state.state.last.as_deref() == Some(key.as_str()) {
                    state.cover_pending =
                        decoded.map(|(width, height, pixels)| (key, width, height, pixels));
                }
            });
        if spawned.is_err() {
            eprintln!("[gmp] 封面线程启动失败");
        }
    }

    /// 上传待处理的封面；失败就当没有封面，界面退化到字母块。
    fn pump_cover(&self, host: &mut dyn ClientHost) {
        let pending = self.lock().cover_pending.take();
        let Some((key, width, height, pixels)) = pending else {
            return;
        };
        let Ok(id) = Identifier::parse(COVER_ID) else {
            return;
        };
        let created = host
            .create_dynamic_texture(&id, width, height, &pixels)
            .is_ok();
        let mut inner = self.lock();
        if inner.state.last.as_deref() == Some(key.as_str()) {
            inner.cover_ok = created;
        }
    }

    /// 曲库指纹：键拼起来做 FNV-1a，用来判断封面墙要不要重建。
    fn wall_signature(keys: &[String]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for key in keys {
            for byte in key.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
            }
        }
        hash
    }

    /// 让封面墙的槽位跟上曲库；返回 true 表示这次真的重建了。
    fn sync_wall(&self, host: &mut dyn ClientHost) -> bool {
        let keys: Vec<String> = {
            let inner = self.lock();
            inner
                .tracks
                .iter()
                .take(wall::MAX_WALL)
                .map(|track| track.key.clone())
                .collect()
        };
        let signature = Self::wall_signature(&keys);
        if self.lock().wall_synced == signature {
            return false;
        }
        let release = self.lock().wall.sync(&keys);
        for name in release {
            if let Ok(id) = Identifier::parse(&name) {
                let _ = host.free_dynamic_texture(&id);
            }
        }
        let mut inner = self.lock();
        inner.wall_synced = signature;
        inner.wall_scroll = 0;
        true
    }

    /// 为封面墙里需要的那几首排解码线程（只解可见的一屏多一点）。
    fn queue_wall_decodes(&self) {
        let jobs: Vec<(usize, PathBuf)> = {
            let mut inner = self.lock();
            if inner.tab != 3 {
                return;
            }
            let count = inner.wall.slots.len().min(inner.tracks.len());
            if count == 0 {
                return;
            }
            let columns = inner.state.wall_columns.max(1);
            let rows = 4;
            let start = inner.wall_scroll * columns;
            let end = (start + columns * rows).min(count);
            let mut jobs = Vec::new();
            for index in start..end {
                if !inner.wall.should_decode(index) {
                    continue;
                }
                let path = inner.tracks.get(index).map(|track| track.path.clone());
                match path {
                    Some(path) if path.exists() => {
                        inner.wall.mark_queued(index);
                        jobs.push((index, path));
                    }
                    _ => inner.wall.mark_failed(index),
                }
            }
            jobs
        };
        for (index, path) in jobs {
            let inner = self.inner.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("gmp-wall-{index}"))
                .spawn(move || {
                    if let Some((width, height, pixels)) =
                        cover::load_sized(&path, cover::WALL_SIDE)
                    {
                        let mut state = inner
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        state.wall.deliver(index, width, height, pixels);
                    } else {
                        let mut state = inner
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        state.wall.mark_failed(index);
                    }
                });
            if spawned.is_err() {
                self.lock().wall.mark_failed(index);
            }
        }
    }

    /// 把解好的封面传成动态纹理（每格一张 `gmp:cover/N`）。
    fn pump_wall(&self, host: &mut dyn ClientHost) {
        let pending = {
            let mut inner = self.lock();
            std::mem::take(&mut inner.wall.pending)
        };
        for (index, width, height, pixels) in pending {
            let name = self.lock().wall.sprite(index).map(str::to_string);
            let Some(name) = name else { continue };
            let Ok(id) = Identifier::parse(&name) else {
                continue;
            };
            let created = host.create_dynamic_texture(&id, width, height, &pixels);
            let ok = match created {
                Ok(()) => true,
                Err(mod_api::DynamicTextureError::NameTaken) => host
                    .update_dynamic_texture(&id, width, height, &pixels)
                    .is_ok(),
                Err(_) => false,
            };
            let mut inner = self.lock();
            if ok {
                inner.wall.mark_ready(index);
            } else {
                inner.wall.mark_failed(index);
            }
        }
    }

    fn toggle_favorite_at(&self, index: Option<usize>, _host: &mut dyn ClientHost) {
        let Some(index) = index else { return };
        let mut inner = self.lock();
        let Some(key) = inner.tracks.get(index).map(|track| track.key.clone()) else {
            return;
        };
        let added = inner.state.toggle_favorite(&key);
        inner.dirty = true;
        drop(inner);
        self.persist();
        let _ = added;
    }

    fn toggle_play(&self, host: &mut dyn ClientHost) {
        let player = self.lock().player.clone();
        match player {
            Some(player) => {
                let paused = !player.paused.load(Ordering::Relaxed);
                player.paused.store(paused, Ordering::Relaxed);
            }
            None => {
                let index = self
                    .lock()
                    .current
                    .or_else(|| self.visible().first().copied());
                if let Some(index) = index {
                    self.start_track(host, index);
                }
            }
        }
    }

    /// 切歌。`auto` 为真表示上一首播完了，用来区分顺序播放要不要停。
    fn advance(&self, host: &mut dyn ClientHost, delta: isize, auto: bool) {
        let (count, current, mode) = {
            let inner = self.lock();
            (inner.tracks.len(), inner.current, inner.state.mode)
        };
        if count == 0 {
            return;
        }
        let next = next_index(
            mode,
            auto,
            current,
            count,
            delta,
            random_index(count, current),
        );
        match next {
            Some(next) => self.start_track(host, next),
            None => {
                // 顺序播放到末尾：停止，停在最后一首的结尾。
                let mut inner = self.lock();
                if let Some(player) = inner.player.take() {
                    player.stop.store(true, Ordering::Relaxed);
                }
                inner.stream = None;
                inner.state.last_pos = 0;
                inner.dirty = true;
            }
        }
    }

    fn cycle_mode(&self) {
        let mut inner = self.lock();
        inner.state.mode = inner.state.mode.next();
        inner.dirty = true;
        drop(inner);
        self.persist();
    }

    fn cycle_eq(&self) {
        let (player, gains) = {
            let mut inner = self.lock();
            let next = (inner.state.eq_preset + 1) % effects::PRESETS.len();
            inner.state.eq_preset = next;
            inner.state.eq_custom = false;
            let mut settings = effects::PRESETS[next].settings();
            settings.limiter = inner.state.fx.limiter;
            inner.state.fx = settings;
            inner.dirty = true;
            (inner.player.clone(), inner.state.fx.clone())
        };
        if let Some(player) = player {
            player.set_effects(gains);
        }
        self.persist();
    }

    fn set_eq_band(&self, band: usize, gain: f32) {
        let (player, gains) = {
            let mut inner = self.lock();
            if band >= effects::BAND_COUNT {
                return;
            }
            inner.state.fx.bands[band] = gain.clamp(-effects::MAX_BAND_DB, effects::MAX_BAND_DB);
            // 手调之后就不再算某个预设了。
            inner.state.eq_custom = true;
            inner.state.fx.enabled = true;
            inner.dirty = true;
            (inner.player.clone(), inner.state.fx.clone())
        };
        if let Some(player) = player {
            player.set_effects(gains);
        }
    }

    fn run_pending(&self, host: &mut dyn ClientHost) {
        let pending = {
            let mut inner = self.lock();
            std::mem::take(&mut inner.pending)
        };
        for action in pending {
            match action {
                Pending::Start(index) => self.start_track(host, index),
                Pending::Step(delta) => self.advance(host, delta, false),
                Pending::TogglePlay => self.toggle_play(host),
                Pending::Seek(ms) => {
                    if let Some(player) = self.lock().player.clone() {
                        player.seek_ms.store(ms, Ordering::Relaxed);
                        player.position_ms.store(ms, Ordering::Relaxed);
                    }
                }
                Pending::SeekRel(delta) => {
                    let player = self.lock().player.clone();
                    if let Some(player) = player {
                        let position = player.position_ms.load(Ordering::Relaxed);
                        let duration = player.duration_ms.load(Ordering::Relaxed);
                        let target = (position as i64 + delta).max(0) as u64;
                        let target = if duration > 0 {
                            target.min(duration.saturating_sub(1))
                        } else {
                            target
                        };
                        player.seek_ms.store(target, Ordering::Relaxed);
                        player.position_ms.store(target, Ordering::Relaxed);
                    }
                }
                Pending::ToggleFavorite(index) => self.toggle_favorite_at(index, host),
                Pending::CycleMode => self.cycle_mode(),
                Pending::CycleEq => self.cycle_eq(),
                Pending::SetTab(tab) => {
                    let mut inner = self.lock();
                    inner.tab = tab.min(ui::TABS.len() - 1);
                    inner.scroll = 0;
                }
                Pending::SetEq(band, gain) => self.set_eq_band(band, gain),
                Pending::Adjust(id, dir) => self.adjust(id, dir),
                Pending::NewPlaylist => {
                    let name = {
                        let mut inner = self.lock();
                        let name = inner.state.create_playlist();
                        inner.playlist_open = Some(name.clone());
                        inner.dirty = true;
                        name
                    };
                    let _ = name;
                    self.persist();
                }
                Pending::OpenPlaylist(name) => {
                    let mut inner = self.lock();
                    inner.playlist_open = name;
                    inner.scroll = 0;
                }
                Pending::AddCurrent => {
                    let added = {
                        let mut inner = self.lock();
                        let name = inner.playlist_open.clone();
                        let key = inner
                            .current
                            .and_then(|index| inner.tracks.get(index))
                            .map(|track| track.key.clone());
                        match (name, key) {
                            (Some(name), Some(key)) => inner.state.add_to_playlist(&name, &key),
                            _ => false,
                        }
                    };
                    if added {
                        self.lock().dirty = true;
                        self.persist();
                    }
                }
                Pending::RemoveFromPlaylist(name, key) => {
                    let removed = self.lock().state.remove_from_playlist(&name, &key);
                    if removed {
                        self.lock().dirty = true;
                        self.persist();
                    }
                }
                Pending::DeletePlaylist(name) => {
                    let removed = self.lock().state.remove_playlist(&name);
                    if removed {
                        let mut inner = self.lock();
                        if inner.playlist_open.as_deref() == Some(name.as_str()) {
                            inner.playlist_open = None;
                        }
                        inner.dirty = true;
                        drop(inner);
                        self.persist();
                    }
                }
                Pending::Close => host.mod_screen_close(MOD_ID),
            }
        }
    }

    /// 曲库扫完一次后，接上上次的曲目与进度。
    fn restore_last(&self, host: &mut dyn ClientHost) {
        let (key, position, ready) = {
            let inner = self.lock();
            (
                inner.state.last.clone(),
                inner.state.last_pos,
                inner.scanned && !inner.restored && inner.player.is_none(),
            )
        };
        if !ready {
            return;
        }
        self.lock().restored = true;
        let Some(key) = key else { return };
        if position < 3_000 {
            return;
        }
        let index = {
            let inner = self.lock();
            inner.tracks.iter().position(|track| track.key == key)
        };
        if let Some(index) = index {
            self.start_track(host, index);
            if let Some(player) = self.lock().player.clone() {
                player.seek_ms.store(position, Ordering::Relaxed);
                player.position_ms.store(position, Ordering::Relaxed);
                player.paused.store(true, Ordering::Relaxed);
            }
        }
    }

    fn snapshot(&self) -> ViewData {
        let inner = self.lock();
        let player = inner.player.clone();
        let position = player
            .as_ref()
            .map(|player| player.position_ms.load(Ordering::Relaxed))
            .unwrap_or(0);
        let duration = player
            .as_ref()
            .map(|player| player.duration_ms.load(Ordering::Relaxed))
            .unwrap_or(0);
        let paused = player
            .as_ref()
            .map(|player| player.paused.load(Ordering::Relaxed))
            .unwrap_or(true);

        let rows = self.build_rows(&inner);

        let (title, artist) = inner
            .current
            .and_then(|index| inner.tracks.get(index))
            .map(|track| (track.title.clone(), track.artist.clone()))
            .unwrap_or_else(|| ("未在播放".to_string(), String::new()));

        let wall_tiles = {
            let count = inner.wall.slots.len().min(inner.tracks.len());
            let mut tiles = Vec::with_capacity(count);
            for index in 0..count {
                let Some(track) = inner.tracks.get(index) else {
                    break;
                };
                tiles.push(ui::WallTile {
                    title: track.title.clone(),
                    sprite: inner.wall.sprite(index).unwrap_or_default().to_string(),
                    ready: inner.wall.ready(index),
                    playing: inner.current == Some(index),
                    favorite: inner.state.is_favorite(&track.key),
                });
            }
            tiles
        };

        ViewData {
            title,
            artist,
            position_ms: position,
            duration_ms: duration,
            paused,
            tab: inner.tab,
            scroll: inner.scroll,
            rows,
            lyrics: inner.lyrics.clone(),
            theme: Theme::from_index(inner.state.theme),
            island: inner.state.island,
            island_anchor: inner.state.island_anchor,
            error: inner.error.clone(),
            query: inner.query.clone(),
            searching: inner.searching,
            mode: inner.state.mode,
            eq: inner.state.fx.bands,
            cover: inner.cover_ok,
            active: inner.current.is_some(),
            playlist_title: inner.playlist_open.clone(),
            wall: wall_tiles,
            wall_columns: inner.state.wall_columns.clamp(2, 4),
            wall_scroll: inner.wall_scroll,
            lyrics3d: inner.state.lyrics3d.enabled,
        }
    }
}

struct ViewData {
    title: String,
    artist: String,
    position_ms: u64,
    duration_ms: u64,
    paused: bool,
    tab: usize,
    scroll: usize,
    rows: Vec<ui::RowSpec>,
    lyrics: Vec<LyricLine>,
    theme: Theme,
    island: bool,
    island_anchor: usize,
    error: Option<String>,
    query: String,
    searching: bool,
    mode: PlayMode,
    eq: [f32; 10],
    cover: bool,
    active: bool,
    playlist_title: Option<String>,
    wall: Vec<ui::WallTile>,
    wall_columns: usize,
    wall_scroll: usize,
    lyrics3d: bool,
}

fn mode_text(mode: PlayMode) -> &'static str {
    match mode {
        PlayMode::Sequential => "顺序",
        PlayMode::LoopAll => "循环",
        PlayMode::LoopOne => "单曲",
        PlayMode::Shuffle => "随机",
    }
}

impl ViewData {
    fn view(&self) -> ui::View<'_> {
        ui::View {
            palette: self.theme.palette(),
            title: &self.title,
            artist: &self.artist,
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            paused: self.paused,
            tab: self.tab,
            scroll: self.scroll,
            rows: &self.rows,
            playlist_title: self.playlist_title.as_deref(),
            lyrics: &self.lyrics,
            island: None,
            error: self.error.as_deref(),
            query: &self.query,
            searching: self.searching,
            mode_name: mode_text(self.mode),
            eq: self.eq,
            cover: self.cover,
            wall: &self.wall,
            wall_columns: self.wall_columns,
            wall_scroll: self.wall_scroll,
            lyrics3d: self.lyrics3d,
        }
    }
}

struct Painter<'a>(&'a mut dyn mod_api::DrawContext);

impl ui::Painter for Painter<'_> {
    fn fill(&mut self, rect: [f32; 4], argb: u32) {
        self.0.fill(rect, argb);
    }
    fn fill_gradient(&mut self, rect: [f32; 4], top: u32, bottom: u32) {
        self.0.fill_gradient(rect, top, bottom);
    }
    fn text(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool) {
        self.0.text(text, at, argb, shadow);
    }
    fn text_scaled(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool, scale: f32) {
        self.0.text_scaled(text, at, argb, shadow, scale);
    }
    fn sprite(&mut self, name: &str, src: [f32; 4], dst: [f32; 4], tint: Option<u32>) -> bool {
        self.0.sprite(name, src, dst, tint)
    }
}

/// 下一首是谁：抽出来做成纯函数，方便把各种播放模式都测一遍。
///
/// `auto` 表示上一首自然播完（顺序播放这时该停），`delta` 是手动切歌的方向，
/// `random` 是随机模式下的候选下标（由 [`random_index`] 生成）。
fn next_index(
    mode: PlayMode,
    auto: bool,
    current: Option<usize>,
    count: usize,
    delta: isize,
    random: usize,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match (mode, auto, current) {
        (PlayMode::LoopOne, true, Some(current)) => Some(current),
        (PlayMode::Shuffle, _, _) => Some(random.min(count - 1)),
        (PlayMode::Sequential, true, Some(current)) => {
            let index = current as isize + delta;
            if index >= 0 && index < count as isize {
                Some(index as usize)
            } else {
                None
            }
        }
        (_, _, Some(current)) => {
            let index = current as isize + delta;
            Some(index.rem_euclid(count as isize) as usize)
        }
        (_, _, None) => Some(0),
    }
}

/// 随机下一首：线性同余，够用且不引入额外依赖。
fn random_index(count: usize, current: Option<usize>) -> usize {
    if count <= 1 {
        return 0;
    }
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    let mixed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let candidate = (mixed >> 33) as usize % count;
    match current {
        Some(current) if candidate == current => (candidate + 1) % count,
        _ => candidate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_stops_at_the_end() {
        assert_eq!(next_index(PlayMode::Sequential, true, Some(2), 3, 1, 0), None);
        assert_eq!(next_index(PlayMode::Sequential, true, Some(0), 3, 1, 0), Some(1));
        assert_eq!(next_index(PlayMode::Sequential, true, Some(0), 3, -1, 0), None);
    }

    #[test]
    fn manual_step_wraps_in_every_mode() {
        assert_eq!(next_index(PlayMode::Sequential, false, Some(2), 3, 1, 0), Some(0));
        assert_eq!(next_index(PlayMode::Sequential, false, Some(0), 3, -1, 0), Some(2));
        assert_eq!(next_index(PlayMode::LoopAll, true, Some(2), 3, 1, 0), Some(0));
        assert_eq!(next_index(PlayMode::LoopAll, true, Some(0), 3, -1, 0), Some(2));
    }

    #[test]
    fn loop_one_repeats_only_on_finish() {
        assert_eq!(next_index(PlayMode::LoopOne, true, Some(1), 4, 1, 3), Some(1));
        assert_eq!(next_index(PlayMode::LoopOne, false, Some(1), 4, 1, 3), Some(2));
        assert_eq!(next_index(PlayMode::LoopOne, false, Some(3), 4, 1, 3), Some(0));
    }

    #[test]
    fn shuffle_uses_the_candidate_and_clamps() {
        assert_eq!(next_index(PlayMode::Shuffle, true, Some(0), 3, 1, 2), Some(2));
        assert_eq!(next_index(PlayMode::Shuffle, true, Some(0), 3, 1, 99), Some(2));
    }

    #[test]
    fn empty_library_never_advances() {
        assert_eq!(next_index(PlayMode::LoopAll, true, None, 0, 1, 0), None);
        assert_eq!(random_index(0, None), 0);
    }

    #[test]
    fn nothing_playing_starts_at_first() {
        assert_eq!(next_index(PlayMode::Sequential, true, None, 5, 1, 0), Some(0));
    }

    #[test]
    fn random_never_returns_current_when_multiple() {
        for _ in 0..50 {
            let index = random_index(4, Some(2));
            assert!(index < 4);
            assert_ne!(index, 2);
        }
        assert_eq!(random_index(1, Some(0)), 0);
    }

    #[test]
    fn mode_texts_are_distinct() {
        let mut seen = Vec::new();
        for mode in PlayMode::ALL {
            let text = mode_text(mode);
            assert!(!seen.contains(&text));
            seen.push(text);
        }
    }
}

#[mod_api::horizon_mod]
impl Hooks for Gmp {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        registrar.register_key_mapping(
            KeyRegistration::new("open", "key.keyboard.g")
                .label("key.gmp.open")
                .category("key.categories.misc"),
        );
        let _ = registrar.register_setting(SettingSpec::choice(
            THEME_SETTING,
            "gmp.setting.theme",
            (0..Theme::ALL.len()).map(|index| format!("gmp.theme.{index}")),
            2,
        ));
        let _ = registrar.register_setting(SettingSpec::range(
            VOLUME_SETTING,
            "gmp.setting.volume",
            0.0,
            100.0,
            1.0,
            80.0,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            ISLAND_SETTING,
            "gmp.setting.island",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::choice(
            ISLAND_ANCHOR_SETTING,
            "gmp.setting.island_anchor",
            [
                "gmp.anchor.top_center",
                "gmp.anchor.top_left",
                "gmp.anchor.top_right",
            ],
            0,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            LYRICS_SETTING,
            "gmp.setting.lyrics",
            true,
        ));
        let _ = registrar.register_setting(SettingSpec::toggle(
            LYRICS3D_SETTING,
            "gmp.setting.lyrics3d",
            true,
        ));
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _: &mut ClientTickPreEvent) {
        self.ensure_library();
        self.sync_settings(host);
        self.restore_last(host);
        self.pump_cover(host);
        self.sync_wall(host);
        self.pump_wall(host);
        self.queue_wall_decodes();

        let (finished, ticks) = {
            let mut inner = self.lock();
            inner.ticks = inner.ticks.wrapping_add(1);
            // 每 5 分钟重扫一次曲库，游戏里加歌不用重启。
            if inner.scanned && inner.ticks % 6000 == 0 {
                inner.scanned = false;
                inner.restored = true;
            }
            let finished = inner
                .player
                .as_ref()
                .map(|player| player.finished.load(Ordering::Relaxed))
                .unwrap_or(false);
            (finished, inner.ticks)
        };

        // 每 5 秒最多写一次盘，避免频繁 IO。
        if ticks % 100 == 0 {
            let dirty = self.lock().dirty;
            if dirty {
                self.lock().dirty = false;
                self.persist();
            }
        }

        if host.consume_click(MOD_ID, "open") {
            if host.mod_screen() == Some(MOD_ID) {
                host.mod_screen_close(MOD_ID);
            } else {
                host.mod_screen_open(MOD_ID);
            }
        }

        if finished {
            let position = self
                .lock()
                .player
                .as_ref()
                .map(|player| player.duration_ms.load(Ordering::Relaxed))
                .unwrap_or(0);
            {
                let mut inner = self.lock();
                inner.state.last_pos = position;
            }
            self.advance(host, 1, true);
        }

        let (volume, player, position) = {
            let inner = self.lock();
            (
                inner.state.volume,
                inner.player.clone(),
                inner
                    .player
                    .as_ref()
                    .map(|player| player.position_ms.load(Ordering::Relaxed))
                    .unwrap_or(0),
            )
        };
        if let Some(player) = player {
            player.volume.store(volume.to_bits(), Ordering::Relaxed);
            // 每 5 秒记一次进度，崩溃也能接上。
            if ticks % 100 == 0 && position > 0 {
                self.lock().state.last_pos = position;
                self.lock().dirty = true;
            }
        }

        self.run_pending(host);
    }

    fn gui_render_post(&self, host: &dyn ClientHost, event: &mut GuiRenderPostEvent<'_>) {
        if host.mod_screen() == Some(MOD_ID) {
            return;
        }
        if event.gui_hidden || !event.focused {
            return;
        }
        let data = self.snapshot();
        if !data.island || !data.active {
            return;
        }
        let mut painter = Painter(event.batch);
        let size = painter.0.size();
        let anchor = match data.island_anchor {
            1 => 8.0,
            2 => (size[0] - 250.0).max(0.0),
            _ => 0.0,
        };
        let mut view = data.view();
        view.island = Some([anchor, 6.0]);
        ui::draw_island(&mut painter, &view);
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if host.mod_screen() != Some(MOD_ID) {
            return;
        }
        let mut painter = Painter(event.draw);
        let size = painter.0.size();
        self.lock().last_size = size;
        let layout = ui::layout(size);
        let data = self.snapshot();
        let view = data.view();
        ui::draw_panel(&mut painter, &layout, &view);
    }

    fn screen_mouse_button_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        let size = self.lock().last_size;
        let layout = ui::layout(size);
        let point = event.screen.mouse;
        let secondary = event.button == 1;

        let mut inner = self.lock();

        if ui::contains(layout.close, point) {
            inner.pending.push(Pending::Close);
            return Flow::Cancel;
        }
        if ui::contains(layout.play, point) {
            inner.pending.push(Pending::TogglePlay);
            return Flow::Cancel;
        }
        if ui::contains(layout.prev, point) {
            inner.pending.push(Pending::Step(-1));
            return Flow::Cancel;
        }
        if ui::contains(layout.next, point) {
            inner.pending.push(Pending::Step(1));
            return Flow::Cancel;
        }
        if ui::contains(layout.mode, point) {
            inner.pending.push(Pending::CycleMode);
            return Flow::Cancel;
        }
        if ui::contains(layout.search, point) {
            inner.searching = true;
            return Flow::Cancel;
        }
        let bar = [
            layout.progress[0],
            layout.progress[1] - 3.0,
            layout.progress[2],
            10.0,
        ];
        if ui::contains(bar, point) {
            let ratio =
                ((point[0] - layout.progress[0]) / layout.progress[2].max(1.0)).clamp(0.0, 1.0);
            let duration = inner
                .player
                .as_ref()
                .map(|player| player.duration_ms.load(Ordering::Relaxed))
                .unwrap_or(0);
            if duration > 0 {
                inner
                    .pending
                    .push(Pending::Seek((duration as f32 * ratio) as u64));
            }
            return Flow::Cancel;
        }
        for (index, rect) in layout.tabs.iter().enumerate() {
            if ui::contains(*rect, point) {
                inner.tab = index;
                inner.scroll = 0;
                return Flow::Cancel;
            }
        }

        let body = layout.body;
        if ui::contains(body, point) {
            match inner.tab {
                0 | 1 | 2 => {
                    let rows = self.build_rows(&inner);
                    let row = ((point[1] - body[1]) / ui::ROW_HEIGHT).floor() as i64;
                    if row >= 0 {
                        if let Some(action) =
                            ui::action_at(&rows, inner.scroll, layout.rows.max(1), row as usize)
                        {
                            match action {
                                ui::RowAction::Start(index) => {
                                    if secondary && inner.tab == 1 {
                                        inner.pending.push(Pending::ToggleFavorite(Some(index)));
                                    } else if secondary && inner.tab == 2 {
                                        // 在歌单里右键 = 从歌单移出。
                                        if let (Some(name), Some(key)) = (
                                            inner.playlist_open.clone(),
                                            inner.tracks.get(index).map(|track| track.key.clone()),
                                        ) {
                                            inner
                                                .pending
                                                .push(Pending::RemoveFromPlaylist(name, key));
                                        }
                                    } else {
                                        inner.pending.push(Pending::Start(index));
                                    }
                                }
                                ui::RowAction::OpenPlaylist(name) => {
                                    if secondary {
                                        inner.pending.push(Pending::DeletePlaylist(name));
                                    } else {
                                        inner.pending.push(Pending::OpenPlaylist(Some(name)));
                                    }
                                }
                                ui::RowAction::ClosePlaylist => {
                                    inner.pending.push(Pending::OpenPlaylist(None));
                                }
                                ui::RowAction::NewPlaylist => inner.pending.push(Pending::NewPlaylist),
                                ui::RowAction::AddCurrent => inner.pending.push(Pending::AddCurrent),
                                ui::RowAction::Setting(_) => {}
                                ui::RowAction::None => {}
                            }
                        }
                    }
                }
                3 => {
                    // 封面墙：点封面 = 播放，右键 = 收藏/取消。
                    let count = inner.wall.slots.len().min(inner.tracks.len());
                    let cells = wall::grid(body, inner.state.wall_columns, count, inner.wall_scroll);
                    if let Some(cell) = wall::cell_at(&cells, point) {
                        if secondary {
                            inner.pending.push(Pending::ToggleFavorite(Some(cell.index)));
                        } else {
                            inner.pending.push(Pending::Start(cell.index));
                        }
                    }
                }
                5 => {
                    let rows = self.build_rows(&inner);
                    let visible = ui::setting_rows_visible(&layout);
                    let row = ((point[1] - body[1]) / ui::SETTING_ROW_HEIGHT).floor() as i64;
                    let over_bars = ui::contains(layout.eq_bars, point);
                    if !over_bars && row >= 0 && row < visible as i64 {
                        if let Some(ui::RowAction::Setting(id)) =
                            ui::action_at(&rows, inner.scroll, visible, row as usize)
                        {
                            let dir: i8 = if secondary { -1 } else { 1 };
                            inner.pending.push(Pending::Adjust(id, dir));
                        }
                    } else if over_bars {
                        if let Some((band, gain)) = ui::eq_band_at(&layout, point) {
                            inner.pending.push(Pending::SetEq(band, gain));
                        }
                    }
                }
                _ => {}
            }
            return Flow::Cancel;
        }

        Flow::Continue
    }

    fn screen_mouse_scrolled_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenMouseScrolledPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        let delta = event.scroll[1];
        if delta == 0.0 {
            return Flow::Cancel;
        }
        let mut inner = self.lock();
        match inner.tab {
            0 | 1 | 2 | 5 => {
                let max = self.build_rows(&inner).len().saturating_sub(1);
                if delta > 0.0 {
                    inner.scroll = inner.scroll.saturating_sub(1);
                } else {
                    inner.scroll = (inner.scroll + 1).min(max);
                }
            }
            3 => {
                let columns = inner.state.wall_columns.max(1);
                let count = inner.wall.slots.len().min(inner.tracks.len());
                let total_rows = count.div_ceil(columns);
                let max = total_rows.saturating_sub(1);
                if delta > 0.0 {
                    inner.wall_scroll = inner.wall_scroll.saturating_sub(1);
                } else {
                    inner.wall_scroll = (inner.wall_scroll + 1).min(max);
                }
            }
            _ => {}
        }
        Flow::Cancel
    }

    fn screen_char_typed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenCharTypedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        let mut inner = self.lock();
        if let Some(skip) = inner.skip_char {
            inner.skip_char = None;
            if skip == event.c {
                return Flow::Cancel;
            }
        }
        if !inner.searching {
            // 直接按 "/" 开始搜索。
            if event.c == '/' {
                inner.searching = true;
                inner.skip_char = None;
                return Flow::Cancel;
            }
            return Flow::Continue;
        }
        if event.c.is_control() {
            return Flow::Cancel;
        }
        if inner.query.chars().count() < 40 {
            inner.query.push(event.c);
            inner.scroll = 0;
        }
        Flow::Cancel
    }

    fn screen_key_pressed_pre(
        &self,
        host: &dyn ClientHost,
        event: &mut ScreenKeyPressedPreEvent<'_>,
    ) -> Flow {
        if host.mod_screen() != Some(MOD_ID) {
            return Flow::Continue;
        }
        let mut inner = self.lock();
        match event.key {
            "key.keyboard.escape" => {
                if inner.searching {
                    inner.searching = false;
                    inner.query.clear();
                } else {
                    inner.pending.push(Pending::Close);
                }
            }
            "key.keyboard.enter" | "key.keyboard.keypad.enter" => {
                inner.searching = false;
            }
            "key.keyboard.backspace" => {
                if inner.searching {
                    inner.query.pop();
                    inner.scroll = 0;
                } else {
                    return Flow::Continue;
                }
            }
            "key.keyboard.space" => {
                if inner.searching {
                    // 搜索时空格是输入内容，不是播放/暂停。
                    return Flow::Continue;
                }
                inner.pending.push(Pending::TogglePlay);
            }
            "key.keyboard.left" => {
                if inner.searching {
                    return Flow::Continue;
                }
                inner.pending.push(Pending::SeekRel(-5_000));
            }
            "key.keyboard.right" => {
                if inner.searching {
                    return Flow::Continue;
                }
                inner.pending.push(Pending::SeekRel(5_000));
            }
            "key.keyboard.up" => inner.scroll = inner.scroll.saturating_sub(1),
            "key.keyboard.down" => inner.scroll = inner.scroll.saturating_add(1),
            "key.keyboard.f" => {
                let current = inner.current;
                inner.pending.push(Pending::ToggleFavorite(current));
            }
            "key.keyboard.m" => inner.pending.push(Pending::CycleMode),
            "key.keyboard.e" => inner.pending.push(Pending::CycleEq),
            "key.keyboard.tab" => {
                let next = (inner.tab + 1) % ui::TABS.len();
                inner.pending.push(Pending::SetTab(next));
            }
            "key.keyboard.slash" => {
                inner.searching = true;
                inner.skip_char = Some('/');
            }
            _ => return Flow::Continue,
        }
        Flow::Cancel
    }

    /// 3D 世界歌词：在镜头前方的世界里提交广告牌文字（`WorldDrawContext::text`）。
    ///
    /// 每帧只算一次，位置/颜色/缩放在 `lyrics3d::frame` 这个纯函数里完成；
    /// 这里只负责把结果翻译成 Horizon 的世界文字。
    fn submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
        let specs = {
            let mut inner = self.lock();
            if !inner.state.lyrics || !inner.state.lyrics3d.enabled || inner.current.is_none() {
                inner.lyrics3d_anim.reset();
                return;
            }
            let Some(camera) = host.camera() else {
                return;
            };
            let position = inner
                .player
                .as_ref()
                .map(|player| player.position_ms.load(Ordering::Relaxed))
                .unwrap_or(0);
            let info = lyrics3d::CameraInfo {
                eye: camera.position,
                yaw: camera.yaw,
                pitch: camera.pitch,
            };
            let options = inner.state.lyrics3d;
            let Inner {
                lyrics,
                lyrics3d_anim,
                ..
            } = &mut *inner;
            lyrics3d::frame(position, lyrics, info, &options, lyrics3d_anim)
        };
        for spec in specs {
            let text = WorldText::new(spec.at, spec.text, spec.color, WorldDepth::Tested)
                .scale(spec.scale);
            if event.draw.text(&text).is_err() {
                // 世界几何配额满了或者坐标不合法：这一帧剩下的就不画了，别刷屏报错。
                break;
            }
        }
    }

    fn client_http_response(&self, host: &mut dyn ClientHost, event: &mut ClientHttpResponseEvent<'_>) {
        let token = event.token;
        match &event.outcome {
            mod_api::HttpOutcome::Response { status, body } => {
                let status = *status;
                let body = body.clone();
                self.finish_download(host, token, status, &body, None);
            }
            mod_api::HttpOutcome::Failed(failure) => {
                let reason = match failure {
                    mod_api::HttpFailure::Timeout => "超时（10 秒）",
                    mod_api::HttpFailure::TooLarge => "文件太大（上限 1 MiB）",
                    mod_api::HttpFailure::Connection => "连接失败",
                    _ => "未知错误",
                };
                self.finish_download(host, token, 0, &[], Some(reason.to_string()));
            }
            _ => {}
        }
    }

    fn client_stopping(&self, _host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
        let (player, stream, position) = {
            let mut inner = self.lock();
            let position = inner
                .player
                .as_ref()
                .map(|player| player.position_ms.load(Ordering::Relaxed))
                .unwrap_or(0);
            if position > 0 {
                inner.state.last_pos = position;
            }
            (inner.player.take(), inner.stream.take(), position)
        };
        if let Some(player) = player {
            player.stop.store(true, Ordering::Relaxed);
            let _ = position;
        }
        if let Some(stream) = stream {
            stream.stop();
        }
        self.persist();
    }
}
