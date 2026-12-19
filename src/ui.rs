//! 界面绘制与命中测试：播放器面板（歌单 / 收藏 / 歌词 / 设置）、灵动岛、搜索框、均衡器。

use crate::library::LyricLine;
use crate::theme::{Palette, with_alpha};

pub const TABS: [&str; 6] = ["曲库", "收藏", "歌单", "封面", "歌词", "设置"];
/// 设置页一共多少项（放不下时滚动）：
/// 主题 / 音量 / 预设 / 模式 / 音效开关 / 低音 / 清晰度 / 环绕 / 动态 / 混响 / 限幅 / 灵动岛
/// / 3D 歌词 / 歌词大小 / 歌词距离 / 光晕 / 彩虹 / 翻译 / 抖动 / 分布角 / 不落地 / 走近推开 / 封面墙列数。
pub const SETTING_ROWS: usize = 22;
/// 设置页每行的高度（像素）。
pub const SETTING_ROW_HEIGHT: f32 = 11.0;
pub const ROW_HEIGHT: f32 = 14.0;
pub use crate::effects::MAX_BAND_DB as EQ_LIMIT;

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub card: [f32; 4],
    pub cover: [f32; 4],
    pub title_pos: [f32; 2],
    pub artist_pos: [f32; 2],
    pub mode: [f32; 4],
    pub close: [f32; 4],
    pub search: [f32; 4],
    pub progress: [f32; 4],
    pub time_left: [f32; 2],
    pub time_right: [f32; 2],
    pub prev: [f32; 4],
    pub play: [f32; 4],
    pub next: [f32; 4],
    pub tabs: [[f32; 4]; 6],
    pub body: [f32; 4],
    pub rows: usize,
    /// 设置页的八行。
    pub settings_rows: [[f32; 4]; SETTING_ROWS],
    /// 设置页底部的 10 段均衡器柱子区域。
    pub eq_bars: [f32; 4],
}

/// 按 GUI 尺寸算一次布局，绘制和点击都用它，保证一致。
pub fn layout(size: [f32; 2]) -> Layout {
    let [sw, sh] = size;
    let width = (sw - 40.0).clamp(280.0, 460.0).min((sw - 8.0).max(120.0));
    let height = (sh - 40.0).clamp(180.0, 300.0).min((sh - 8.0).max(120.0));
    let x = (sw - width) * 0.5;
    let y = (sh - height) * 0.5;
    let card = [x, y, width, height];

    let pad = 12.0;
    let inner_x = x + pad;
    let inner_w = width - pad * 2.0;

    // 顶部：封面 + 标题 + 模式按钮 + 关闭。
    let cover_side = if height >= 240.0 { 40.0 } else { 28.0 };
    let cover = [inner_x, y + 10.0, cover_side, cover_side];
    let mode_w = 58.0;
    let mode = [x + width - pad - mode_w - 14.0, y + 10.0, mode_w, 12.0];
    let close = [x + width - 18.0, y + 8.0, 12.0, 12.0];

    let text_x = inner_x + cover_side + 8.0;
    let search_y = y + 10.0 + cover_side + 4.0;
    let search = [inner_x, search_y, inner_w, 12.0];

    let progress = [inner_x, search_y + 22.0, inner_w, 5.0];
    let buttons_y = progress[1] + 26.0;
    let button_w = 34.0;
    let button_h = 16.0;
    let center = x + width * 0.5;

    let prev = [center - button_w * 1.5 - 6.0, buttons_y, button_w, button_h];
    let play = [center - button_w * 0.5, buttons_y, button_w, button_h];
    let next = [center + button_w * 0.5 + 6.0, buttons_y, button_w, button_h];

    let tabs_y = buttons_y + button_h + 8.0;
    let tab_w = inner_w / 6.0;
    let tabs = [
        [inner_x, tabs_y, tab_w, 12.0],
        [inner_x + tab_w, tabs_y, tab_w, 12.0],
        [inner_x + tab_w * 2.0, tabs_y, tab_w, 12.0],
        [inner_x + tab_w * 3.0, tabs_y, tab_w, 12.0],
        [inner_x + tab_w * 4.0, tabs_y, tab_w, 12.0],
        [inner_x + tab_w * 5.0, tabs_y, tab_w, 12.0],
    ];

    let body_y = tabs_y + 16.0;
    let body = [
        inner_x,
        body_y,
        inner_w,
        (y + height - pad - body_y).max(0.0),
    ];
    let rows = (body[3] / ROW_HEIGHT).floor().max(0.0) as usize;

    // 设置页：上面是滚动列表，下面留 22% 给均衡器柱子。
    let settings_h = (body[3] * 0.78).clamp(0.0, 120.0).min(body[3]);
    let mut settings_rows = [[0.0; 4]; SETTING_ROWS];
    for (index, rect) in settings_rows.iter_mut().enumerate() {
        *rect = [
            body[0],
            body[1] + SETTING_ROW_HEIGHT * index as f32,
            body[2],
            SETTING_ROW_HEIGHT - 1.0,
        ];
    }
    let bars_y = body[1] + settings_h + 4.0;
    let eq_bars = [
        body[0],
        bars_y,
        body[2],
        (body[1] + body[3] - bars_y).max(0.0),
    ];

    Layout {
        card,
        cover,
        title_pos: [text_x, y + 14.0],
        artist_pos: [text_x, y + 30.0],
        mode,
        close,
        search,
        progress,
        time_left: [inner_x, progress[1] + 10.0],
        time_right: [inner_x + inner_w - 30.0, progress[1] + 10.0],
        prev,
        play,
        next,
        tabs,
        body,
        rows,
        settings_rows,
        eq_bars,
    }
}

