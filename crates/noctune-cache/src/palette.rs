//! Shared desktop and mobile color presets, in sRGB.
#[derive(Debug, Clone, Copy)]
pub struct AccentPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub primary_hex: u32,
    pub hover_hex: u32,
    pub secondary_hex: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct BgPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub outer_hex: u32,
    pub island_hex: u32,
    pub card_hex: u32,
    pub hover_hex: u32,
    pub input_hex: u32,
}

pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset {
        id: "amber",
        label: "Янтарь",
        primary_hex: 0xff6b2c,
        hover_hex: 0xff8552,
        secondary_hex: 0x38d9a9,
    },
    AccentPreset {
        id: "gold",
        label: "Золото",
        primary_hex: 0xffcc00,
        hover_hex: 0xffdb4d,
        secondary_hex: 0xd6bcfa,
    },
    AccentPreset {
        id: "spotify",
        label: "Изумруд",
        primary_hex: 0x1ed760,
        hover_hex: 0x3be477,
        secondary_hex: 0x5eead4,
    },
    AccentPreset {
        id: "amethyst",
        label: "Аметист",
        primary_hex: 0xa855f7,
        hover_hex: 0xc084fc,
        secondary_hex: 0xf472b6,
    },
    AccentPreset {
        id: "crimson",
        label: "Рубин",
        primary_hex: 0xff375f,
        hover_hex: 0xff5c7c,
        secondary_hex: 0xfb923c,
    },
    AccentPreset {
        id: "cyber",
        label: "Кибер",
        primary_hex: 0x00d4ff,
        hover_hex: 0x4be2ff,
        secondary_hex: 0x818cf8,
    },
    AccentPreset {
        id: "sunset",
        label: "Закат",
        primary_hex: 0xff7a00,
        hover_hex: 0xff9633,
        secondary_hex: 0xff375f,
    },
    AccentPreset {
        id: "mono",
        label: "Монохром",
        primary_hex: 0xf2f2f2,
        hover_hex: 0xffffff,
        secondary_hex: 0xa3a3a3,
    },
];

pub const BG_PRESETS: &[BgPreset] = &[
    BgPreset {
        id: "monolith",
        label: "Monolith OLED",
        outer_hex: 0x08080a,
        island_hex: 0x08080a,
        card_hex: 0x111114,
        hover_hex: 0x18181c,
        input_hex: 0x18181c,
    },
    BgPreset {
        id: "obsidian",
        label: "OLED Чёрный",
        outer_hex: 0x000000,
        island_hex: 0x121212,
        card_hex: 0x181818,
        hover_hex: 0x282828,
        input_hex: 0x242424,
    },
    BgPreset {
        id: "graphite",
        label: "Графит",
        outer_hex: 0x0b0c10,
        island_hex: 0x16181f,
        card_hex: 0x1e212b,
        hover_hex: 0x2c303e,
        input_hex: 0x262a36,
    },
    BgPreset {
        id: "midnight",
        label: "Полночь",
        outer_hex: 0x060914,
        island_hex: 0x0e1426,
        card_hex: 0x151d36,
        hover_hex: 0x202c4d,
        input_hex: 0x1b2542,
    },
    BgPreset {
        id: "plum",
        label: "Слива",
        outer_hex: 0x0b0612,
        island_hex: 0x160e21,
        card_hex: 0x201530,
        hover_hex: 0x2f2045,
        input_hex: 0x281b3b,
    },
    BgPreset {
        id: "forest",
        label: "Тёмный лес",
        outer_hex: 0x050c08,
        island_hex: 0x0d1812,
        card_hex: 0x14241b,
        hover_hex: 0x1f3629,
        input_hex: 0x1a2d22,
    },
];
