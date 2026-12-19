//! 本地曲库：扫描 `<实例目录>/gmp/music`，两层目录分组；同名 `.lrc` 作为歌词。

use std::fs;
use std::path::{Path, PathBuf};

use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

const AUDIO_EXTENSIONS: [&str; 5] = ["mp3", "flac", "ogg", "oga", "wav"];

#[derive(Clone, Debug)]
pub struct Track {
    pub path: PathBuf,
    /// 相对曲库根目录的稳定键（`曲库/相对路径`，分隔符统一为 `/`），收藏与「上次播放」都存它。
    pub key: String,
    /// 在线直链曲目：非空表示还没下载，播放前要先抓下来存到 `path`。
    pub remote: Option<String>,
    /// 两层目录分组，例如 `"专辑/2024"`；根目录下为空串。
    pub group: String,
    pub title: String,
    pub artist: String,
}

impl Track {
    /// 搜索/过滤是否命中（歌名、歌手、分组，忽略大小写）。
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        self.title.to_lowercase().contains(&query)
            || self.artist.to_lowercase().contains(&query)
            || self.group.to_lowercase().contains(&query)
    }

    pub fn label(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} - {}", self.artist, self.title)
        }
    }
}

/// 曲库根目录：`<实例目录>/gmp/music`，与 Java 版 GMP 的目录约定保持一致。
pub fn music_root(instance_dir: &Path) -> PathBuf {
    instance_dir.join("gmp").join("music")
}