pub fn contains(rect: [f32; 4], point: [f32; 2]) -> bool {
    point[0] >= rect[0]
        && point[0] <= rect[0] + rect[2]
        && point[1] >= rect[1]
        && point[1] <= rect[1] + rect[3]
}

/// 点击均衡器柱子时命中的 (段序号, 目标增益 dB)。
pub fn eq_band_at(l: &Layout, point: [f32; 2]) -> Option<(usize, f32)> {
    if !contains(l.eq_bars, point) || l.eq_bars[2] <= 0.0 || l.eq_bars[3] <= 0.0 {
        return None;
    }
    let band_w = l.eq_bars[2] / 10.0;
    let index = ((point[0] - l.eq_bars[0]) / band_w).floor();
    if !(0.0..10.0).contains(&index) {
        return None;
    }
    let ratio = ((point[1] - l.eq_bars[1]) / l.eq_bars[3]).clamp(0.0, 1.0);
    // 顶部 +12 dB，底部 -12 dB。
    let gain = EQ_LIMIT - ratio * EQ_LIMIT * 2.0;
    Some((index as usize, (gain * 2.0).round() / 2.0))
}

fn text_width(text: &str, scale: f32) -> f32 {
    // 近似原版字体宽度（空格 4px，其余 6px），只用于居中/右对齐。
    let units: f32 = text
        .chars()
        .map(|c| {
            if c == ' ' || c.is_ascii_punctuation() {
                4.0
            } else {
                6.0
            }
        })
        .sum();
    units * scale
}

