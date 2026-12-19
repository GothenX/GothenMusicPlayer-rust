//! 五套主题预设（对齐 GMP 0.3.0 的深黑 / 暖白 / 玫瑰 / 海洋 / 紫夜）。

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    DeepBlack,
    WarmWhite,
    Rose,
    Ocean,
    VioletNight,
}

impl Theme {
    pub const ALL: [Theme; 5] = [
        Theme::DeepBlack,
        Theme::WarmWhite,
        Theme::Rose,
        Theme::Ocean,
        Theme::VioletNight,
    ];

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index.min(Self::ALL.len() - 1)]
    }

    pub fn name(self) -> &'static str {
        match self {
            Theme::DeepBlack => "深黑",
            Theme::WarmWhite => "暖白",
            Theme::Rose => "玫瑰",
            Theme::Ocean => "海洋",
            Theme::VioletNight => "紫夜",
        }
    }

    pub fn palette(self) -> Palette {
        match self {
            Theme::DeepBlack => Palette {
                panel: 0xF01A1B1F,
                panel_edge: 0x40FFFFFF,
                card: 0xFF23252B,
                card_hover: 0xFF2C2F37,
                text: 0xFFF2F3F5,
                text_dim: 0xFF9AA0AA,
                accent: 0xFF7C8CFF,
                accent_soft: 0x407C8CFF,
                track: 0x33FFFFFF,
            },
            Theme::WarmWhite => Palette {
                panel: 0xF0F7F4EE,
                panel_edge: 0x30000000,
                card: 0xFFFFFFFF,
                card_hover: 0xFFF0EBE1,
                text: 0xFF2A2620,
                text_dim: 0xFF7A7268,
                accent: 0xFFD9822B,
                accent_soft: 0x33D9822B,
                track: 0x22000000,
            },
            Theme::Rose => Palette {
                panel: 0xF02A1620,
                panel_edge: 0x40FF9EC4,
                card: 0xFF3A1F2C,
                card_hover: 0xFF4A2838,
                text: 0xFFFFE9F1,
                text_dim: 0xFFC99BAE,
                accent: 0xFFFF5C8A,
                accent_soft: 0x40FF5C8A,
                track: 0x33FFFFFF,
            },
            Theme::Ocean => Palette {
                panel: 0xF00E222B,
                panel_edge: 0x4058C7E8,
                card: 0xFF12303C,
                card_hover: 0xFF17404F,
                text: 0xFFE6F7FF,
                text_dim: 0xFF8FB6C6,
                accent: 0xFF3FC8E4,
                accent_soft: 0x403FC8E4,
                track: 0x33FFFFFF,
            },
            Theme::VioletNight => Palette {
                panel: 0xF0181228,
                panel_edge: 0x40B18CFF,
                card: 0xFF241A3A,
                card_hover: 0xFF2F2249,
                text: 0xFFF1EBFF,
                text_dim: 0xFFA697C9,
                accent: 0xFFA97BFF,
                accent_soft: 0x40A97BFF,
                track: 0x33FFFFFF,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub panel: u32,
    pub panel_edge: u32,
    pub card: u32,
    pub card_hover: u32,
    pub text: u32,
    pub text_dim: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub track: u32,
}

/// 在 `argb` 上叠加一个乘性的 alpha（保持色相，用来做禁用/次级色）。
pub fn with_alpha(argb: u32, alpha: u8) -> u32 {
    (argb & 0x00FF_FFFF) | ((alpha as u32) << 24)
}
