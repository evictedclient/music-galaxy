use serde::{Deserialize, Serialize};

/// Four hand-tuned observatory palettes. UI colors are sRGB; the renderer
/// linearises the accents before uploading them to the GPU.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PaletteId {
    Observatory,
    Aurora,
    Ember,
    Celadon,
}

impl Default for PaletteId {
    fn default() -> Self {
        Self::Observatory
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PaletteSpec {
    pub id: PaletteId,
    pub name: &'static str,
    pub blurb: &'static str,
    pub accent: [u8; 3],
    pub accent_hi: [u8; 3],
    pub ion: [u8; 3],
    pub violet: [u8; 3],
    pub rose: [u8; 3],
    pub bg_deep: [u8; 3],
    pub bg_panel: [u8; 3],
    pub bg_raised: [u8; 3],
    pub ink: [u8; 3],
    pub ink_soft: [u8; 3],
    pub muted: [u8; 3],
    pub line: [u8; 3],
    pub space_tint: [u8; 3],
}

pub const PALETTES: [PaletteSpec; 4] = [
    PaletteSpec {
        id: PaletteId::Observatory,
        name: "Observatory",
        blurb: "Ink-blue night, brass instruments, ion-teal nebulae.",
        accent: [244, 198, 108],
        accent_hi: [255, 226, 164],
        ion: [100, 228, 214],
        violet: [177, 140, 255],
        rose: [255, 127, 166],
        bg_deep: [5, 7, 15],
        bg_panel: [12, 17, 33],
        bg_raised: [21, 28, 50],
        ink: [244, 240, 231],
        ink_soft: [214, 216, 226],
        muted: [143, 154, 181],
        line: [43, 53, 83],
        space_tint: [10, 14, 36],
    },
    PaletteSpec {
        id: PaletteId::Aurora,
        name: "Aurora",
        blurb: "Polar cyan, sea-glass green and northern violet.",
        accent: [152, 234, 255],
        accent_hi: [220, 248, 255],
        ion: [126, 240, 197],
        violet: [198, 168, 255],
        rose: [255, 153, 209],
        bg_deep: [4, 8, 18],
        bg_panel: [9, 18, 34],
        bg_raised: [16, 30, 52],
        ink: [238, 245, 246],
        ink_soft: [207, 224, 230],
        muted: [132, 156, 172],
        line: [35, 60, 82],
        space_tint: [7, 16, 42],
    },
    PaletteSpec {
        id: PaletteId::Ember,
        name: "Ember",
        blurb: "Warm charcoal, burnished amber and rose heat.",
        accent: [255, 181, 98],
        accent_hi: [255, 220, 172],
        ion: [255, 130, 102],
        violet: [226, 150, 255],
        rose: [255, 177, 150],
        bg_deep: [11, 7, 9],
        bg_panel: [24, 15, 17],
        bg_raised: [39, 25, 27],
        ink: [248, 238, 225],
        ink_soft: [226, 210, 199],
        muted: [170, 146, 139],
        line: [78, 51, 46],
        space_tint: [30, 11, 20],
    },
    PaletteSpec {
        id: PaletteId::Celadon,
        name: "Celadon",
        blurb: "Deep forest glass, pale jade and quiet mist.",
        accent: [205, 231, 146],
        accent_hi: [236, 246, 200],
        ion: [116, 218, 194],
        violet: [176, 199, 255],
        rose: [255, 180, 160],
        bg_deep: [5, 11, 10],
        bg_panel: [12, 24, 22],
        bg_raised: [20, 38, 34],
        ink: [239, 243, 229],
        ink_soft: [211, 224, 213],
        muted: [139, 163, 150],
        line: [45, 72, 64],
        space_tint: [8, 26, 25],
    },
];

pub fn palette_ids() -> [PaletteId; 4] {
    [
        PaletteId::Observatory,
        PaletteId::Aurora,
        PaletteId::Ember,
        PaletteId::Celadon,
    ]
}

pub fn palette(id: PaletteId) -> &'static PaletteSpec {
    PALETTES
        .iter()
        .find(|p| p.id == id)
        .unwrap_or(&PALETTES[0])
}

/// sRGB `[0, 255]` to linear `[0, 1]`.
pub fn srgb_to_linear(c: [u8; 3]) -> [f32; 3] {
    fn one(v: u8) -> f32 {
        let s = v as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    [one(c[0]), one(c[1]), one(c[2])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_have_distinct_identities() {
        let names: Vec<_> = PALETTES.iter().map(|p| p.name).collect();
        assert_eq!(names, ["Observatory", "Aurora", "Ember", "Celadon"]);
        for id in palette_ids() {
            assert_eq!(palette(id).id, id);
        }
    }
}
