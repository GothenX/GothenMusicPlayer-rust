//! 玩家侧状态持久化：`<实例>/gmp/state.json`。
//!
//! 收藏、播放模式、音量、主题、均衡器、上次播到哪儿都写在这里，
//! 下次进游戏直接接上。写盘走「临时文件 + rename」，中途崩溃不会留下半个文件。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// 播放模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayMode {
    /// 顺序播放，播完最后一首停下。
    Sequential,
    /// 列表循环。
    LoopAll,
    /// 单曲循环。
    LoopOne,
    /// 随机播放。
    Shuffle,
}

impl PlayMode {
    pub const ALL: [Self; 4] = [
        Self::Sequential,
        Self::LoopAll,
        Self::LoopOne,
        Self::Shuffle,
    ];

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index.min(Self::ALL.len() - 1)]
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0)
    }

    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len())
    }
}

#[derive(Clone, Debug)]
pub struct State {
    pub volume: f32,
    pub theme: usize,
    pub mode: PlayMode,
    pub favorites: BTreeSet<String>,
    pub last: Option<String>,
    pub last_pos: u64,
    /// 当前音效预设下标；`eq_custom` 为真表示滑条被手调过。
    pub eq_preset: usize,
    pub eq_custom: bool,
    /// 完整音效设置（10 段 + 低音 + 清晰度 + 宽度 + 动态 + 混响 + 限幅 + 开关）。
    pub fx: crate::effects::Settings,
    pub island: bool,
    pub island_anchor: usize,
    pub lyrics: bool,
    /// 世界（3D）歌词的设置。
    pub lyrics3d: crate::lyrics3d::Options,
    /// 封面墙的列数（2..=4）。
    pub wall_columns: usize,
    /// 自建歌单：名字 → 曲目 key 列表（按加入顺序）。
    pub playlists: BTreeMap<String, Vec<String>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            volume: 0.8,
            theme: 2,
            mode: PlayMode::LoopAll,
            favorites: BTreeSet::new(),
            last: None,
            last_pos: 0,
            eq_preset: 0,
            eq_custom: false,
            fx: crate::effects::Settings::default(),
            island: true,
            island_anchor: 0,
            lyrics: true,
            lyrics3d: crate::lyrics3d::Options::default(),
            wall_columns: 3,
            playlists: BTreeMap::new(),
        }
    }
}

impl State {
    pub fn path(root: &Path) -> PathBuf {
        root.join("gmp").join("state.json")
    }

