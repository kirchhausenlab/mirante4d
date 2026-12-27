use crate::app::{AppUi, SidebarTab};
use crate::dialogs::DialogResult;
use crate::start_ui::OpenPreviewState;
use crate::tabs::TabContent;
use m4d_render::GpuContext;
use m4d_viewer::{ChannelSelection, ViewerCommand};
use std::path::PathBuf;

impl AppUi {
    pub(crate) fn poll_dialogs(&mut self, gpu: &GpuContext) {
        while let Ok(res) = self.dialog_ch.rx.try_recv() {
            self.needs_repaint = true;
            match res {
                DialogResult::OpenPackage(Some(path)) => {
                    if self.session.is_none() {
                        let on_open_screen = matches!(
                            self.tabs.get(self.active_tab).map(|t| &t.content),
                            Some(TabContent::Start {
                                open_dataset: Some(_),
                                import_wizard,
                                ..
                            }) if !import_wizard.open
                        );
                        if on_open_screen && !self.check_and_flag_duplicate(&path) {
                            match OpenPreviewState::inspect(path) {
                                Ok(prev) => {
                                    if let Some(TabContent::Start {
                                        open_dataset: Some(od),
                                        ..
                                    }) =
                                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                                    {
                                        od.preview = Some(Box::new(prev));
                                        od.error = None;
                                    }
                                    self.status_error = None;
                                    self.duplicate_notice = None;
                                }
                                Err(err) => {
                                    if let Some(TabContent::Start {
                                        open_dataset: Some(od),
                                        ..
                                    }) =
                                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                                    {
                                        od.preview = None;
                                        od.error = Some(err);
                                    }
                                    self.status_error = None;
                                    self.duplicate_notice = None;
                                }
                            }
                        }
                    } else {
                        self.request_open_in_new_tab(gpu, &path);
                    }
                }
                DialogResult::SaveScreenshot(Some(path)) => {
                    let final_path = ensure_png_ext(path);
                    if let Err(err) = self.export_active_panel_png(gpu, &final_path) {
                        self.status_error = Some(err);
                    }
                }
                DialogResult::PickImportSource {
                    row_id,
                    path: Some(path),
                } => {
                    if let Some(TabContent::Start { import_wizard, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        import_wizard.set_channel_sources_by_id(row_id, vec![path]);
                    }
                }
                DialogResult::PickImportFiles {
                    row_id,
                    paths: Some(paths),
                } if !paths.is_empty() => {
                    if let Some(TabContent::Start { import_wizard, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        import_wizard.set_channel_sources_by_id(row_id, paths);
                    }
                }
                DialogResult::PickPackageOutputDir(Some(dir)) => {
                    if let Some(TabContent::Start { import_wizard, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        import_wizard.set_destination_dir(dir);
                    }
                }
                DialogResult::PickSaveDatasetDir {
                    modal_id,
                    path: Some(dir),
                } => {
                    if let Some(modal) = self.save_dataset_modal.as_mut()
                        && modal.modal_id == modal_id
                    {
                        modal.destination_dir = Some(dir);
                        modal.confirmed_overwrite_path = None;
                        modal.error = None;
                    }
                }
                DialogResult::ExportSegTiff {
                    channel_id,
                    first_t,
                    path: Some(path),
                } => {
                    if let Some(session) = self.session.as_mut()
                        && let Err(err) = session
                            .annotations_mut()
                            .export_seg_tiff_for_channel(channel_id, first_t, &path)
                    {
                        self.status_error = Some(err.to_string());
                    }
                }
                DialogResult::ExportSegTiffDir {
                    channel_id,
                    first_t,
                    last_t,
                    layout,
                    path: Some(dir),
                } => {
                    if let Some(session) = self.session.as_mut() {
                        let base = session.manifest().dataset_name.clone();
                        if let Err(err) =
                            session.annotations_mut().export_seg_tiff_range_for_channel(
                                channel_id, first_t, last_t, layout, &dir, &base,
                            )
                        {
                            self.status_error = Some(err.to_string());
                        }
                    }
                }
                DialogResult::LoadSegSqlite(Some(path)) => {
                    if let Some(session) = self.session.as_mut() {
                        match session.annotations_mut().load_seg_sqlite(&path) {
                            Ok(loaded) => {
                                if let Some(first) = loaded.first() {
                                    session.dispatch(ViewerCommand::SetSelection(
                                        ChannelSelection::Segmentation(first.id),
                                    ));
                                    if self.sidebar_tab == SidebarTab::Render
                                        && session.state().focus_roi.draft_bounds.is_some()
                                    {
                                        session.dispatch(ViewerCommand::CommitFocusRoiBounds);
                                    }
                                    self.sidebar_tab = SidebarTab::Dynamic;
                                }
                                session.mark_all_dirty();
                            }
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::SaveSegSqlite(Some(path)) => {
                    if let Some(session) = self.session.as_mut() {
                        match session.annotations_mut().save_seg_sqlite(&path) {
                            Ok(()) => self.prune_stale_tab_confirm(gpu),
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::LoadTracksSqlite(Some(path)) => {
                    if let Some(session) = self.session.as_mut() {
                        match session.annotations_mut().load_tracks_sqlite(&path) {
                            Ok(loaded) => {
                                if let Some(first) = loaded.first() {
                                    session.dispatch(ViewerCommand::SetSelection(
                                        ChannelSelection::Tracks(first.id),
                                    ));
                                    if self.sidebar_tab == SidebarTab::Render
                                        && session.state().focus_roi.draft_bounds.is_some()
                                    {
                                        session.dispatch(ViewerCommand::CommitFocusRoiBounds);
                                    }
                                    self.sidebar_tab = SidebarTab::Dynamic;
                                }
                                session.mark_all_dirty();
                            }
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::ImportTracksCsv(Some(path)) => {
                    if let Some(session) = self.session.as_mut() {
                        let name = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Imported".to_string());
                        match session.annotations_mut().import_tracks_csv(&path, &name) {
                            Ok(_) => {
                                if let Some(ch_id) = session.annotations().active_track_channel {
                                    session.dispatch(ViewerCommand::SetSelection(
                                        ChannelSelection::Tracks(ch_id),
                                    ));
                                    if self.sidebar_tab == SidebarTab::Render
                                        && session.state().focus_roi.draft_bounds.is_some()
                                    {
                                        session.dispatch(ViewerCommand::CommitFocusRoiBounds);
                                    }
                                    self.sidebar_tab = SidebarTab::Dynamic;
                                }
                                session.mark_all_dirty();
                            }
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::ExportTracksCsv {
                    channel_id,
                    path: Some(path),
                } => {
                    if let Some(session) = self.session.as_ref()
                        && let Err(err) = session
                            .annotations()
                            .export_tracks_csv_for_channel(channel_id, &path)
                    {
                        self.status_error = Some(err.to_string());
                    }
                }
                DialogResult::SaveTracksSqlite(Some(path)) => {
                    if let Some(session) = self.session.as_mut() {
                        match session.annotations_mut().save_tracks_sqlite(&path) {
                            Ok(()) => self.prune_stale_tab_confirm(gpu),
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::LoadRoisSqlite(Some(path)) => {
                    if let Some(session) = self.session.as_mut() {
                        match session.annotations_mut().load_rois_sqlite(&path) {
                            Ok(_) => {
                                self.roi_manager_open = true;
                                session.mark_all_dirty();
                            }
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::SaveRoisSqlite(Some(path)) => {
                    if let Some(session) = self.session.as_mut() {
                        match session.annotations_mut().save_rois_sqlite(&path) {
                            Ok(()) => self.prune_stale_tab_confirm(gpu),
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::ImportFijiRois(Some(path)) => {
                    if let Some(session) = self.session.as_mut() {
                        let sp_z = session.manifest().effective_spacing_micrometers()[2].max(1e-9);
                        let max_z = session.manifest().dimensions_xyz[2].saturating_sub(1);
                        let default_z =
                            ((session.state().slices.cursor_world.z / sp_z).floor() as i64)
                                .clamp(0, i64::from(max_z)) as u32;
                        match session.annotations_mut().import_fiji_rois(&path, default_z) {
                            Ok(res) => {
                                self.roi_manager_open = true;
                                if !res.skipped.is_empty() {
                                    self.status_error = Some(format!(
                                        "Imported {} ROI(s), skipped {}",
                                        res.items.len(),
                                        res.skipped.len()
                                    ));
                                }
                                session.mark_all_dirty();
                            }
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::ExportFijiRois(Some(path)) => {
                    if let Some(session) = self.session.as_ref() {
                        let sp_z = session.manifest().effective_spacing_micrometers()[2].max(1e-9);
                        let max_z = session.manifest().dimensions_xyz[2].saturating_sub(1);
                        let default_z =
                            ((session.state().slices.cursor_world.z / sp_z).floor() as i64)
                                .clamp(0, i64::from(max_z)) as u32;
                        match session.annotations().export_fiji_rois(&path, default_z) {
                            Ok(res) => {
                                if !res.skipped.is_empty() {
                                    self.status_error = Some(format!(
                                        "Exported {} slice ROI(s), skipped {}",
                                        res.exported_entries,
                                        res.skipped.len()
                                    ));
                                }
                            }
                            Err(err) => self.status_error = Some(err.to_string()),
                        }
                    }
                }
                DialogResult::ExportResultsCsv(Some(path)) => {
                    if let Some(session) = self.session.as_ref() {
                        let cfg = session.annotations().measure_config.clone();
                        let (headers, rows) =
                            session.annotations().measure_results.to_export_table(&cfg);
                        if let Err(err) = m4d_annotations::export_table_csv(&path, &headers, &rows)
                        {
                            self.status_error = Some(err.to_string());
                        }
                    }
                }
                DialogResult::ExportPlotCsv(Some(path)) => {
                    let pd = match self.roi_plot.mode {
                        crate::roi_plot_ui::RoiPlotMode::LineProfile => self
                            .session
                            .as_ref()
                            .and_then(|s| s.annotations().last_live_plot()),
                        crate::roi_plot_ui::RoiPlotMode::TimeSeries => {
                            self.roi_plot.time_series.as_ref()
                        }
                    };
                    if let Some(pd) = pd {
                        let (headers, rows) = pd.to_export_table();
                        let header_refs: Vec<&str> = headers.iter().map(String::as_str).collect();
                        if let Err(err) =
                            m4d_annotations::export_table_csv(&path, &header_refs, &rows)
                        {
                            self.status_error = Some(err.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn ensure_png_ext(path: PathBuf) -> PathBuf {
    if path.extension().is_some() {
        path
    } else {
        path.with_extension("png")
    }
}
