use m4d_annotations::{IntensityStats, LineProfileSeries, RoiMeasurement, SegLabelMeasurement};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasureConfig {
    pub show_area: bool,
    pub show_volume: bool,
    pub show_perimeter: bool,
    pub show_surface_area: bool,
    pub show_aspect_ratio: bool,
    pub show_sphericity: bool,
    pub show_length: bool,
    pub show_angle: bool,
    pub show_count: bool,
    pub show_mean: bool,
    pub show_stddev: bool,
    pub show_min: bool,
    pub show_max: bool,
    pub show_median: bool,
    pub show_mode: bool,
    pub show_int_den: bool,
    pub show_raw_int_den: bool,
    pub show_centroid: bool,
    pub measure_all_channels: bool,
    pub decimal_places: u32,
}

impl Default for MeasureConfig {
    fn default() -> Self {
        Self {
            show_area: true,
            show_volume: true,
            show_perimeter: false,
            show_surface_area: true,
            show_aspect_ratio: false,
            show_sphericity: true,
            show_length: true,
            show_angle: false,
            show_count: true,
            show_mean: true,
            show_stddev: true,
            show_min: true,
            show_max: true,
            show_median: false,
            show_mode: false,
            show_int_den: true,
            show_raw_int_den: false,
            show_centroid: false,
            measure_all_channels: true,
            decimal_places: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeasureSourceRef {
    ActiveRoi,
    SavedRoi(u32),
    SegLabel { channel_id: u32, label_id: u16 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeasureRow {
    pub label: String,
    pub source: MeasureSourceRef,
    pub channel_name: String,
    pub channel_idx: u32,
    pub timepoint: u32,
    pub unit_symbol: String,
    pub area: Option<f64>,
    pub volume: Option<f64>,
    pub perimeter: Option<f64>,
    pub surface_area: Option<f64>,
    pub aspect_ratio: Option<f64>,
    pub sphericity: Option<f64>,
    pub length: Option<f64>,
    pub angle_deg: Option<f64>,
    pub count: u64,
    pub mean: f64,
    pub stddev: f64,
    pub min: f64,
    pub max: f64,
    pub median: f64,
    pub mode: f64,
    pub int_den: f64,
    pub raw_int_den: f64,
    pub centroid: Option<[f64; 3]>,
}

impl MeasureRow {
    #[allow(clippy::too_many_arguments)]
    pub fn from_roi_measurement(
        label: String,
        source: MeasureSourceRef,
        channel_name: String,
        channel_idx: u32,
        timepoint: u32,
        unit_symbol: String,
        centroid: Option<[f64; 3]>,
        m: &RoiMeasurement,
    ) -> Self {
        Self {
            label,
            source,
            channel_name,
            channel_idx,
            timepoint,
            unit_symbol,
            area: m.shape.area,
            volume: m.shape.volume,
            perimeter: m.shape.perimeter,
            surface_area: m.shape.surface_area,
            aspect_ratio: m.shape.aspect_ratio,
            sphericity: m.shape.sphericity,
            length: m.shape.length,
            angle_deg: m.shape.angle_deg,
            count: m.intensity.count,
            mean: m.intensity.mean,
            stddev: m.intensity.stddev,
            min: m.intensity.min,
            max: m.intensity.max,
            median: m.intensity.median,
            mode: m.intensity.mode,
            int_den: m.int_den,
            raw_int_den: m.raw_int_den,
            centroid,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_line_profile(
        label: String,
        source: MeasureSourceRef,
        channel_name: String,
        channel_idx: u32,
        timepoint: u32,
        unit_symbol: String,
        centroid: Option<[f64; 3]>,
        p: &LineProfileSeries,
    ) -> Self {
        Self {
            label,
            source,
            channel_name,
            channel_idx,
            timepoint,
            unit_symbol,
            area: None,
            volume: None,
            perimeter: None,
            surface_area: None,
            aspect_ratio: None,
            sphericity: None,
            length: Some(p.length),
            angle_deg: Some(p.angle_deg),
            count: p.stats.count,
            mean: p.stats.mean,
            stddev: p.stats.stddev,
            min: p.stats.min,
            max: p.stats.max,
            median: p.stats.median,
            mode: p.stats.mode,
            int_den: p.int_den,
            raw_int_den: p.raw_int_den,
            centroid,
        }
    }

    pub fn from_seg_measurement(
        label: String,
        seg_channel_id: u32,
        channel_name: String,
        unit_symbol: String,
        m: &SegLabelMeasurement,
    ) -> Self {
        Self {
            label,
            source: MeasureSourceRef::SegLabel {
                channel_id: seg_channel_id,
                label_id: m.label_id,
            },
            channel_name,
            channel_idx: m.channel,
            timepoint: m.t,
            unit_symbol,
            area: None,
            volume: Some(m.volume),
            perimeter: None,
            surface_area: Some(m.surface_area),
            aspect_ratio: None,
            sphericity: Some(m.sphericity),
            length: None,
            angle_deg: None,
            count: m.intensity.count,
            mean: m.intensity.mean,
            stddev: m.intensity.stddev,
            min: m.intensity.min,
            max: m.intensity.max,
            median: m.intensity.median,
            mode: m.intensity.mode,
            int_den: m.int_den,
            raw_int_den: m.raw_int_den,
            centroid: None,
        }
    }

    pub fn metric_value(&self, metric: PlotMetric) -> f64 {
        match metric {
            PlotMetric::Mean => self.mean,
            PlotMetric::IntDen => self.int_den,
            PlotMetric::RawIntDen => self.raw_int_den,
            PlotMetric::Volume => self.volume.or(self.area).unwrap_or(f64::NAN),
            PlotMetric::Max => self.max,
            PlotMetric::Median => self.median,
            PlotMetric::Min => self.min,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlotMetric {
    Mean,
    IntDen,
    RawIntDen,
    Volume,
    Max,
    Median,
    Min,
}

impl PlotMetric {
    pub const ALL: [PlotMetric; 7] = [
        Self::Mean,
        Self::IntDen,
        Self::RawIntDen,
        Self::Volume,
        Self::Max,
        Self::Median,
        Self::Min,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mean => "Mean",
            Self::IntDen => "IntDen",
            Self::RawIntDen => "RawIntDen",
            Self::Volume => "Volume",
            Self::Max => "Max",
            Self::Median => "Median",
            Self::Min => "Min",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MeasureResultsTable {
    pub rows: Vec<MeasureRow>,
    pub selected_row: Option<usize>,
    pub version: u64,
}

impl MeasureResultsTable {
    pub fn push_rows(&mut self, mut new_rows: Vec<MeasureRow>) {
        if new_rows.is_empty() {
            return;
        }
        self.rows.append(&mut new_rows);
        self.version = self.version.wrapping_add(1);
    }

    pub fn clear(&mut self) {
        if !self.rows.is_empty() || self.selected_row.is_some() {
            self.rows.clear();
            self.selected_row = None;
            self.version = self.version.wrapping_add(1);
        }
    }

    pub fn remove_row(&mut self, idx: usize) {
        if idx < self.rows.len() {
            self.rows.remove(idx);
            self.selected_row = self.selected_row.and_then(|s| {
                if s == idx {
                    None
                } else if s > idx {
                    Some(s - 1)
                } else {
                    Some(s)
                }
            });
            self.version = self.version.wrapping_add(1);
        }
    }

    pub fn summarize(&self) -> Vec<MeasureRow> {
        let valid_means: Vec<f64> = self
            .rows
            .iter()
            .map(|r| r.mean)
            .filter(|v| v.is_finite())
            .collect();
        let make_stats = |vals: &[f64]| -> IntensityStats {
            if vals.is_empty() {
                return IntensityStats::empty();
            }
            let n = vals.len() as f64;
            let mean = vals.iter().sum::<f64>() / n;
            let sd = if vals.len() <= 1 {
                0.0
            } else {
                (vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / (n - 1.0))
                    .max(0.0)
                    .sqrt()
            };
            let min = vals.iter().copied().fold(f64::INFINITY, f64::min);
            let max = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            IntensityStats {
                count: vals.len() as u64,
                mean,
                stddev: sd,
                min,
                max,
                median: f64::NAN,
                mode: f64::NAN,
            }
        };
        let mut out = Vec::new();
        let s = make_stats(&valid_means);
        if s.count > 0 {
            for (tag, val) in [
                ("Mean", s.mean),
                ("SD", s.stddev),
                ("Min", s.min),
                ("Max", s.max),
            ] {
                out.push(MeasureRow {
                    label: tag.to_string(),
                    source: MeasureSourceRef::ActiveRoi,
                    channel_name: "Summary".to_string(),
                    channel_idx: 0,
                    timepoint: 0,
                    unit_symbol: String::new(),
                    area: None,
                    volume: None,
                    perimeter: None,
                    surface_area: None,
                    aspect_ratio: None,
                    sphericity: None,
                    length: None,
                    angle_deg: None,
                    count: s.count,
                    mean: val,
                    stddev: f64::NAN,
                    min: f64::NAN,
                    max: f64::NAN,
                    median: f64::NAN,
                    mode: f64::NAN,
                    int_den: f64::NAN,
                    raw_int_den: f64::NAN,
                    centroid: None,
                });
            }
        }
        out
    }

    pub fn headers(cfg: &MeasureConfig) -> Vec<&'static str> {
        let mut headers = vec!["Label", "Channel", "T"];
        if cfg.show_area {
            headers.push("Area");
        }
        if cfg.show_volume {
            headers.push("Volume");
        }
        if cfg.show_perimeter {
            headers.push("Perimeter");
        }
        if cfg.show_surface_area {
            headers.push("SurfaceArea");
        }
        if cfg.show_aspect_ratio {
            headers.push("AR");
        }
        if cfg.show_sphericity {
            headers.push("Sphericity");
        }
        if cfg.show_length {
            headers.push("Length");
        }
        if cfg.show_angle {
            headers.push("Angle");
        }
        if cfg.show_count {
            headers.push("Count");
        }
        if cfg.show_mean {
            headers.push("Mean");
        }
        if cfg.show_stddev {
            headers.push("StdDev");
        }
        if cfg.show_min {
            headers.push("Min");
        }
        if cfg.show_max {
            headers.push("Max");
        }
        if cfg.show_median {
            headers.push("Median");
        }
        if cfg.show_mode {
            headers.push("Mode");
        }
        if cfg.show_int_den {
            headers.push("IntDen");
        }
        if cfg.show_raw_int_den {
            headers.push("RawIntDen");
        }
        if cfg.show_centroid {
            headers.push("CX");
            headers.push("CY");
            headers.push("CZ");
        }
        headers
    }

    pub fn format_row(r: &MeasureRow, cfg: &MeasureConfig) -> Vec<String> {
        let dp = cfg.decimal_places as usize;
        let fmt_f = |v: f64| {
            if v.is_finite() {
                format!("{v:.dp$}")
            } else {
                String::new()
            }
        };
        let fmt_opt = |v: Option<f64>| v.map(fmt_f).unwrap_or_default();
        let mut row = vec![
            r.label.clone(),
            r.channel_name.clone(),
            (r.timepoint + 1).to_string(),
        ];
        if cfg.show_area {
            row.push(fmt_opt(r.area));
        }
        if cfg.show_volume {
            row.push(fmt_opt(r.volume));
        }
        if cfg.show_perimeter {
            row.push(fmt_opt(r.perimeter));
        }
        if cfg.show_surface_area {
            row.push(fmt_opt(r.surface_area));
        }
        if cfg.show_aspect_ratio {
            row.push(fmt_opt(r.aspect_ratio));
        }
        if cfg.show_sphericity {
            row.push(fmt_opt(r.sphericity));
        }
        if cfg.show_length {
            row.push(fmt_opt(r.length));
        }
        if cfg.show_angle {
            row.push(fmt_opt(r.angle_deg));
        }
        if cfg.show_count {
            row.push(r.count.to_string());
        }
        if cfg.show_mean {
            row.push(fmt_f(r.mean));
        }
        if cfg.show_stddev {
            row.push(fmt_f(r.stddev));
        }
        if cfg.show_min {
            row.push(fmt_f(r.min));
        }
        if cfg.show_max {
            row.push(fmt_f(r.max));
        }
        if cfg.show_median {
            row.push(fmt_f(r.median));
        }
        if cfg.show_mode {
            row.push(fmt_f(r.mode));
        }
        if cfg.show_int_den {
            row.push(fmt_f(r.int_den));
        }
        if cfg.show_raw_int_den {
            row.push(fmt_f(r.raw_int_den));
        }
        if cfg.show_centroid {
            if let Some(c) = r.centroid {
                row.push(fmt_f(c[0]));
                row.push(fmt_f(c[1]));
                row.push(fmt_f(c[2]));
            } else {
                row.push(String::new());
                row.push(String::new());
                row.push(String::new());
            }
        }
        row
    }

    pub fn to_export_table(&self, cfg: &MeasureConfig) -> (Vec<&'static str>, Vec<Vec<String>>) {
        let headers = Self::headers(cfg);
        let rows = self.rows.iter().map(|r| Self::format_row(r, cfg)).collect();
        (headers, rows)
    }
}

#[derive(Debug, Clone)]
pub struct PlotChannelSeries {
    pub channel_idx: u32,
    pub name: String,
    pub color_srgb: [f32; 3],
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
}

#[derive(Debug, Clone)]
pub struct PlotData {
    pub title: String,
    pub x_label: String,
    pub is_time_series: bool,
    pub line_p0: Option<[f64; 3]>,
    pub line_p1: Option<[f64; 3]>,
    pub series: Vec<PlotChannelSeries>,
    pub timepoints: Vec<u32>,
}

impl PlotData {
    pub fn to_export_table(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let mut headers = vec![self.x_label.clone()];
        for s in &self.series {
            headers.push(s.name.clone());
        }
        let max_len = self.series.iter().map(|s| s.xs.len()).max().unwrap_or(0);
        let mut rows = Vec::with_capacity(max_len);
        for i in 0..max_len {
            let x = self
                .series
                .iter()
                .find_map(|s| s.xs.get(i).copied())
                .unwrap_or(f64::NAN);
            let mut row = vec![if x.is_finite() {
                format!("{x:.4}")
            } else {
                String::new()
            }];
            for s in &self.series {
                let y = s.ys.get(i).copied().unwrap_or(f64::NAN);
                row.push(if y.is_finite() {
                    format!("{y:.4}")
                } else {
                    String::new()
                });
            }
            rows.push(row);
        }
        (headers, rows)
    }
}