    /// 读不到或读坏了都退回默认值，绝不让启动失败。
    pub fn load(root: &Path) -> Self {
        let mut state = Self::default();
        let Ok(text) = fs::read_to_string(Self::path(root)) else {
            return state;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return state;
        };
        if let Some(volume) = value.get("volume").and_then(Value::as_f64) {
            state.volume = (volume as f32).clamp(0.0, 1.0);
        }
        if let Some(theme) = value.get("theme").and_then(Value::as_u64) {
            state.theme = theme as usize;
        }
        if let Some(mode) = value.get("mode").and_then(Value::as_u64) {
            state.mode = PlayMode::from_index(mode as usize);
        }
        if let Some(items) = value.get("favorites").and_then(Value::as_array) {
            state.favorites = items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
        }
        if let Some(last) = value.get("last").and_then(Value::as_str) {
            state.last = Some(last.to_string());
        }
        if let Some(pos) = value.get("last_pos").and_then(Value::as_u64) {
            state.last_pos = pos;
        }
        if let Some(preset) = value.get("eq_preset").and_then(Value::as_u64) {
            state.eq_preset = (preset as usize).min(crate::effects::PRESETS.len());
        }
        if let Some(custom) = value.get("eq_custom").and_then(Value::as_bool) {
            state.eq_custom = custom;
        }
        if let Some(gains) = value.get("eq").and_then(Value::as_array) {
            let mut parsed = [0.0f32; 10];
            for (slot, item) in parsed.iter_mut().zip(gains) {
                if let Some(gain) = item.as_f64() {
                    *slot = (gain as f32).clamp(-12.0, 12.0);
                }
            }
            state.fx.bands = parsed;
        }
        if let Some(island) = value.get("island").and_then(Value::as_bool) {
            state.island = island;
        }
        if let Some(anchor) = value.get("island_anchor").and_then(Value::as_u64) {
            state.island_anchor = (anchor as usize).min(2);
        }
        if let Some(lyrics) = value.get("lyrics").and_then(Value::as_bool) {
            state.lyrics = lyrics;
        }
        let lyric = &mut state.lyrics3d;
        if let Some(flag) = value.get("lyrics3d_enabled").and_then(Value::as_bool) {
            lyric.enabled = flag;
        }
        if let Some(number) = value.get("lyrics3d_scale").and_then(Value::as_f64) {
            lyric.scale = number as f32;
        }
        if let Some(number) = value.get("lyrics3d_distance").and_then(Value::as_f64) {
            lyric.distance = number as f32;
        }
        if let Some(number) = value.get("lyrics3d_spread").and_then(Value::as_f64) {
            lyric.spread = number as f32;
        }
        if let Some(flag) = value.get("lyrics3d_glow").and_then(Value::as_bool) {
            lyric.glow = flag;
        }
        if let Some(flag) = value.get("lyrics3d_rainbow").and_then(Value::as_bool) {
            lyric.rainbow = flag;
        }
        if let Some(flag) = value.get("lyrics3d_translation").and_then(Value::as_bool) {
            lyric.translation = flag;
        }
        if let Some(flag) = value.get("lyrics3d_wiggle").and_then(Value::as_bool) {
            lyric.wiggle = flag;
        }
        if let Some(flag) = value.get("lyrics3d_above_ground").and_then(Value::as_bool) {
            lyric.above_ground = flag;
        }
        if let Some(flag) = value.get("lyrics3d_keep_away").and_then(Value::as_bool) {
            lyric.keep_away = flag;
        }
        state.lyrics3d = state.lyrics3d.sanitize();
        if let Some(columns) = value.get("wall_columns").and_then(Value::as_u64) {
            state.wall_columns = (columns as usize).clamp(2, 4);
        }
        if let Some(enabled) = value.get("fx_enabled").and_then(Value::as_bool) {
            state.fx.enabled = enabled;
        }
        if let Some(bass) = value.get("fx_bass").and_then(Value::as_f64) {
            state.fx.bass_db = bass as f32;
        }
        if let Some(clarity) = value.get("fx_clarity").and_then(Value::as_f64) {
            state.fx.clarity_db = clarity as f32;
        }
        if let Some(width) = value.get("fx_width").and_then(Value::as_f64) {
            state.fx.width = width as f32;
        }
        if let Some(dynamics) = value.get("fx_dynamics").and_then(Value::as_f64) {
            state.fx.dynamics = dynamics as f32;
        }
        if let Some(reverb) = value.get("fx_reverb").and_then(Value::as_f64) {
            state.fx.reverb = reverb as f32;
        }
        if let Some(limiter) = value.get("fx_limiter").and_then(Value::as_bool) {
            state.fx.limiter = limiter;
        }
        state.fx = state.fx.sanitize();
        if let Some(playlists) = value.get("playlists").and_then(Value::as_object) {
            state.playlists = playlists
                .iter()
                .filter_map(|(name, items)| {
                    let keys: Vec<String> = items
                        .as_array()?
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    Some((name.clone(), keys))
                })
                .collect();
        }
        state
    }

