use crate::app::{AppUi, SidebarTab};
use crate::dialogs::DialogResult;
use crate::modals::{
    ConfirmAction, CopySegModal, ExportTiffModal, ImportFromSegModal, ModalOutput, TiffTimeScope,
};
use crate::render_ui::SettingsAction;
use crate::seg_ui::SegUiAction;
use crate::tracks_ui::TracksUiAction;
use crate::viewer_bar::TopBarAction;
use m4d_annotations::TiffExportLayout;
use m4d_render::GpuContext;
use m4d_viewer::ChannelSelection;
use std::collections::HashSet;
use std::path::PathBuf;

impl AppUi {
    pub(crate) fn trigger_save_seg_sqlite(&mut self) {
        let ds = self
            .session
            .as_ref()
            .map(|s| s.manifest().dataset_name.clone())
            .unwrap_or_else(|| "mirante4d".to_string());
        let existing = self
            .session
            .as_ref()
            .and_then(|s| s.annotations().last_seg_save_path().map(PathBuf::from));
        if let Some(path) = existing {
            if let Some(session) = self.session.as_mut()
                && let Err(err) = session.annotations_mut().save_seg_sqlite(&path)
            {
                self.status_error = Some(err.to_string());
            }
        } else {
            self.dialogs.save_file_as(
                "Save Segmentation SQLite",
                "sqlite",
                self.config.last_directory.as_deref(),
                &format!("{ds}_seg.sqlite"),
                self.dialog_ch.tx.clone(),
                Box::new(DialogResult::SaveSegSqlite),
            );
        }
    }

    pub(crate) fn trigger_save_tracks_sqlite(&mut self) {
        let ds = self
            .session
            .as_ref()
            .map(|s| s.manifest().dataset_name.clone())
            .unwrap_or_else(|| "mirante4d".to_string());
        let existing = self
            .session
            .as_ref()
            .and_then(|s| s.annotations().last_tracks_save_path().map(PathBuf::from));
        if let Some(path) = existing {
            if let Some(session) = self.session.as_mut()
                && let Err(err) = session.annotations_mut().save_tracks_sqlite(&path)
            {
                self.status_error = Some(err.to_string());
            }
        } else {
            self.dialogs.save_file_as(
                "Save Tracks SQLite",
                "sqlite",
                self.config.last_directory.as_deref(),
                &format!("{ds}_tracks.sqlite"),
                self.dialog_ch.tx.clone(),
                Box::new(DialogResult::SaveTracksSqlite),
            );
        }
    }

