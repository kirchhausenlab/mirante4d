use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

pub const LUT_ENTRIES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Colormap {
    Tint,
    Grayscale,
    Viridis,
    Magma,
    Turbo,
}

impl Colormap {
    pub const ALL: [Colormap; 5] = [
        Colormap::Tint,
        Colormap::Grayscale,
        Colormap::Viridis,
        Colormap::Magma,
        Colormap::Turbo,
    ];

    pub const GRADIENT_MAPS: [Colormap; 4] = [
        Colormap::Grayscale,
        Colormap::Viridis,
        Colormap::Magma,
        Colormap::Turbo,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Tint => "Tint",
            Self::Grayscale => "Grayscale",
            Self::Viridis => "Viridis",
            Self::Magma => "Magma",
            Self::Turbo => "Turbo",
        }
    }

    pub fn index(self) -> u32 {
        match self {
            Self::Tint => 0,
            Self::Grayscale => 1,
            Self::Viridis => 2,
            Self::Magma => 3,
            Self::Turbo => 4,
        }
    }
}

pub fn default_channel_color(index: usize) -> [f32; 3] {
    const PALETTE: [[f32; 3]; 12] = [
        [0.0, 1.0, 0.25],
        [1.0, 0.15, 0.85],
        [0.0, 0.9, 1.0],
        [1.0, 0.9, 0.1],
        [1.0, 0.25, 0.2],
        [0.35, 0.55, 1.0],
        [1.0, 0.55, 0.0],
        [0.7, 0.35, 1.0],
        [0.45, 1.0, 0.65],
        [1.0, 0.6, 0.75],
        [0.7, 0.95, 0.2],
        [1.0, 1.0, 1.0],
    ];
    PALETTE[index % PALETTE.len()]
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if !c.is_finite() {
        return 0.0;
    }
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn linear_to_srgb(c: f32) -> f32 {
    if !c.is_finite() {
        return 0.0;
    }
    let clamped = c.clamp(0.0, 1.0);
    if clamped <= 0.003_130_8 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    }
}

const VIRIDIS_STOPS: [(f32, [f32; 3]); 5] = [
    (0.0, [0.267, 0.005, 0.329]),
    (0.25, [0.230, 0.322, 0.546]),
    (0.5, [0.128, 0.567, 0.551]),
    (0.75, [0.369, 0.789, 0.383]),
    (1.0, [0.993, 0.906, 0.144]),
];

const MAGMA_STOPS: [(f32, [f32; 3]); 5] = [
    (0.0, [0.001, 0.000, 0.014]),
    (0.25, [0.317, 0.071, 0.485]),
    (0.5, [0.716, 0.215, 0.475]),
    (0.75, [0.987, 0.535, 0.382]),
    (1.0, [0.987, 0.991, 0.750]),
];

const TURBO_STOPS: [(f32, [f32; 3]); 5] = [
    (0.0, [0.190, 0.072, 0.232]),
    (0.25, [0.158, 0.533, 0.961]),
    (0.5, [0.275, 0.892, 0.486]),
    (0.75, [0.965, 0.730, 0.145]),
    (1.0, [0.479, 0.016, 0.011]),
];

fn lerp_stops_srgb(stops: &[(f32, [f32; 3])], t: f32) -> [f32; 3] {
    let clamped = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    for pair in stops.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if clamped <= t1 {
            let f = if (t1 - t0).abs() > 1e-6 {
                (clamped - t0) / (t1 - t0)
            } else {
                0.0
            };
            return [
                c0[0] + (c1[0] - c0[0]) * f,
                c0[1] + (c1[1] - c0[1]) * f,
                c0[2] + (c1[2] - c0[2]) * f,
            ];
        }
    }
    stops[stops.len() - 1].1
}

fn lerp_stops(stops: &[(f32, [f32; 3])], t: f32) -> [f32; 3] {
    let srgb = lerp_stops_srgb(stops, t);
    [
        srgb_to_linear(srgb[0]),
        srgb_to_linear(srgb[1]),
        srgb_to_linear(srgb[2]),
    ]
}

pub fn sample_colormap_srgb(cmap: Colormap, t: f32) -> [f32; 3] {
    let clamped = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    match cmap {
        Colormap::Tint | Colormap::Grayscale => [clamped, clamped, clamped],
        Colormap::Viridis => lerp_stops_srgb(&VIRIDIS_STOPS, clamped),
        Colormap::Magma => lerp_stops_srgb(&MAGMA_STOPS, clamped),
        Colormap::Turbo => lerp_stops_srgb(&TURBO_STOPS, clamped),
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct LutColor {
    pub rgba: [f32; 4],
}

pub fn build_builtin_lut_table() -> Vec<LutColor> {
    let mut table = Vec::with_capacity(Colormap::ALL.len() * LUT_ENTRIES);
    for cmap in Colormap::ALL {
        for i in 0..LUT_ENTRIES {
            let t = i as f32 / (LUT_ENTRIES - 1) as f32;
            let rgb = match cmap {
                Colormap::Tint | Colormap::Grayscale => [t, t, t],
                Colormap::Viridis => lerp_stops(&VIRIDIS_STOPS, t),
                Colormap::Magma => lerp_stops(&MAGMA_STOPS, t),
                Colormap::Turbo => lerp_stops(&TURBO_STOPS, t),
            };
            table.push(LutColor {
                rgba: [rgb[0], rgb[1], rgb[2], 1.0],
            });
        }
    }
    table
}
