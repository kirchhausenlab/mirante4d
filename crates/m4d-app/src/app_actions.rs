use crate::app::{AppUi, SidebarTab};
use crate::dialogs::DialogResult;
use crate::modals::{
    ConfirmAction, CopySegModal, ExportTiffModal, ImportFromSegModal, ModalOutput, TiffTimeScope,
};
use crate::seg_ui::SegUiAction;
use crate::tracks_ui::TracksUiAction;
use crate::viewer_bar::TopBarAction;
use m4d_annotations::TiffExportLayout;
use m4d_render::GpuContext;
use m4d_viewer::{ChannelSelection, MemoryBudgets};
use std::collections::HashSet;
use std::path::PathBuf;

impl AppUi {
    pub(crate) fn trigger_save_rois_sqlite(&mut self) {
        let ds = self
            .session
            .as_ref()
            .map(|s| s.manifest().dataset_name.clone())
            .unwrap_or_else(|| "mirante4d".to_string());
        let existing = self
            .session
            .as_ref()
            .and_then(|s| s.annotations().last_rois_save_path().map(PathBuf::from));
        if let Some(path) = existing {
            if let Some(session) = self.session.as_mut()
                && let Err(err) = session.annotations_mut().save_rois_sqlite(&path)
            {
                self.status_error = Some(err.to_string());
            }
        } else {
            self.dialogs.save_file_as(
                "Save ROIs SQLite",
                &["sqlite"],
                self.config.last_directory.as_deref(),
                &format!("{ds}_rois.sqlite"),
                self.dialog_ch.tx.clone(),
                Box::new(DialogResult::SaveRoisSqlite),
            );
        }
    }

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
                &["sqlite"],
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
                &["sqlite"],
                self.config.last_directory.as_deref(),
                &format!("{ds}_tracks.sqlite"),
                self.dialog_ch.tx.clone(),
                Box::new(DialogResult::SaveTracksSqlite),
            );
        }
    }

    pub(crate) fn apply_memory_budgets(
        &mut self,
        gpu: &GpuContext,
        budgets: MemoryBudgets,
        auto_memory: bool,
    ) {
        self.needs_repaint = true;
        if let Some(renderer) = self.renderer.as_mut() {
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
        } else {
            self.config.budgets = budgets;
            self.config.auto_memory = auto_memory;
            self.config.save();
        }
    }

    pub(crate) fn apply_ui_actions(
        &mut self,
        gpu: &GpuContext,
        top_action: Option<TopBarAction>,
        seg_action: Option<SegUiAction>,
        tracks_action: Option<TracksUiAction>,
    ) {
        if top_action.is_some() || seg_action.is_some() || tracks_action.is_some() {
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
                TopBarAction::ShowControlsWindow => self.modals.show_controls = true,
                TopBarAction::ShowAboutWindow => self.modals.show_about = true,
                TopBarAction::Undo => {
                    if !self.is_active_drag_or_stroke()
                        && let Some(session) = self.session.as_mut()
                    {
                        match session.annotations_mut().undo_any() {
                            Ok(true) => session.mark_all_dirty(),
                            Ok(false) => {}
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                TopBarAction::Redo => {
                    if !self.is_active_drag_or_stroke()
                        && let Some(session) = self.session.as_mut()
                    {
                        match session.annotations_mut().redo_any() {
                            Ok(true) => session.mark_all_dirty(),
                            Ok(false) => {}
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                TopBarAction::LoadSegSqlite => self.dialogs.open_file_as(
                    "Load Segmentation SQLite",
                    &["sqlite"],
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::LoadSegSqlite),
                ),
                TopBarAction::SaveSegSqlite => {
                    self.trigger_save_seg_sqlite();
                }
                TopBarAction::SaveSegSqliteAs => self.dialogs.save_file_as(
                    "Save Segmentation SQLite",
                    &["sqlite"],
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
                    &["sqlite"],
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::LoadTracksSqlite),
                ),
                TopBarAction::SaveTracksSqlite => {
                    self.trigger_save_tracks_sqlite();
                }
                TopBarAction::SaveTracksSqliteAs => self.dialogs.save_file_as(
                    "Save Tracks SQLite",
                    &["sqlite"],
                    self.config.last_directory.as_deref(),
                    &format!("{ds}_tracks.sqlite"),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::SaveTracksSqlite),
                ),
                TopBarAction::ImportTracksCsv => self.dialogs.open_file_as(
                    "Import Tracks CSV",
                    &["csv"],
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
                            &["csv"],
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
                TopBarAction::LoadRoisSqlite => self.dialogs.open_file_as(
                    "Load ROIs SQLite",
                    &["sqlite"],
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::LoadRoisSqlite),
                ),
                TopBarAction::SaveRoisSqlite => {
                    self.trigger_save_rois_sqlite();
                }
                TopBarAction::SaveRoisSqliteAs => self.dialogs.save_file_as(
                    "Save ROIs SQLite",
                    &["sqlite"],
                    self.config.last_directory.as_deref(),
                    &format!("{ds}_rois.sqlite"),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::SaveRoisSqlite),
                ),
                TopBarAction::ImportFijiRois => self.dialogs.open_file_as(
                    "Import Fiji ROIs",
                    &["roi", "zip"],
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::ImportFijiRois),
                ),
                TopBarAction::ExportFijiRois => {
                    let default_name = if self
                        .session
                        .as_ref()
                        .is_some_and(|s| s.annotations().roi_records().len() > 1)
                    {
                        format!("{ds}_rois.zip")
                    } else {
                        format!("{ds}_roi.roi")
                    };
                    self.dialogs.save_file_as(
                        "Export Fiji ROIs",
                        &["zip", "roi"],
                        self.config.last_directory.as_deref(),
                        &default_name,
                        self.dialog_ch.tx.clone(),
                        Box::new(DialogResult::ExportFijiRois),
                    );
                }
                TopBarAction::Measure => {
                    if let Some(session) = self.session.as_mut() {
                        let has_active_roi = session.annotations().active_roi().is_some();
                        let is_seg =
                            matches!(session.state().selection, ChannelSelection::Segmentation(_));
                        let started = if has_active_roi {
                            session.start_measure_active_roi(false)
                        } else if is_seg {
                            session.start_measure_seg_labels(false, false)
                        } else {
                            session.start_measure_all_rois(false, true)
                        };
                        if started {
                            self.roi_results_open = true;
                        }
                    }
                }
                TopBarAction::MeasureAll => {
                    if let Some(session) = self.session.as_mut()
                        && session.start_measure_all_rois(false, false)
                    {
                        self.roi_results_open = true;
                    }
                }
                TopBarAction::MeasureOverT => {
                    if let Some(session) = self.session.as_mut() {
                        let started = if session.annotations().active_roi().is_some() {
                            session.start_measure_active_roi(true)
                        } else {
                            session.start_measure_all_rois(true, true)
                        };
                        if started {
                            self.roi_results_open = true;
                        }
                    }
                }
                TopBarAction::PlotProfile => {
                    self.open_line_profile_window();
                }
                TopBarAction::MeasureSegLabel => {
                    if let Some(session) = self.session.as_mut()
                        && session.start_measure_seg_labels(false, false)
                    {
                        self.roi_results_open = true;
                    }
                }
                TopBarAction::MeasureAllSegLabels => {
                    if let Some(session) = self.session.as_mut()
                        && session.start_measure_seg_labels(true, false)
                    {
                        self.roi_results_open = true;
                    }
                }
                TopBarAction::ToggleRoiManager => {
                    self.roi_manager_open = !self.roi_manager_open;
                }
                TopBarAction::ToggleRoiResults => {
                    self.roi_results_open = !self.roi_results_open;
                }
                TopBarAction::OpenSetMeasurements => {
                    self.modals.set_measurements_open = true;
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
                SegUiAction::ConfirmRemoveChannel(ch_id) => {
                    self.modals.confirm = Some(ConfirmAction::RemoveSegChannel(ch_id));
                }
                SegUiAction::MeasureLabel => {
                    if let Some(session) = self.session.as_mut()
                        && session.start_measure_seg_labels(false, false)
                    {
                        self.roi_results_open = true;
                    }
                }
                SegUiAction::MeasureAllLabels => {
                    if let Some(session) = self.session.as_mut()
                        && session.start_measure_seg_labels(true, false)
                    {
                        self.roi_results_open = true;
                    }
                }
                SegUiAction::MeasureOverT => {
                    if let Some(session) = self.session.as_mut()
                        && session.start_measure_seg_labels(false, true)
                    {
                        self.roi_results_open = true;
                    }
                }
                SegUiAction::Error(err) => {
                    self.status_error = Some(err);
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
                    &["csv"],
                    self.config.last_directory.as_deref(),
                    self.dialog_ch.tx.clone(),
                    Box::new(DialogResult::ImportTracksCsv),
                ),
                TracksUiAction::ConfirmClearAll(ch_id) => {
                    self.modals.confirm = Some(ConfirmAction::ClearAllTracks(ch_id));
                }
                TracksUiAction::ConfirmRemoveChannel(ch_id) => {
                    self.modals.confirm = Some(ConfirmAction::RemoveTrackChannel(ch_id));
                }
                TracksUiAction::Error(err) => {
                    self.status_error = Some(err);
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
                    &["tif"],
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
