mod annotation_list;
mod app;
mod app_actions;
mod app_dialogs;
mod app_keyboard;
mod app_shell;
mod app_viewer;
mod channel_tab_draw;
mod channel_ui;
mod channels_bar;
mod close_modal;
mod color_widgets;
mod config;
mod controls_modal;
mod dialogs;
mod drop_zone;
mod dual_slider;
mod focus_2d;
mod focus_3d;
mod focus_ui;
mod histogram_ui;
mod icons;
mod import_channels_ui;
mod import_glass;
mod import_state;
mod import_ui;
pub mod intensity_window;
mod lod_readouts;
mod modals;
mod readouts_bar;
mod render_ui;
mod resource_ui;
mod roi_handles_2d;
mod roi_icons;
mod roi_interact_2d;
mod roi_interact_3d;
mod roi_interact_state;
mod roi_manager_ui;
mod roi_overlay_3d;
mod roi_overlay_draw;
mod roi_plot_ui;
mod roi_results_ui;
mod seg_tools_ui;
mod seg_ui;
mod set_measurements_modal;
mod settings_ui;
mod slider_widgets;
mod start_ui;
mod tab_lifecycle;
mod tab_modals;
mod tab_ops;
mod tabs;
mod temp_save;
mod theme;
mod tooltips;
mod tracks_ui;
mod transient_readouts;
mod viewer_bar;
mod viewer_input;
mod viewer_menus;
mod viewer_overlays;
mod viewer_ui;
mod vr_desktop_ui;
mod vr_roi_ui;
mod vr_ui;
mod widgets;

pub use app::{AppUi, SidebarTab};
pub use config::{AppConfig, ThemeMode};
pub use dialogs::{DialogMapFn, DialogProvider, DialogResult, NativeDialogProvider};
pub use vr_ui::{VrMenuTab, draw_vr_in_headset_menu};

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