fn truncate(text: &str, max_width: f32, scale: f32) -> String {
    if text_width(text, scale) <= max_width {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        if text_width(&format!("{out}{ch}…"), scale) > max_width {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

pub fn format_time(ms: u64) -> String {
    let total = ms / 1000;
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// 可以绘制的最小接口，测试里用录制器实现。
pub trait Painter {
    fn fill(&mut self, rect: [f32; 4], argb: u32);
    fn fill_gradient(&mut self, rect: [f32; 4], top: u32, bottom: u32);
    fn text(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool);
    fn text_scaled(&mut self, text: &str, at: [f32; 2], argb: u32, shadow: bool, scale: f32);
    /// 画一张精灵/动态纹理；失败时返回 false，由调用方退化处理。
    fn sprite(&mut self, name: &str, src: [f32; 4], dst: [f32; 4], tint: Option<u32>) -> bool;
}

pub struct View<'a> {
    pub palette: Palette,
    pub title: &'a str,
    pub artist: &'a str,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub paused: bool,
    pub tab: usize,
    pub scroll: usize,
    /// 当前页签要显示的行（已经算好动作，点击时直接照抄）。
    pub rows: &'a [RowSpec],
    /// 打开中的歌单名（歌单页里进入某个歌单时）。
    pub playlist_title: Option<&'a str>,
    pub lyrics: &'a [LyricLine],
    pub island: Option<[f32; 2]>,
    pub error: Option<&'a str>,
    /// 搜索框里的文字。
    pub query: &'a str,
    /// 搜索框是否正在输入。
    pub searching: bool,
    /// 播放模式名（已翻译）。
    pub mode_name: &'a str,
    /// 当前音效预设名（已翻译）。
    pub eq: [f32; 10],
    /// 封面纹理是否已就绪（`gmp:cover`）。
    pub cover: bool,
    /// 封面墙的格子内容（按曲库顺序）。
    pub wall: &'a [WallTile],
    /// 封面墙列数（2..=4）。
    pub wall_columns: usize,
    /// 封面墙滚过的行数。
    pub wall_scroll: usize,
    /// 3D 世界歌词是否打开（歌词页给一句提示）。
    pub lyrics3d: bool,
}

/// 封面墙的一格：歌名 + 封面纹理名 + 是否可画 + 是否正在放。
#[derive(Clone, Debug, PartialEq)]
pub struct WallTile {
    pub title: String,
    pub sprite: String,
    pub ready: bool,
    pub playing: bool,
    pub favorite: bool,
}

fn round_rect(p: &mut dyn Painter, rect: [f32; 4], argb: u32) {
    // 圆角用三段矩形近似：上下各内缩 2px，中间满宽。
    let [x, y, w, h] = rect;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let inset = 2.0_f32.min(w * 0.5);
    p.fill([x + inset, y, w - inset * 2.0, h], argb);
    if h >= 4.0 {
        p.fill([x, y + 2.0, w, h - 4.0], argb);
    }
}

/// 画封面：有纹理就贴图，没有就退化成渐变方块 + 首字。
fn draw_cover(p: &mut dyn Painter, rect: [f32; 4], view: &View<'_>) {
    if view.cover && p.sprite("gmp:cover", [0.0, 0.0, 1.0, 1.0], rect, None) {
        return;
    }
    let pal = view.palette;
    p.fill_gradient(rect, pal.accent_soft, pal.card);
    if let Some(ch) = view.title.chars().next() {
        let label = ch.to_uppercase().to_string();
        let w = text_width(&label, 1.4);
        p.text_scaled(
            &label,
            [
                rect[0] + (rect[2] - w) * 0.5,
                rect[1] + (rect[3] - 8.0 * 1.4) * 0.5,
            ],
            pal.text,
            true,
            1.4,
        );
    }
}

/// 屏幕正上方的灵动岛：封面 + 歌名 + 进度。
pub fn draw_island(p: &mut dyn Painter, view: &View<'_>) {
    let Some([sw, _]) = view.island else { return };
    let pal = view.palette;
    let label = if view.artist.is_empty() {
        view.title.to_string()
    } else {
        format!("{} · {}", view.title, view.artist)
    };
    let label = truncate(&label, 210.0, 1.0);
    let icon = if view.paused { "❚❚" } else { "♪" };
    let width = text_width(&label, 1.0) + 40.0;
    let x = ((sw - width) * 0.5).max(4.0);
    let rect = [x, 6.0, width, 18.0];
    round_rect(p, rect, pal.panel);
    p.fill([x + 2.0, 6.0, width - 4.0, 1.0], pal.panel_edge);
    let art = [x + 4.0, 8.0, 14.0, 14.0];
    if !view.cover || !p.sprite("gmp:cover", [0.0, 0.0, 1.0, 1.0], art, None) {
        p.fill(art, pal.card);
        p.text(icon, [x + 5.0, 11.0], pal.accent, false);
    }
    p.text(&label, [x + 22.0, 11.0], pal.text, false);
    let progress = if view.duration_ms > 0 {
        (view.position_ms as f32 / view.duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.fill(
        [x + 6.0, 21.0, width - 12.0, 1.0],
        with_alpha(pal.text, 0x33),
    );
    p.fill([x + 6.0, 21.0, (width - 12.0) * progress, 1.0], pal.accent);
}

/// 播放器主面板。
pub fn draw_panel(p: &mut dyn Painter, l: &Layout, view: &View<'_>) {
    let pal = view.palette;
    round_rect(p, l.card, pal.panel);
    p.fill_gradient(
        [l.card[0] + 1.0, l.card[1] + 1.0, l.card[2] - 2.0, 18.0],
        pal.accent_soft,
        0x00000000,
    );
    p.fill(
        [l.card[0] + 2.0, l.card[1], l.card[2] - 4.0, 1.0],
        pal.panel_edge,
    );

    draw_cover(p, l.cover, view);

    let title_width = l.card[2] - (l.title_pos[0] - l.card[0]) - 86.0;
    p.text_scaled(
        &truncate(view.title, title_width.max(40.0), 1.2),
        l.title_pos,
        pal.text,
        true,
        1.2,
    );
    let artist = if view.artist.is_empty() {
        "未知艺术家"
    } else {
        view.artist
    };
    p.text(
        &truncate(artist, title_width.max(40.0), 1.0),
        l.artist_pos,
        pal.text_dim,
        false,
    );

    // 播放模式按钮 + 关闭。
    round_rect(p, l.mode, pal.card);
    let mode_w = text_width(view.mode_name, 1.0);
    p.text(
        view.mode_name,
        [l.mode[0] + (l.mode[2] - mode_w) * 0.5, l.mode[1] + 2.0],
        pal.text_dim,
        false,
    );
    p.text("×", [l.close[0], l.close[1] - 1.0], pal.text_dim, true);

    // 搜索框。
    round_rect(p, l.search, pal.track);
    let search_text = if view.searching {
        if view.query.is_empty() {
            "输入关键字，回车确认".to_string()
        } else {
            format!("{}▎", view.query)
        }
    } else if view.query.is_empty() {
        "搜索：歌名 / 歌手 / 专辑".to_string()
    } else {
        format!("搜索：{}（Esc 清空）", view.query)
    };
    let search_color = if view.searching || !view.query.is_empty() {
        pal.text
    } else {
        pal.text_dim
    };
    p.text(
        &truncate(&search_text, l.search[2] - 8.0, 1.0),
        [l.search[0] + 4.0, l.search[1] + 2.0],
        search_color,
        false,
    );

    // 进度条。
    p.fill(l.progress, pal.track);
    let progress = if view.duration_ms > 0 {
        (view.position_ms as f32 / view.duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.fill(
        [
            l.progress[0],
            l.progress[1],
            l.progress[2] * progress,
            l.progress[3],
        ],
        pal.accent,
    );
    p.fill(
        [
            l.progress[0] + l.progress[2] * progress - 1.0,
            l.progress[1] - 1.0,
            2.0,
            l.progress[3] + 2.0,
        ],
        pal.text,
    );
    p.text(
        &format_time(view.position_ms),
        l.time_left,
        pal.text_dim,
        false,
    );
    let duration = if view.duration_ms > 0 {
        format_time(view.duration_ms)
    } else {
        "--:--".to_string()
    };
    let dx = l.progress[2] - text_width(&duration, 1.0);
    p.text(
        &duration,
        [l.progress[0] + dx, l.time_right[1]],
        pal.text_dim,
        false,
    );

    for (rect, label) in [
        (l.prev, "◀◀"),
        (l.play, if view.paused { "▶" } else { "❚❚" }),
        (l.next, "▶▶"),
    ] {
        round_rect(p, rect, pal.card);
        let w = text_width(label, 1.0);
        p.text(
            label,
            [
                rect[0] + (rect[2] - w) * 0.5,
                rect[1] + (rect[3] - 8.0) * 0.5,
            ],
            pal.text,
            false,
        );
    }

    for (index, rect) in l.tabs.iter().enumerate() {
        let active = index == view.tab;
        let color = if active { pal.text } else { pal.text_dim };
        let w = text_width(TABS[index], 1.0);
        p.text(
            TABS[index],
            [rect[0] + (rect[2] - w) * 0.5, rect[1]],
            color,
            false,
        );
        if active {
            p.fill(
                [rect[0] + rect[2] * 0.5 - 10.0, rect[1] + 10.0, 20.0, 1.0],
                pal.accent,
            );
        }
    }

    match view.tab {
        0 | 1 | 2 => draw_rows(p, l, view),
        3 => draw_wall(p, l, view),
        4 => draw_lyrics(p, l, view),
        _ => draw_settings(p, l, view),
    }
}

/// 一行要做什么：播放、进入歌单、新建歌单、把当前曲目加进歌单、只显示。
#[derive(Clone, Debug, PartialEq)]
pub enum RowAction {
    Start(usize),
    OpenPlaylist(String),
    ClosePlaylist,
    NewPlaylist,
    AddCurrent,
    /// 设置页的第 `id` 项（`dir` 由左右键决定）。
    Setting(usize),
    None,
}

/// 一行：显示什么 + 点击做什么。绘制和点击共用同一份，避免行号错位。
#[derive(Clone, Debug, PartialEq)]
pub struct RowSpec {
    /// 分组标题（相邻同组只画一次）；空串表示不画标题。
    pub group: String,
    pub label: String,
    pub action: RowAction,
    /// 正在播放/当前歌单，用强调色高亮。
    pub highlight: bool,
}

/// 按滚动位置和可见行数算出真正画出来的行（含标题行）。
pub fn visible_rows(rows: &[RowSpec], scroll: usize, max_rows: usize) -> Vec<(String, Option<usize>)> {
    let mut out = Vec::new();
    let mut last_group: Option<&str> = None;
    for (index, row) in rows.iter().enumerate().skip(scroll) {
        if out.len() >= max_rows {
            break;
        }
        if last_group != Some(row.group.as_str()) && !row.group.is_empty() {
            out.push((format!("— {}", row.group), None));
            if out.len() >= max_rows {
                break;
            }
        }
        last_group = Some(row.group.as_str());
        out.push((row.label.clone(), Some(index)));
    }
    out
}

/// 点击某一行时该执行什么（`row` 是画出来的行号，含标题行）。
pub fn action_at(rows: &[RowSpec], scroll: usize, max_rows: usize, drawn_row: usize) -> Option<RowAction> {
    let visible = visible_rows(rows, scroll, max_rows);
    let (_, index) = visible.get(drawn_row)?;
    let index = (*index)?;
    rows.get(index).map(|row| row.action.clone())
}

fn draw_rows(p: &mut dyn Painter, l: &Layout, view: &View<'_>) {
    let pal = view.palette;
    if view.rows.is_empty() {
        let hint = match view.tab {
            1 => "还没有收藏：在曲库里右键（或按 F）收藏当前曲目",
            2 => "还没有歌单：点上面的「＋ 新建歌单」",
            _ => "曲库为空：把音乐放进 gmp/music（支持 mp3 / flac / ogg / wav），或在 gmp/online.json 里写在线直链",
        };
        p.text(
            &truncate(hint, l.body[2], 1.0),
            [l.body[0], l.body[1] + 4.0],
            pal.text_dim,
            false,
        );
        return;
    }
    let visible = visible_rows(view.rows, view.scroll, l.rows.max(1));
    let mut y = l.body[1];
    for (label, index) in &visible {
        let Some(index) = index else {
            let header = truncate(label, l.body[2], 1.0);
            p.text(&header, [l.body[0], y], pal.text_dim, false);
            y += ROW_HEIGHT;
            continue;
        };
        let Some(row) = view.rows.get(*index) else {
            y += ROW_HEIGHT;
            continue;
        };
        if row.highlight {
            p.fill(
                [l.body[0] - 4.0, y - 2.0, l.body[2] + 8.0, ROW_HEIGHT - 2.0],
                pal.card_hover,
            );
        }
        let color = if row.highlight { pal.accent } else { pal.text };
        let prefix = if row.highlight { "♪ " } else { "" };
        let text = truncate(&format!("{prefix}{}", row.label), l.body[2] - 8.0, 1.0);
        p.text(&text, [l.body[0], y], color, false);
        y += ROW_HEIGHT;
    }
    if let Some(title) = view.playlist_title {
        let label = truncate(&format!("歌单：{title}"), l.body[2], 1.0);
        p.text(
            &label,
            [l.body[0], l.body[1] + l.body[3] - 9.0],
            with_alpha(pal.text_dim, 0xCC),
            false,
        );
    }
}

/// 封面墙：网格贴图 + 歌名，正在播放的一格描边。
fn draw_wall(p: &mut dyn Painter, l: &Layout, view: &View<'_>) {
    let pal = view.palette;
    if view.wall.is_empty() {
        p.text(
            "封面墙是空的：曲库里还没有歌",
            [l.body[0], l.body[1] + 4.0],
            pal.text_dim,
            false,
        );
        return;
    }
    let body = [l.body[0], l.body[1], l.body[2], l.body[3]];
    let cells = crate::wall::grid(body, view.wall_columns, view.wall.len(), view.wall_scroll);
    for cell in cells {
        let Some(tile) = view.wall.get(cell.index) else {
            continue;
        };
        let art = cell.art;
        let drew = tile.ready && p.sprite(&tile.sprite, [0.0, 0.0, 1.0, 1.0], art, None);
        if !drew {
            p.fill_gradient(art, pal.accent_soft, pal.card);
            if let Some(ch) = tile.title.chars().next() {
                let label = ch.to_uppercase().to_string();
                let w = text_width(&label, art[2].min(28.0) / 14.0);
                p.text_scaled(
                    &label,
                    [
                        art[0] + (art[2] - w) * 0.5,
                        art[1] + (art[3] - art[2].min(28.0) * 0.5) * 0.5,
                    ],
                    pal.text,
                    true,
                    art[2].min(28.0) / 14.0,
                );
            }
        }
        if tile.playing {
            p.fill([art[0] - 1.0, art[1] - 1.0, art[2] + 2.0, 1.0], pal.accent);
            p.fill(
                [art[0] - 1.0, art[1] + art[3], art[2] + 2.0, 1.0],
                pal.accent,
            );
        }
        let label = truncate(&tile.title, art[2], 1.0);
        let color = if tile.playing { pal.accent } else { pal.text_dim };
        p.text(&label, [art[0], art[1] + art[3] + 1.0], color, false);
        if tile.favorite {
            p.text("♥", [art[0] + art[2] - 6.0, art[1] + 1.0], pal.accent, false);
        }
    }
}

fn draw_lyrics(p: &mut dyn Painter, l: &Layout, view: &View<'_>) {
    let pal = view.palette;
    if view.lyrics3d && !view.lyrics.is_empty() {
        let hint = "3D 歌词已开：抬头看世界里的悬浮字（设置页可调大小/距离/光晕）";
        p.text_scaled(
            &truncate(hint, l.body[2], 0.8),
            [l.body[0], l.body[1] + l.body[3] - 9.0],
            with_alpha(pal.accent, 0x99),
            false,
            0.8,
        );
    }
    if view.lyrics.is_empty() {
        p.text(
            "没有歌词：给音频放一个同名 .lrc 文件",
            [l.body[0], l.body[1] + 4.0],
            pal.text_dim,
            false,
        );
        return;
    }
    let current = view
        .lyrics
        .iter()
        .rposition(|line| line.at_ms <= view.position_ms)
        .unwrap_or(0);
    let visible = (l.body[3] / ROW_HEIGHT).floor().max(1.0) as usize;
    let start = current.saturating_sub(visible / 2);
    let mut y = l.body[1];
    for (offset, line) in view.lyrics.iter().enumerate().skip(start).take(visible) {
        let active = offset == current;
        let color = if active {
            pal.text
        } else {
            with_alpha(pal.text_dim, 0xAA)
        };
        let text = truncate(&line.text, l.body[2], 1.0);
        let x = if active { l.body[0] } else { l.body[0] + 4.0 };
        p.text_scaled(&text, [x, y], color, active, 1.0);
        y += ROW_HEIGHT;
    }
}

/// 设置页当前能显示几行（均衡器柱子上方的那一块）。
pub fn setting_rows_visible(l: &Layout) -> usize {
    let top = l.settings_rows.first().map(|row| row[1]).unwrap_or(l.body[1]);
    let space = (l.eq_bars[1] - top).max(SETTING_ROW_HEIGHT);
    (space / SETTING_ROW_HEIGHT).floor().max(1.0) as usize
}

fn draw_settings(p: &mut dyn Painter, l: &Layout, view: &View<'_>) {
    let pal = view.palette;
    let rows_visible = setting_rows_visible(l);
    let visible = visible_rows(view.rows, view.scroll, rows_visible);
    let mut y = l.body[1];
    for (label, _) in visible {
        p.text(&truncate(&label, l.body[2], 1.0), [l.body[0], y + 1.0], pal.text, false);
        y += SETTING_ROW_HEIGHT;
    }
    if view.rows.len() > rows_visible && rows_visible > 0 {
        let hint = format!("{}/{}（滚轮翻页）", view.scroll.min(view.rows.len()), view.rows.len());
        let x = l.body[0] + l.body[2] - text_width(&hint, 0.85);
        p.text_scaled(
            &hint,
            [x, l.eq_bars[1] - 9.0],
            with_alpha(pal.text_dim, 0x99),
            false,
            0.85,
        );
    }

    // 均衡器柱子：0 dB 线在中间，按增益上下伸展。
    let bars = l.eq_bars;
    if bars[3] >= 16.0 {
        p.fill(
            [bars[0], bars[1] + bars[3] * 0.5, bars[2], 1.0],
            with_alpha(pal.text, 0x33),
        );
        let band_w = bars[2] / 10.0;
        for (index, gain) in view.eq.iter().enumerate() {
            let cx = bars[0] + band_w * index as f32 + band_w * 0.5;
            let half = bars[3] * 0.5 - 2.0;
            let height = (gain.abs() / EQ_LIMIT).clamp(0.0, 1.0) * half;
            let top = if *gain >= 0.0 {
                bars[1] + half - height
            } else {
                bars[1] + half
            };
            let color = if gain.abs() > 9.0 {
                pal.accent
            } else {
                pal.text_dim
            };
            p.fill(
                [cx - band_w * 0.3, top, band_w * 0.6, height.max(1.0)],
                color,
            );
        }
        p.text(
            "31",
            [bars[0], bars[1] + bars[3] - 8.0],
            with_alpha(pal.text_dim, 0x88),
            false,
        );
        p.text(
            "16k",
            [bars[0] + bars[2] - 14.0, bars[1] + bars[3] - 8.0],
            with_alpha(pal.text_dim, 0x88),
            false,
        );
    }

    if let Some(error) = view.error {
        let y = l.card[1] + l.card[3] - 12.0;
        p.text(
            &truncate(error, l.card[2] - 20.0, 1.0),
            [l.card[0] + 10.0, y],
            0xFFFF7A7A,
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_fits_small_and_large_screens() {
        for size in [[320.0, 240.0], [640.0, 360.0], [1920.0, 1080.0]] {
            let l = layout(size);
            assert!(l.card[0] >= 0.0 && l.card[1] >= 0.0);
            assert!(l.card[0] + l.card[2] <= size[0] + 0.01);
            assert!(l.card[1] + l.card[3] <= size[1] + 0.01);
            assert!(l.body[3] > 0.0, "body must leave room for rows at {size:?}");
            for rect in [
                l.cover, l.progress, l.prev, l.play, l.next, l.tabs[0], l.tabs[3], l.body, l.search,
            ] {
                assert!(rect[0] >= l.card[0] && rect[0] + rect[2] <= l.card[0] + l.card[2] + 0.01);
                assert!(rect[1] >= l.card[1] - 0.01);
            }
            assert!(l.prev[0] + l.prev[2] <= l.play[0]);
            assert!(l.play[0] + l.play[2] <= l.next[0]);
            assert!(l.tabs[3][0] + l.tabs[3][2] <= l.card[0] + l.card[2] + 0.01);
            assert!(l.search[1] + l.search[3] <= l.progress[1]);
        }
    }

    #[test]
    fn hit_testing_uses_drawn_rect() {
        assert!(contains([10.0, 10.0, 20.0, 8.0], [10.0, 10.0]));
        assert!(contains([10.0, 10.0, 20.0, 8.0], [30.0, 18.0]));
        assert!(!contains([10.0, 10.0, 20.0, 8.0], [31.0, 18.0]));
        assert!(!contains([10.0, 10.0, 20.0, 8.0], [20.0, 19.0]));
    }

    #[test]
    fn eq_bars_map_to_band_and_gain() {
        let l = layout([480.0, 400.0]);
        let bars = l.eq_bars;
        assert!(bars[3] > 0.0);
        let (band, gain) = eq_band_at(&l, [bars[0] + bars[2] * 0.05, bars[1] + 1.0]).expect("band");
        assert_eq!(band, 0);
        assert!(gain > 9.0, "顶部应接近 +12 dB，实测 {gain}");
        let (band, gain) =
            eq_band_at(&l, [bars[0] + bars[2] * 0.95, bars[1] + bars[3] - 1.0]).expect("band");
        assert_eq!(band, 9);
        assert!(gain < -9.0, "底部应接近 -12 dB，实测 {gain}");
        let (band, gain) =
            eq_band_at(&l, [bars[0] + bars[2] * 0.55, bars[1] + bars[3] * 0.5]).expect("band");
        assert_eq!(band, 5);
        assert!(gain.abs() < 1.5, "中线应接近 0 dB，实测 {gain}");
        assert!(eq_band_at(&l, [l.card[0], l.card[1]]).is_none());
    }

    #[test]
    fn clock_formatting() {
        assert_eq!(format_time(0), "00:00");
        assert_eq!(format_time(65_000), "01:05");
        assert_eq!(format_time(3_723_000), "62:03");
    }

    #[test]
    fn truncates_long_titles_with_ellipsis() {
        let text = truncate("一个非常非常长的歌名用来测试截断逻辑", 60.0, 1.0);
        assert!(text.ends_with('…'));
        assert!(text.len() < "一个非常非常长的歌名用来测试截断逻辑".len());
        assert_eq!(truncate("短", 60.0, 1.0), "短");
    }

    struct Recorder {
        texts: Vec<String>,
        sprites: Vec<String>,
    }

    impl Painter for Recorder {
        fn fill(&mut self, _: [f32; 4], _: u32) {}
        fn fill_gradient(&mut self, _: [f32; 4], _: u32, _: u32) {}
        fn text(&mut self, text: &str, _: [f32; 2], _: u32, _: bool) {
            self.texts.push(text.to_string());
        }
        fn text_scaled(&mut self, text: &str, _: [f32; 2], _: u32, _: bool, _: f32) {
            self.texts.push(text.to_string());
        }
        fn sprite(&mut self, name: &str, _: [f32; 4], _: [f32; 4], _: Option<u32>) -> bool {
            self.sprites.push(name.to_string());
            true
        }
    }

    fn sample_view<'a>(
        rows: &'a [RowSpec],
        lyrics: &'a [crate::library::LyricLine],
    ) -> View<'a> {
        View {
            palette: crate::theme::Theme::Rose.palette(),
            title: "测试曲目",
            artist: "测试歌手",
            position_ms: 30_000,
            duration_ms: 120_000,
            paused: false,
            tab: 0,
            scroll: 0,
            rows,
            playlist_title: None,
            lyrics,
            island: None,
            error: None,
            query: "",
            searching: false,
            mode_name: "列表循环",
            eq: [0.0; 10],
            cover: false,
            wall: &[],
            wall_columns: 3,
            wall_scroll: 0,
            lyrics3d: false,
        }
    }

    #[test]
    fn panel_draws_title_rows_and_tabs() {
        let rows = vec![
            RowSpec {
                group: "专辑".to_string(),
                label: "A - 第一首".to_string(),
                action: RowAction::Start(0),
                highlight: true,
            },
            RowSpec {
                group: String::new(),
                label: "A - 第二首".to_string(),
                action: RowAction::Start(1),
                highlight: false,
            },
        ];
        let lyrics = Vec::new();
        let settings_rows = vec![
            RowSpec {
                group: String::new(),
                label: "音效预设：摇滚".to_string(),
                action: RowAction::Setting(2),
                highlight: false,
            },
            RowSpec {
                group: String::new(),
                label: "混响：40%".to_string(),
                action: RowAction::Setting(9),
                highlight: false,
            },
        ];
        let mut view = sample_view(&rows, &lyrics);
        let mut recorder = Recorder {
            texts: Vec::new(),
            sprites: Vec::new(),
        };
        let l = layout([480.0, 360.0]);
        draw_panel(&mut recorder, &l, &view);
        assert!(recorder.texts.iter().any(|text| text.contains("测试曲目")));
        assert!(recorder.texts.iter().any(|text| text.contains("第一首")));
        for tab in TABS {
            assert!(
                recorder.texts.iter().any(|text| text == tab),
                "缺少页签 {tab}"
            );
        }

        view.tab = 4;
        draw_panel(&mut recorder, &l, &view);
        assert!(recorder.texts.iter().any(|text| text.contains("没有歌词")));

        view.tab = 5;
        view.rows = &settings_rows;
        draw_panel(&mut recorder, &l, &view);
        assert!(recorder.texts.iter().any(|text| text.contains("音效")));
        assert!(recorder.texts.iter().any(|text| text.contains("混响")));
    }

    #[test]
    fn search_box_shows_query_and_hint() {
        let rows = Vec::new();
        let lyrics = Vec::new();
        let mut view = sample_view(&rows, &lyrics);
        let mut recorder = Recorder {
            texts: Vec::new(),
            sprites: Vec::new(),
        };
        let l = layout([480.0, 360.0]);
        draw_panel(&mut recorder, &l, &view);
        assert!(recorder.texts.iter().any(|text| text.contains("搜索")));

        view.query = "晴天";
        view.searching = true;
        draw_panel(&mut recorder, &l, &view);
        assert!(recorder.texts.iter().any(|text| text.contains("晴天")));
    }

    #[test]
    fn empty_favorites_shows_hint() {
        let rows = Vec::new();
        let lyrics = Vec::new();
        let mut view = sample_view(&rows, &lyrics);
        view.tab = 1;
        let mut recorder = Recorder {
            texts: Vec::new(),
            sprites: Vec::new(),
        };
        draw_panel(&mut recorder, &layout([480.0, 360.0]), &view);
        assert!(recorder.texts.iter().any(|text| text.contains("收藏")));
    }

    #[test]
    fn island_draws_at_requested_anchor() {
        let rows = Vec::new();
        let lyrics = Vec::new();
        let mut view = sample_view(&rows, &lyrics);
        view.island = Some([40.0, 6.0]);
        let mut recorder = Recorder {
            texts: Vec::new(),
            sprites: Vec::new(),
        };
        draw_island(&mut recorder, &view);
        assert!(recorder.texts.iter().any(|text| text.contains("测试曲目")));
    }

    #[test]
    fn cover_uses_sprite_when_available() {
        let rows = Vec::new();
        let lyrics = Vec::new();
        let mut view = sample_view(&rows, &lyrics);
        view.cover = true;
        let mut recorder = Recorder {
            texts: Vec::new(),
            sprites: Vec::new(),
        };
        draw_panel(&mut recorder, &layout([480.0, 360.0]), &view);
        assert!(recorder.sprites.iter().any(|name| name == "gmp:cover"));
    }

    #[test]
    fn visible_rows_inserts_group_headers_once() {
        let rows = vec![
            RowSpec {
                group: "A".to_string(),
                label: "1".to_string(),
                action: RowAction::Start(0),
                highlight: false,
            },
            RowSpec {
                group: "A".to_string(),
                label: "2".to_string(),
                action: RowAction::Start(1),
                highlight: false,
            },
            RowSpec {
                group: "B".to_string(),
                label: "3".to_string(),
                action: RowAction::Start(2),
                highlight: false,
            },
        ];
        let visible = visible_rows(&rows, 0, 10);
        assert_eq!(visible.len(), 5, "两个标题 + 三行");
        assert_eq!(visible[0].1, None);
        assert_eq!(visible[2].1, Some(1));
        assert_eq!(action_at(&rows, 0, 10, 4), Some(RowAction::Start(2)));
        // 滚动后行号跟着变，点击不会错位。
        let scrolled = visible_rows(&rows, 2, 10);
        assert_eq!(scrolled[0].0, "— B");
        assert_eq!(action_at(&rows, 2, 10, 1), Some(RowAction::Start(2)));
        assert!(action_at(&rows, 0, 10, 0).is_none(), "标题行不可点");
    }

    #[test]
    fn playlist_rows_carry_their_actions() {
        let rows = vec![
            RowSpec {
                group: String::new(),
                label: "＋ 新建歌单".to_string(),
                action: RowAction::NewPlaylist,
                highlight: false,
            },
            RowSpec {
                group: String::new(),
                label: "歌单 1（2 首）".to_string(),
                action: RowAction::OpenPlaylist("歌单 1".to_string()),
                highlight: false,
            },
        ];
        assert_eq!(action_at(&rows, 0, 10, 1), Some(RowAction::OpenPlaylist("歌单 1".to_string())));
        assert_eq!(rows.len(), visible_rows(&rows, 0, 10).len());
    }
}
