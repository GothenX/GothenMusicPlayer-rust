//! 封面墙：曲库封面的网格布局 + 每格一张动态纹理的管理。
//!
//! 布局是纯函数（单测覆盖）；纹理句柄只是名字，真正上传在 `lib.rs` 的 tick 里做，
//! 因为宿主接口要 `&mut ClientHost`。

/// 最多给多少张封面各开一张动态纹理（再多显存和上传都吃不消）。
pub const MAX_WALL: usize = 32;

/// 封面墙的格子：曲目下标 + 屏幕矩形。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub index: usize,
    pub rect: [f32; 4],
    /// 封面方块区域（下面留一行字幕）。
    pub art: [f32; 4],
}

/// 按可用区域排格子：`columns` 列，正方形封面，下面挂一行歌名。
///
/// `scroll` 是滚过的行数，只返回落在 `body` 里的格子。
pub fn grid(body: [f32; 4], columns: usize, count: usize, scroll: usize) -> Vec<Cell> {
    let columns = columns.clamp(1, 6);
    let [x, y, w, h] = body;
    if w <= 0.0 || h <= 0.0 || count == 0 {
        return Vec::new();
    }
    let gap = 6.0;
    let label_h = 10.0;
    // 单格最大 72px：面板再宽也别把封面摊成一整块。
    let cell_w = ((w - gap * (columns as f32 - 1.0)) / columns as f32).min(72.0);
    let cell_h = cell_w + label_h + gap;
    if cell_h <= gap {
        return Vec::new();
    }
    let rows_visible = ((h + gap) / cell_h).floor().max(1.0) as usize;
    let total_rows = count.div_ceil(columns);
    let scroll = scroll.min(total_rows.saturating_sub(1));

    let mut out = Vec::new();
    for row in 0..rows_visible {
        let logical = row + scroll;
        for column in 0..columns {
            let index = logical * columns + column;
            if index >= count {
                continue;
            }
            let cx = x + column as f32 * (cell_w + gap);
            let cy = y + row as f32 * cell_h;
            if cy + cell_h - gap > y + h + 0.5 {
                continue;
            }
            out.push(Cell {
                index,
                rect: [cx, cy, cell_w, cell_w + label_h],
                art: [cx, cy, cell_w, cell_w],
            });
        }
    }
    out
}

/// 屏幕点命中的格子。
pub fn cell_at(cells: &[Cell], point: [f32; 2]) -> Option<Cell> {
    cells.iter().copied().find(|cell| {
        point[0] >= cell.rect[0]
            && point[0] <= cell.rect[0] + cell.rect[2]
            && point[1] >= cell.rect[1]
            && point[1] <= cell.rect[1] + cell.rect[3]
    })
}

/// 每格封面的状态：纹理名 + 是否已上传 + 是否已经在解码。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot {
    /// 曲目稳定键，用来判断这张纹理是不是还属于同一首。
    pub key: String,
    /// 动态纹理名（`gmp:cover/3` 这种）。
    pub sprite: String,
    pub ready: bool,
    pub queued: bool,
}

/// 封面墙纹理池：下标 = 曲目下标，最多 [`MAX_WALL`] 张。
#[derive(Clone, Debug, Default)]
pub struct Store {
    pub slots: Vec<Slot>,
    /// 解好、等 tick 上传的像素。
    pub pending: Vec<(usize, u32, u32, Vec<u8>)>,
}

impl Store {
    /// 曲库变了：按新的曲目键重建槽位，返回需要释放的旧纹理名。
    pub fn sync(&mut self, keys: &[String]) -> Vec<String> {
        let want = keys.len().min(MAX_WALL);
        let mut release = Vec::new();
        let mut slots = Vec::with_capacity(want);
        for (index, key) in keys.iter().take(want).enumerate() {
            let existing = self
                .slots
                .iter()
                .find(|slot| slot.key == *key && slot.sprite == sprite_name(index));
            match existing {
                Some(slot) => slots.push(slot.clone()),
                None => {
                    // 同一个下标以前是别的歌：那张纹理要换内容。
                    slots.push(Slot {
                        key: key.clone(),
                        sprite: sprite_name(index),
                        ready: false,
                        queued: false,
                    });
                }
            }
        }
        // 超出 MAX_WALL 或换歌的旧纹理：名字会被复用，直接释放更稳。
        for slot in &self.slots {
            let still_used = slots
                .iter()
                .any(|keep| keep.key == slot.key && keep.sprite == slot.sprite && keep.ready);
            if slot.ready && !still_used {
                release.push(slot.sprite.clone());
            }
        }
        if self.slots != slots {
            self.pending.clear();
        }
        self.slots = slots;
        self.pending.retain(|(index, ..)| *index < self.slots.len());
        release
    }