pub fn scan(instance_dir: &Path) -> Vec<Track> {
    let root = music_root(instance_dir);
    let mut tracks = Vec::new();
    walk(&root, &root, 0, &mut tracks);
    tracks.sort_by(|a, b| a.group.cmp(&b.group).then(a.title.cmp(&b.title)));
    tracks
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<Track>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if depth < 2 {
                walk(root, &path, depth + 1, out);
            }
        } else if is_audio(&path) {
            out.push(read_track(root, &path));
        }
    }
}

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| AUDIO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn read_track(root: &Path, path: &Path) -> Track {
    let group = path
        .parent()
        .and_then(|parent| parent.strip_prefix(root).ok())
        .map(|rel| {
            rel.components()
                .map(|part| part.as_os_str().to_string_lossy().to_string())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default();

    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "未命名".to_string());

    // 先按文件名拆 `歌手 - 歌名`，再让内嵌标签覆盖。
    let (mut artist, mut title) = match stem.split_once(" - ") {
        Some((artist, title)) if !artist.trim().is_empty() && !title.trim().is_empty() => {
            (artist.trim().to_string(), title.trim().to_string())
        }
        _ => (String::new(), stem.clone()),
    };

    if let Some((tag_title, tag_artist)) = read_tags(path) {
        if let Some(tag_title) = tag_title {
            title = tag_title;
        }
        if let Some(tag_artist) = tag_artist {
            artist = tag_artist;
        }
    }

    let key = path
        .strip_prefix(root)
        .ok()
        .map(|rel| {
            rel.components()
                .map(|part| part.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_else(|| stem.clone());

    Track {
        path: path.to_path_buf(),
        key,
        remote: None,
        group,
        title,
        artist,
    }
}

fn read_tags(path: &Path) -> Option<(Option<String>, Option<String>)> {
    let file = fs::File::open(path).ok()?;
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
        .ok()?;
    let mut format = probed.format;
    let mut title = None;
    let mut artist = None;
    if let Some(metadata) = format.metadata().current() {
        for tag in metadata.tags() {
            let value = tag.value.to_string();
            let value = value.trim().to_string();
            if value.is_empty() {
                continue;
            }
            match tag.std_key {
                Some(symphonia::core::meta::StandardTagKey::TrackTitle) => title = Some(value),
                Some(symphonia::core::meta::StandardTagKey::Artist) => artist = Some(value),
                _ => {}
            }
        }
    }
    Some((title, artist))
}

#[derive(Clone, Debug)]
pub struct LyricLine {
    /// 起始时间，毫秒。
    pub at_ms: u64,
    pub text: String,
}

/// 在线曲目清单：`<实例>/gmp/online.json`。
///
/// ```json
/// [
///   {"title": "某首歌", "artist": "某歌手", "url": "https://example.com/a.mp3"},
///   "https://example.com/b.flac",
///   {"title": "网易云外链", "netease": 1234567}
/// ]
/// ```
///
/// 只接受 `http` / `https` 直链；下载后的文件缓存在 `gmp/cache/`，下次直接播本地缓存。
pub fn read_online(instance_dir: &Path) -> Vec<Track> {
    let root = music_root(instance_dir);
    let cache = instance_dir.join("gmp").join("cache");
    let Ok(text) = fs::read_to_string(instance_dir.join("gmp").join("online.json")) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mut tracks = Vec::new();
    for item in items {
        let (title, artist, url) = match item {
            serde_json::Value::String(url) => (String::new(), String::new(), url.clone()),
            serde_json::Value::Object(map) => {
                let title = map
                    .get("title")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let artist = map
                    .get("artist")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let url = if let Some(url) = map.get("url").and_then(serde_json::Value::as_str) {
                    url.to_string()
                } else if let Some(id) = map.get("netease").and_then(serde_json::Value::as_u64) {
                    // 网易云的外链地址；平台可能拒绝这种匿名请求，拒绝时界面会报错。
                    format!("https://music.163.com/song/media/outer/url?id={id}.mp3")
                } else {
                    continue;
                };
                (title, artist, url)
            }
            _ => continue,
        };
        let Some(url) = normalize_url(&url) else {
            continue;
        };
        let file_name = cache_file_name(&url);
        let path = cache.join(&file_name);
        let label = if title.is_empty() {
            file_name.clone()
        } else if artist.is_empty() {
            title.clone()
        } else {
            format!("{artist} - {title}")
        };
        tracks.push(Track {
            path,
            key: format!("online:{url}"),
            remote: Some(url),
            group: "在线".to_string(),
            title: if title.is_empty() { label } else { title },
            artist,
        });
    }
    let _ = root;
    tracks
}

/// 只放行 http/https 绝对地址。
fn normalize_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
        && trimmed.len() > 8
        && !trimmed.contains(' ')
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// 用 URL 的哈希 + 原扩展名当缓存文件名（不含路径分隔符，杜绝目录穿越）。
pub fn cache_file_name(url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // 去掉查询串和片段，只按路径里的扩展名判断。
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or("");
    let extension = path
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .filter(|extension| AUDIO_EXTENSIONS.contains(&extension.as_str()))
        .unwrap_or_else(|| "mp3".to_string());
    format!("{hash:016x}.{extension}")
}

/// 读取同名 `.lrc`；没有就返回空表。
pub fn load_lyrics(audio: &Path) -> Vec<LyricLine> {
    let lrc = audio.with_extension("lrc");
    let Ok(text) = fs::read_to_string(&lrc) else {
        return Vec::new();
    };
    parse_lrc(&text)
}

pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let mut rest = raw;
        let mut stamps = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let inside = &stripped[..end];
            match parse_stamp(inside) {
                Some(ms) => {
                    stamps.push(ms);
                    rest = &stripped[end + 1..];
                }
                None => break,
            }
        }
        if stamps.is_empty() {
            continue;
        }
        let body = rest.trim().to_string();
        if body.is_empty() {
            continue;
        }
        for at_ms in stamps {
            lines.push(LyricLine {
                at_ms,
                text: body.clone(),
            });
        }
    }
    lines.sort_by_key(|line| line.at_ms);
    lines
}

fn parse_stamp(inside: &str) -> Option<u64> {
    let (minutes, rest) = inside.split_once(':')?;
    let minutes: u64 = minutes.trim().parse().ok()?;
    let (seconds, fraction) = match rest.split_once('.') {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => (rest, None),
    };
    let seconds: u64 = seconds.trim().parse().ok()?;
    let millis = match fraction {
        Some(fraction) => {
            let digits: String = fraction.chars().filter(|c| c.is_ascii_digit()).collect();
            let mut digits = digits;
            digits.truncate(3);
            while digits.len() < 3 {
                digits.push('0');
            }
            digits.parse().ok()?
        }
        None => 0,
    };
    Some(minutes * 60_000 + seconds * 1_000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_instance(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.subsec_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("gmp-lib-{tag}-{nanos}"));
        fs::create_dir_all(music_root(&root)).unwrap();
        root
    }

    #[test]
    fn scans_two_levels_and_keeps_stable_keys() {
        let root = temp_instance("scan");
        let music = music_root(&root);
        fs::create_dir_all(music.join("专辑A")).unwrap();
        fs::create_dir_all(music.join("专辑A").join("2024")).unwrap();
        fs::create_dir_all(music.join("a/b/c")).unwrap();
        fs::write(music.join("周杰伦 - 晴天.mp3"), b"not audio").unwrap();
        fs::write(music.join("专辑A").join("A - 歌.mp3"), b"x").unwrap();
        fs::write(music.join("专辑A").join("2024").join("B - 深.mp3"), b"x").unwrap();
        // 第三层不扫，非音频也不扫。
        fs::write(music.join("a/b/c").join("深.mp3"), b"x").unwrap();
        fs::write(music.join("readme.txt"), b"x").unwrap();

        let tracks = scan(&root);
        assert_eq!(tracks.len(), 3, "只扫两层目录里的音频");
        let keys: Vec<&str> = tracks.iter().map(|track| track.key.as_str()).collect();
        assert!(keys.contains(&"周杰伦 - 晴天.mp3"));
        assert!(keys.contains(&"专辑A/A - 歌.mp3"));
        assert!(keys.contains(&"专辑A/2024/B - 深.mp3"));

        let root_track = tracks
            .iter()
            .find(|track| track.key == "周杰伦 - 晴天.mp3")
            .unwrap();
        assert_eq!(root_track.group, "");
        assert_eq!(root_track.artist, "周杰伦");
        assert_eq!(root_track.title, "晴天");

        let deep = tracks
            .iter()
            .find(|track| track.key == "专辑A/2024/B - 深.mp3")
            .unwrap();
        assert_eq!(deep.group, "专辑A/2024");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_online_manifest_and_rejects_bad_urls() {
        let root = temp_instance("online");
        fs::create_dir_all(root.join("gmp")).unwrap();
        fs::write(
            root.join("gmp").join("online.json"),
            r#"[
                {"title":"直链歌","artist":"某人","url":"https://example.com/a.flac"},
                "http://example.com/b.mp3",
                {"title":"网易云","netease":42},
                {"title":"坏链接","url":"ftp://x/y.mp3"},
                {"title":"本地文件","url":"file:///etc/passwd"}
            ]"#,
        )
        .unwrap();
        let tracks = read_online(&root);
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0].title, "直链歌");
        assert_eq!(tracks[0].group, "在线");
        assert!(tracks[0].key.starts_with("online:https://example.com/a.flac"));
        assert!(tracks[0].path.to_string_lossy().ends_with(".flac"));
        assert!(tracks[1].title.contains("b.mp3") || !tracks[1].title.is_empty());
        assert!(tracks[2]
            .remote
            .as_deref()
            .unwrap()
            .starts_with("https://music.163.com/"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cache_file_names_are_safe_and_unique() {
        let first = cache_file_name("https://example.com/a.mp3");
        let second = cache_file_name("https://example.com/b.mp3");
        assert_ne!(first, second);
        assert!(!first.contains('/') && !first.contains('\\'));
        assert!(first.ends_with(".mp3"));
        assert!(cache_file_name("https://x/y.flac?token=1").ends_with(".flac"));
    }

    #[test]
    fn missing_music_folder_is_empty_not_fatal() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.subsec_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("gmp-lib-empty-{nanos}"));
        assert!(scan(&root).is_empty());
    }

    #[test]
    fn parses_multiple_timestamps_per_line() {
        let lines = parse_lrc("[00:01.50][00:10.000]hello\n[00:00.00]intro");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].at_ms, 0);
        assert_eq!(lines[1].at_ms, 1500);
        assert_eq!(lines[2].at_ms, 10_000);
        assert_eq!(lines[2].text, "hello");
    }

    #[test]
    fn search_matches_title_artist_and_group() {
        let track = Track {
            remote: None,
            path: PathBuf::from("x"),
            key: "a/b.mp3".to_string(),
            group: "专辑/2024".to_string(),
            title: "晴天".to_string(),
            artist: "周杰伦".to_string(),
        };
        assert!(track.matches(""));
        assert!(track.matches("晴"));
        assert!(track.matches("周杰伦"));
        assert!(track.matches("2024"));
        assert!(!track.matches("稻香"));
    }

    #[test]
    fn ignores_metadata_and_blank_lines() {
        let lines = parse_lrc("[ar:GMP]\n\n[00:02.5]  歌词  ");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].at_ms, 2500);
        assert_eq!(lines[0].text, "歌词");
    }
}
