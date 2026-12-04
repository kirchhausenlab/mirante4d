use m4d_render::Filtering;
use m4d_viewer::{BackgroundPreset, MemoryBudgets};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Dark,
    Light,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub theme: ThemeMode,
    pub window_width: f32,
    pub window_height: f32,
    pub sidebar_width: f32,
    pub recent_packages: Vec<PathBuf>,
    pub last_directory: Option<PathBuf>,
    pub budgets: MemoryBudgets,
    pub auto_memory: bool,
    pub default_filtering: Filtering,
    pub default_background: BackgroundPreset,
    pub show_hover_aid: bool,
    pub show_crosshairs: bool,
    #[serde(default = "default_true")]
    pub interactive_motion_scale: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            window_width: 1440.0,
            window_height: 900.0,
            sidebar_width: 320.0,
            recent_packages: Vec::new(),
            last_directory: None,
            budgets: MemoryBudgets::auto_detect(),
            auto_memory: true,
            default_filtering: Filtering::Trilinear,
            default_background: BackgroundPreset::Black,
            show_hover_aid: true,
            show_crosshairs: true,
            interactive_motion_scale: true,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("mirante4d").join("settings.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(bytes) = fs::read(&path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        if cfg.auto_memory {
            cfg.budgets = MemoryBudgets::auto_detect();
        }
        cfg
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            let _ = m4d_format::os::write_file_atomic(&path, &bytes, true);
        }
    }

    pub fn record_recent(&mut self, path: &Path) {
        let canonical = path.to_path_buf();
        self.recent_packages.retain(|p| p != &canonical);
        self.recent_packages.insert(0, canonical);
        self.recent_packages.truncate(12);
        if let Some(parent) = path.parent() {
            self.last_directory = Some(parent.to_path_buf());
        }
        self.save();
    }
}