    /// 第 `index` 首的纹理名。
    pub fn sprite(&self, index: usize) -> Option<&str> {
        self.slots.get(index).map(|slot| slot.sprite.as_str())
    }

    /// 这张纹理是否已经可以画。
    pub fn ready(&self, index: usize) -> bool {
        self.slots.get(index).map(|slot| slot.ready).unwrap_or(false)
    }

    /// 是否该为这首先排一次解码。
    pub fn should_decode(&self, index: usize) -> bool {
        match self.slots.get(index) {
            Some(slot) => !slot.ready && !slot.queued,
            None => false,
        }
    }

    /// 标记为"已在解码"。
    pub fn mark_queued(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            slot.queued = true;
        }
    }

    /// 解码线程把像素送回来。
    pub fn deliver(&mut self, index: usize, width: u32, height: u32, pixels: Vec<u8>) {
        if index < self.slots.len() {
            self.pending.push((index, width, height, pixels));
        }
    }

    /// 上传成功后标记就绪。
    pub fn mark_ready(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            slot.ready = true;
            slot.queued = false;
        }
    }

    /// 上传失败：留着下次再试（解码结果丢掉了，重新排队）。
    pub fn mark_failed(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index) {
            slot.queued = false;
            slot.ready = false;
        }
    }
}

/// 槽位对应的动态纹理名。
pub fn sprite_name(index: usize) -> String {
    format!("gmp:cover/{index}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: [f32; 4] = [10.0, 20.0, 300.0, 320.0];

    #[test]
    fn grid_fills_rows_and_columns() {
        let cells = grid(BODY, 3, 9, 0);
        assert_eq!(cells.len(), 9, "3 列 9 首应该全排进 3 行以内");
        let short = grid([10.0, 20.0, 300.0, 80.0], 3, 9, 0);
        assert!(short.len() < 9, "矮面板画不下 9 格");
        for cell in &short {
            assert!(cell.rect[1] + cell.rect[3] <= 100.5, "不能画出可见区域");
        }
        assert_eq!(cells[0].index, 0);
        assert_eq!(cells[2].index, 2);
        assert!((cells[3].rect[0] - BODY[0]).abs() < 0.01, "换行回到第一列");
        for cell in &cells {
            assert!(cell.rect[0] >= BODY[0] - 0.01);
            assert!(cell.rect[0] + cell.rect[2] <= BODY[0] + BODY[2] + 0.01);
        }
    }

    #[test]
    fn grid_scrolls_and_skips_missing_cells() {
        let all = grid(BODY, 3, 4, 0);
        assert_eq!(all.len(), 4);
        let scrolled = grid(BODY, 3, 30, 1);
        assert!(scrolled.iter().all(|cell| cell.index >= 3));
        let empty = grid(BODY, 3, 0, 0);
        assert!(empty.is_empty());
        let tiny = grid([0.0, 0.0, 1.0, 1.0], 3, 5, 0);
        assert!(tiny.is_empty(), "放不下就别画");
    }

    #[test]
    fn hit_testing_picks_the_cover_under_the_cursor() {
        let cells = grid(BODY, 2, 4, 0);
        let first = cells[0];
        let point = [
            first.rect[0] + first.rect[2] * 0.5,
            first.rect[1] + first.rect[3] * 0.5,
        ];
        assert_eq!(cell_at(&cells, point).map(|cell| cell.index), Some(0));
        assert!(cell_at(&cells, [BODY[0] + BODY[2] + 20.0, BODY[1]]).is_none());
    }

    #[test]
    fn store_reuses_slots_and_reports_releases() {
        let mut store = Store::default();
        let keys = vec!["a".to_string(), "b".to_string()];
        let release = store.sync(&keys);
        assert!(release.is_empty());
        assert!(store.should_decode(0));
        store.mark_queued(0);
        assert!(!store.should_decode(0));
        store.deliver(0, 4, 4, vec![0u8; 64]);
        assert_eq!(store.pending.len(), 1);
        store.mark_ready(0);
        assert!(store.ready(0));
        assert_eq!(store.sprite(0), Some("gmp:cover/0"));

        // 曲目换成另一批：旧槽位的纹理要释放。
        let release = store.sync(&["c".to_string()]);
        assert!(release.contains(&"gmp:cover/0".to_string()));
        assert!(!store.ready(0));
    }

    #[test]
    fn store_caps_cover_count() {
        let mut store = Store::default();
        let keys: Vec<String> = (0..100).map(|index| format!("k{index}")).collect();
        store.sync(&keys);
        assert_eq!(store.slots.len(), MAX_WALL);
    }

    #[test]
    fn failed_upload_can_be_retried() {
        let mut store = Store::default();
        store.sync(&["a".to_string()]);
        store.mark_queued(0);
        store.mark_failed(0);
        assert!(!store.ready(0));
        assert!(store.should_decode(0));
    }
}
