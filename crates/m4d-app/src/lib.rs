mod annotation_list;
mod app;
mod app_actions;
mod app_dialogs;
mod app_keyboard;
mod app_shell;
mod app_viewer;
mod channel_ui;
mod channels_bar;
mod close_modal;
mod config;
mod dialogs;
mod drop_zone;
mod focus_3d;
mod focus_ui;
mod icons;
mod import_channels_ui;
mod import_state;
mod import_ui;
pub mod intensity_window;
mod lod_readouts;
mod modals;
mod readouts_bar;
mod render_ui;
mod resource_ui;
mod seg_ui;
mod start_ui;
mod tab_lifecycle;
mod tab_ops;
mod tabs;
mod temp_save;
mod theme;
mod tracks_ui;
mod viewer_bar;
mod viewer_input;
mod viewer_overlays;
mod viewer_ui;
mod vr_ui;
mod widgets;

pub use app::{AppUi, SidebarTab};
pub use config::{AppConfig, ThemeMode};
pub use dialogs::{DialogMapFn, DialogProvider, DialogResult, NativeDialogProvider};
pub use vr_ui::draw_vr_in_headset_menu;

pub fn initial_package_path_from_args<I, S>(args: I) -> Option<std::path::PathBuf>
where
    I: IntoIterator<Item = S>,
    S: Into<std::ffi::OsString>,
{
    let mut after_double_dash = false;
    let mut skip_next = false;
    for arg in args.into_iter().skip(1) {
        let os = arg.into();
        if skip_next {
            skip_next = false;
            continue;
        }
        if os.is_empty() {
            continue;
        }
        if !after_double_dash {
            if os == "--" {
                after_double_dash = true;
                continue;
            }
            if os == "-NSDocumentRevisionsDebugMode" || os == "-AppleLanguages" {
                skip_next = true;
                continue;
            }
            if os.as_encoded_bytes().starts_with(b"-") {
                continue;
            }
        }
        return Some(std::path::PathBuf::from(os));
    }
    None
}