    pub(crate) fn apply_ui_actions(
        &mut self,
        gpu: &GpuContext,
        top_action: Option<TopBarAction>,
        seg_action: Option<SegUiAction>,
        tracks_action: Option<TracksUiAction>,
        settings_action: Option<SettingsAction>,
    ) {
        if top_action.is_some()
            || seg_action.is_some()
            || tracks_action.is_some()
            || settings_action.is_some()
        {
            self.needs_repaint = true;
        }
        let ds = self
            .session
            .as_ref()
            .map(|s| s.manifest().dataset_name.clone())
            .unwrap_or_else(|| "mirante4d".to_string());
        let cur_t = self
            .session
            .as_ref()
            .map(|s| s.state().timepoint)
            .unwrap_or(0);
        let max_t = self
            .session
            .as_ref()
            .map(|s| s.manifest().timepoint_count.saturating_sub(1))
            .unwrap_or(0);

        if let Some(act) = top_action {
            match act {
                TopBarAction::NewTab => {
                    self.request_new_tab(gpu);
                    return;
                }
                TopBarAction::OpenAnother => {
                    self.dialogs.open_package(
                        self.config.last_directory.as_deref(),
                        self.dialog_ch.tx.clone(),
                    );
                }
                TopBarAction::CloseTab => {
                    self.request_close_tab(gpu, self.active_tab);
                    return;
                }
                TopBarAction::Quit => {
                    self.request_quit();
                }
                TopBarAction::Screenshot => {
                    self.dialogs.save_screenshot(
                        self.config.last_directory.as_deref(),
                        &format!("{ds}.png"),
                        self.dialog_ch.tx.clone(),
                    );
                }
                TopBarAction::ToggleTheme => self.toggle_theme(),
                TopBarAction::ShowControlsWindow => self.modals.show_controls = true,
                TopBarAction::ShowAboutWindow => self.modals.show_about = true,
                TopBarAction::Undo => {
                    if let Some(session) = self.session.as_mut()
                        && !session.annotations().has_active_seg_stroke()
                    {
                        let res = match session.state().selection {
                            ChannelSelection::Tracks(_) => session.annotations_mut().undo_tracks(),
                            _ => session.annotations_mut().undo_seg(),
                        };
                        match res {
                            Ok(true) => session.mark_all_dirty(),
                            Ok(false) => {}
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                TopBarAction::Redo => {
                    if let Some(session) = self.session.as_mut()
                        && !session.annotations().has_active_seg_stroke()
                    {
                        let res = match session.state().selection {
                            ChannelSelection::Tracks(_) => session.annotations_mut().redo_tracks(),
                            _ => session.annotations_mut().redo_seg(),
                        };
                        match res {
                            Ok(true) => session.mark_all_dirty(),
                            Ok(false) => {}
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                TopBarAction::LoadSegSqlite => self.dialogs.open_file_as(
                    "Load Segmentation SQLite",
                    "sqlite",
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::LoadSegSqlite),
                ),
                TopBarAction::SaveSegSqlite => {
                    self.trigger_save_seg_sqlite();
                }
                TopBarAction::SaveSegSqliteAs => self.dialogs.save_file_as(
                    "Save Segmentation SQLite",
                    "sqlite",
                    self.config.last_directory.as_deref(),
                    &format!("{ds}_seg.sqlite"),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::SaveSegSqlite),
                ),
                TopBarAction::OpenExportSegTiff => {
                    if let Some(seg_channel_id) = self
                        .session
                        .as_ref()
                        .and_then(|s| s.annotations().active_seg_channel)
                    {
                        self.modals.export_tiff = Some(ExportTiffModal {
                            seg_channel_id,
                            layout: TiffExportLayout::Stack3D,
                            scope: TiffTimeScope::Current,
                            first_t: cur_t,
                            last_t: max_t,
                        });
                    }
                }
                TopBarAction::LoadTracksSqlite => self.dialogs.open_file_as(
                    "Load Tracks SQLite",
                    "sqlite",
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::LoadTracksSqlite),
                ),
                TopBarAction::SaveTracksSqlite => {
                    self.trigger_save_tracks_sqlite();
                }
                TopBarAction::SaveTracksSqliteAs => self.dialogs.save_file_as(
                    "Save Tracks SQLite",
                    "sqlite",
                    self.config.last_directory.as_deref(),
                    &format!("{ds}_tracks.sqlite"),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::SaveTracksSqlite),
                ),
                TopBarAction::ImportTracksCsv => self.dialogs.open_file_as(
                    "Import Tracks CSV",
                    "csv",
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::ImportTracksCsv),
                ),
                TopBarAction::ExportTracksCsv => {
                    if let Some(channel_id) = self
                        .session
                        .as_ref()
                        .and_then(|s| s.annotations().active_track_channel)
                    {
                        self.dialogs.save_file_as(
                            "Export Tracks CSV",
                            "csv",
                            self.config.last_directory.as_deref(),
                            &format!("{ds}_tracks.csv"),
                            self.dialog_ch.tx.clone(),
                            Box::new(move |path| DialogResult::ExportTracksCsv {
                                channel_id,
                                path,
                            }),
                        );
                    }
                }
                TopBarAction::OpenCopySegModal(src_id) => {
                    let base = self
                        .session
                        .as_ref()
                        .and_then(|s| {
                            s.annotations()
                                .seg_channels()
                                .into_iter()
                                .find(|c| c.id == src_id)
                        })
                        .map(|c| format!("{} Copy", c.name))
                        .unwrap_or_else(|| "Segmentation Copy".to_string());
                    self.modals.copy_seg = Some(CopySegModal {
                        src_channel_id: src_id,
                        new_name: base,
                    });
                }
                TopBarAction::SelectDynamicTab => {
                    self.set_sidebar_tab(SidebarTab::Dynamic);
                }
                TopBarAction::EnterVr => {
                    if let Err(err) = self.enter_vr(gpu) {
                        self.status_error = Some(err);
                    }
                }
                TopBarAction::SaveTempDataset => {
                    if let Some(tab_id) = self.tabs.get(self.active_tab).map(|t| t.id) {
                        self.open_save_dataset_modal(tab_id, None);
                    }
                }
            }
        }

        if let Some(act) = seg_action {
            match act {
                SegUiAction::OpenCopyModal(src_id) => {
                    self.modals.copy_seg = Some(CopySegModal {
                        src_channel_id: src_id,
                        new_name: "Segmentation Copy".to_string(),
                    });
                }
                SegUiAction::ConfirmClearAll(ch_id) => {
                    self.modals.confirm = Some(ConfirmAction::ClearAllSeg(ch_id));
                }
            }
        }

        if let Some(act) = tracks_action {
            match act {
                TracksUiAction::OpenImportFromSegModal => {
                    if let Some(s) = self.session.as_ref()
                        && let Some(first_seg) = s.annotations().seg_channels().first()
                    {
                        let selected_labels: HashSet<u16> = s
                            .annotations()
                            .seg()
                            .and_then(|st| st.list_labels(first_seg.id).ok())
                            .unwrap_or_default()
                            .into_iter()
                            .map(|l| l.label_id)
                            .collect();
                        self.modals.import_from_seg = Some(ImportFromSegModal {
                            seg_channel_id: first_seg.id,
                            full_channel: true,
                            selected_labels,
                            target_name: format!("{} Tracks", first_seg.name),
                        });
                    }
                }
                TracksUiAction::ImportCsv => self.dialogs.open_file_as(
                    "Import Tracks CSV",
                    "csv",
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::ImportTracksCsv),
                ),
                TracksUiAction::ConfirmClearAll(ch_id) => {
                    self.modals.confirm = Some(ConfirmAction::ClearAllTracks(ch_id));
                }
                TracksUiAction::Error(err) => {
                    self.status_error = Some(err);
                }
            }
        }

        if let Some(SettingsAction::ApplyBudgets {
            budgets,
            auto_memory,
        }) = settings_action
            && let Some(renderer) = self.renderer.as_mut()
        {
            match renderer.resize_atlas_budget(gpu, budgets.vram_bytes) {
                Ok(_) => {
                    if let Some(session) = self.session.as_mut() {
                        session.dispatch(m4d_viewer::ViewerCommand::SetBudgets {
                            ram_bytes: budgets.ram_bytes,
                            vram_bytes: budgets.vram_bytes,
                        });
                        session.mark_all_dirty();
                    }
                    self.config.budgets = budgets;
                    self.config.auto_memory = auto_memory;
                    self.config.save();
                }
                Err(err) => {
                    self.status_error = Some(format!("Failed to resize VRAM budget: {err}"));
                }
            }
        }
    }