    pub fn to_json(&self) -> String {
        let favorites: Vec<&str> = self.favorites.iter().map(String::as_str).collect();
        json!({
            "version": 1,
            "volume": self.volume,
            "theme": self.theme,
            "mode": self.mode.index(),
            "favorites": favorites,
            "last": self.last,
            "last_pos": self.last_pos,
            "eq_preset": self.eq_preset,
            "eq_custom": self.eq_custom,
            "eq": self.fx.bands.to_vec(),
            "island": self.island,
            "island_anchor": self.island_anchor,
            "lyrics": self.lyrics,
            "lyrics3d_enabled": self.lyrics3d.enabled,
            "lyrics3d_scale": self.lyrics3d.scale,
            "lyrics3d_distance": self.lyrics3d.distance,
            "lyrics3d_spread": self.lyrics3d.spread,
            "lyrics3d_glow": self.lyrics3d.glow,
            "lyrics3d_rainbow": self.lyrics3d.rainbow,
            "lyrics3d_translation": self.lyrics3d.translation,
            "lyrics3d_wiggle": self.lyrics3d.wiggle,
            "lyrics3d_above_ground": self.lyrics3d.above_ground,
            "lyrics3d_keep_away": self.lyrics3d.keep_away,
            "wall_columns": self.wall_columns,
            "playlists": self.playlists,
            "fx_enabled": self.fx.enabled,
            "fx_bass": self.fx.bass_db,
            "fx_clarity": self.fx.clarity_db,
            "fx_width": self.fx.width,
            "fx_dynamics": self.fx.dynamics,
            "fx_reverb": self.fx.reverb,
            "fx_limiter": self.fx.limiter,
        })
        .to_string()
    }

    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        let path = Self::path(root);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, self.to_json())?;
        // Windows 上 rename 覆盖已存在的目标会失败，先删再换。
        let _ = fs::remove_file(&path);
        fs::rename(&temporary, &path)
    }

    /// 下一个可用的歌单名（歌单 1、歌单 2……）。
    pub fn next_playlist_name(&self) -> String {
        for index in 1..=999 {
            let name = format!("歌单 {index}");
            if !self.playlists.contains_key(&name) {
                return name;
            }
        }
        "歌单".to_string()
    }

    pub fn create_playlist(&mut self) -> String {
        let name = self.next_playlist_name();
        self.playlists.insert(name.clone(), Vec::new());
        name
    }

    pub fn remove_playlist(&mut self, name: &str) -> bool {
        self.playlists.remove(name).is_some()
    }

    /// 加入歌单，已在里面就不重复。
    pub fn add_to_playlist(&mut self, name: &str, key: &str) -> bool {
        match self.playlists.get_mut(name) {
            Some(keys) => {
                if keys.iter().any(|existing| existing == key) {
                    false
                } else {
                    keys.push(key.to_string());
                    true
                }
            }
            None => false,
        }
    }

    pub fn remove_from_playlist(&mut self, name: &str, key: &str) -> bool {
        match self.playlists.get_mut(name) {
            Some(keys) => {
                let before = keys.len();
                keys.retain(|existing| existing != key);
                keys.len() != before
            }
            None => false,
        }
    }

    pub fn is_favorite(&self, key: &str) -> bool {
        self.favorites.contains(key)
    }

    /// 切换收藏，返回切换后的状态。
    pub fn toggle_favorite(&mut self, key: &str) -> bool {
        if self.favorites.remove(key) {
            false
        } else {
            self.favorites.insert(key.to_string());
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.subsec_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("gmp-state-{tag}-{nanos}"));
        let _ = fs::create_dir_all(&root);
        root
    }

    #[test]
    fn missing_file_gives_defaults() {
        let root = temp_root("missing");
        let state = State::load(&root);
        assert_eq!(state.volume, 0.8);
        assert_eq!(state.mode, PlayMode::LoopAll);
        assert!(state.favorites.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn round_trip_keeps_every_field() {
        let root = temp_root("round");
        let mut state = State::default();
        state.volume = 0.42;
        state.theme = 4;
        state.mode = PlayMode::Shuffle;
        state.favorites.insert("专辑/歌.mp3".to_string());
        state.last = Some("a/b.flac".to_string());
        state.last_pos = 91_000;
        state.eq_preset = 5;
        state.eq_custom = true;
        state.fx.enabled = true;
        state.fx.bands[0] = 4.5;
        state.fx.width = 1.4;
        state.island = false;
        state.island_anchor = 2;
        state.lyrics = false;
        state.save(&root).expect("save");
        let loaded = State::load(&root);
        assert_eq!(loaded.volume, 0.42);
        assert_eq!(loaded.theme, 4);
        assert_eq!(loaded.mode, PlayMode::Shuffle);
        assert!(loaded.is_favorite("专辑/歌.mp3"));
        assert_eq!(loaded.last.as_deref(), Some("a/b.flac"));
        assert_eq!(loaded.last_pos, 91_000);
        assert_eq!(loaded.eq_preset, 5);
        assert!(loaded.eq_custom);
        assert_eq!(loaded.fx.bands[0], 4.5);
        assert_eq!(loaded.fx.width, 1.4);
        assert!(!loaded.island);
        assert_eq!(loaded.island_anchor, 2);
        assert!(!loaded.lyrics);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_file_falls_back_to_defaults() {
        let root = temp_root("corrupt");
        let path = State::path(&root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ not json").unwrap();
        let state = State::load(&root);
        assert_eq!(state.mode, PlayMode::LoopAll);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let root = temp_root("clamp");
        let path = State::path(&root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"volume":9.0,"eq":[99,-99,0,0,0,0,0,0,0,0],"island_anchor":7,"theme":99,"mode":42}"#,
        )
        .unwrap();
        let state = State::load(&root);
        assert_eq!(state.volume, 1.0);
        assert_eq!(state.fx.bands[0], 12.0);
        assert_eq!(state.fx.bands[1], -12.0);
        assert_eq!(state.island_anchor, 2);
        assert_eq!(state.theme, 99, "主题越界由 Theme::from_index 钳住");
        assert_eq!(state.mode, PlayMode::Shuffle);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn favorite_toggle_is_stable() {
        let mut state = State::default();
        assert!(state.toggle_favorite("x"));
        assert!(state.is_favorite("x"));
        assert!(!state.toggle_favorite("x"));
        assert!(!state.is_favorite("x"));
    }

    #[test]
    fn playlists_create_add_and_remove() {
        let mut state = State::default();
        let first = state.create_playlist();
        assert_eq!(first, "歌单 1");
        assert!(state.add_to_playlist(&first, "a.mp3"));
        assert!(!state.add_to_playlist(&first, "a.mp3"), "重复加入应被拒绝");
        assert!(state.add_to_playlist(&first, "b.mp3"));
        assert_eq!(state.playlists[&first].len(), 2);
        assert!(state.remove_from_playlist(&first, "a.mp3"));
        assert!(!state.remove_from_playlist(&first, "a.mp3"));
        assert_eq!(state.playlists[&first], vec!["b.mp3".to_string()]);
        let second = state.create_playlist();
        assert_eq!(second, "歌单 2");
        assert!(state.remove_playlist(&second));
        assert!(!state.remove_playlist(&second));
        assert!(!state.add_to_playlist("不存在", "x"));
    }

    #[test]
    fn playlists_round_trip_and_reject_bad_entries() {
        let root = temp_root("playlists");
        let mut state = State::default();
        let name = state.create_playlist();
        state.add_to_playlist(&name, "x/y.mp3");
        state.fx.bass_db = 6.0;
        state.fx.clarity_db = 3.0;
        state.fx.width = 1.5;
        state.fx.dynamics = 0.4;
        state.fx.reverb = 0.3;
        state.save(&root).expect("save");
        let loaded = State::load(&root);
        assert_eq!(loaded.playlists[&name], vec!["x/y.mp3".to_string()]);
        assert_eq!(loaded.fx.bass_db, 6.0);
        assert_eq!(loaded.fx.clarity_db, 3.0);
        assert_eq!(loaded.fx.width, 1.5);
        assert_eq!(loaded.fx.dynamics, 0.4);
        assert_eq!(loaded.fx.reverb, 0.3);

        let path = State::path(&root);
        fs::write(&path, r#"{"playlists":{"ok":["a"],"bad":"x"},"fx_width":9,"fx_bass":-3}"#).unwrap();
        let loaded = State::load(&root);
        assert!(loaded.playlists.contains_key("ok"));
        assert!(!loaded.playlists.contains_key("bad"));
        assert_eq!(loaded.fx.width, 2.0, "越界宽度被钳住");
        assert_eq!(loaded.fx.bass_db, 0.0, "负低音被钳到 0");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn play_mode_cycles_through_all() {
        let mut mode = PlayMode::Sequential;
        for _ in 0..4 {
            mode = mode.next();
        }
        assert_eq!(mode, PlayMode::Sequential);
        assert_eq!(PlayMode::from_index(99), PlayMode::Shuffle);
    }
}