    pub(crate) fn apply_modal_output(&mut self, modal_output: Option<ModalOutput>) {
        let Some(out) = modal_output else {
            return;
        };
        let ds = self
            .session
            .as_ref()
            .map(|s| s.manifest().dataset_name.clone())
            .unwrap_or_else(|| "mirante4d".to_string());
        match out {
            ModalOutput::ExportTiffPickFile {
                seg_channel_id,
                first_t,
            } => {
                self.dialogs.save_file_as(
                    "Export 16-bit Labels TIFF",
                    "tif",
                    self.config.last_directory.as_deref(),
                    &format!("{ds}_labels.tif"),
                    self.dialog_ch.tx.clone(),
                    Box::new(move |path| DialogResult::ExportSegTiff {
                        channel_id: seg_channel_id,
                        first_t,
                        path,
                    }),
                );
            }
            ModalOutput::ExportTiffPickDir {
                seg_channel_id,
                first_t,
                last_t,
                layout,
            } => {
                self.dialogs.pick_folder_as(
                    "Choose TIFF Export Directory",
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(move |path| DialogResult::ExportSegTiffDir {
                        channel_id: seg_channel_id,
                        first_t,
                        last_t,
                        layout,
                        path,
                    }),
                );
            }
            ModalOutput::SelectDynamicTab => {
                self.set_sidebar_tab(SidebarTab::Dynamic);
                self.needs_repaint = true;
            }
        }
    }
}
