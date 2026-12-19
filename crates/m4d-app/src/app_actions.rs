use crate::app::{AppUi, SidebarTab};
use crate::dialogs::DialogResult;
use crate::modals::{
    ConfirmAction, CopySegModal, ExportTiffModal, ImportFromSegModal, ModalOutput, TiffTimeScope,
};
use crate::render_ui::SettingsAction;
use crate::seg_ui::SegUiAction;
use crate::start_ui::OpenPreviewState;
use crate::tabs::TabContent;
use crate::tracks_ui::TracksUiAction;
use crate::viewer_bar::TopBarAction;
use glam::DVec3;
use m4d_annotations::TiffExportLayout;
use m4d_render::GpuContext;
use m4d_viewer::{ChannelSelection, PanelKind, SegTool, TrackTool, ViewerCommand};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

impl AppUi {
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
                        match session.state().selection {
                            ChannelSelection::Tracks(_) => {
                                if let Some(tracks) = session.annotations_mut().tracks_mut()
                                    && tracks.undo().unwrap_or(false)
                                {
                                    session.mark_all_dirty();
                                }
                            }
                            _ => {
                                if session.annotations_mut().undo_seg().unwrap_or(false) {
                                    session.mark_all_dirty();
                                }
                            }
                        }
                    }
                }
                TopBarAction::Redo => {
                    if let Some(session) = self.session.as_mut()
                        && !session.annotations().has_active_seg_stroke()
                    {
                        match session.state().selection {
                            ChannelSelection::Tracks(_) => {
                                if let Some(tracks) = session.annotations_mut().tracks_mut()
                                    && tracks.redo().unwrap_or(false)
                                {
                                    session.mark_all_dirty();
                                }
                            }
                            _ => {
                                if session.annotations_mut().redo_seg().unwrap_or(false) {
                                    session.mark_all_dirty();
                                }
                            }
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
            }
        }

        if let Some(SettingsAction::ApplyBudgets { vram_bytes }) = settings_action
            && let Some(renderer) = self.renderer.as_mut()
        {
            let _ = renderer.resize_atlas_budget(gpu, vram_bytes);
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

    pub(crate) fn handle_keyboard(&mut self, ctx: &egui::Context, now: Instant, dt: f64) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        if ctx.egui_wants_keyboard_input() {
            return false;
        }
        let mut continuous = false;

        let (
            space,
            left,
            right,
            pg_up,
            pg_dn,
            esc,
            enter,
            undo,
            redo,
            digit_pressed,
            move_xyz,
            roll_dir,
        ) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let z = i.key_pressed(egui::Key::Z);
            let y = i.key_pressed(egui::Key::Y);
            let digits = [
                egui::Key::Num1,
                egui::Key::Num2,
                egui::Key::Num3,
                egui::Key::Num4,
                egui::Key::Num5,
                egui::Key::Num6,
                egui::Key::Num7,
                egui::Key::Num8,
            ];
            let digit = digits.iter().position(|&k| i.key_pressed(k));
            let mx = (if i.key_down(egui::Key::D) { 1.0 } else { 0.0 })
                - (if i.key_down(egui::Key::A) { 1.0 } else { 0.0 });
            let my = (if i.key_down(egui::Key::E) { 1.0 } else { 0.0 })
                - (if i.key_down(egui::Key::Q) { 1.0 } else { 0.0 });
            let mz = (if i.key_down(egui::Key::W) { 1.0 } else { 0.0 })
                - (if i.key_down(egui::Key::S) { 1.0 } else { 0.0 });
            let roll: f64 = if !cmd {
                (if i.key_down(egui::Key::Z) { 1.0 } else { 0.0 })
                    - (if i.key_down(egui::Key::C) { 1.0 } else { 0.0 })
            } else {
                0.0
            };
            (
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::PageDown),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter),
                cmd && z && !i.modifiers.shift,
                (cmd && z && i.modifiers.shift) || (cmd && y),
                digit,
                if cmd {
                    DVec3::ZERO
                } else {
                    DVec3::new(mx, my, mz)
                },
                roll,
            )
        });

        if esc {
            if session.annotations().has_active_seg_stroke() {
                let _ = session.annotations_mut().finish_seg_stroke(true);
                session.mark_all_dirty();
            }
            session.annotations_mut().seg_tool = SegTool::Hand;
            session.annotations_mut().track_tool = TrackTool::Hand;
            if session
                .annotations_mut()
                .drag_track_override
                .take()
                .is_some()
            {
                session.mark_all_dirty();
            }
            if session.state().focus_roi.editing {
                session.dispatch(ViewerCommand::SetFocusRoiEditing(false));
            }
        }
        let stroke_active = session.annotations().has_active_seg_stroke();
        if enter
            && !stroke_active
            && session.state().focus_roi.editing
            && session.state().focus_roi.has_box
        {
            session.dispatch(ViewerCommand::SetFocusRoiActive(true));
        }
        if !stroke_active
            && let Some(d) = digit_pressed
            && d < session.state().channels.len()
        {
            session.dispatch(ViewerCommand::SelectChannel(d));
            if self.sidebar_tab == SidebarTab::Render
                && session.state().focus_roi.draft_bounds.is_some()
            {
                session.dispatch(ViewerCommand::CommitFocusRoiBounds);
            }
            self.sidebar_tab = SidebarTab::Dynamic;
        }
        if !stroke_active {
            if undo {
                match session.state().selection {
                    ChannelSelection::Tracks(_) => {
                        if let Some(tracks) = session.annotations_mut().tracks_mut()
                            && tracks.undo().unwrap_or(false)
                        {
                            session.mark_all_dirty();
                        }
                    }
                    _ => {
                        if session.annotations_mut().undo_seg().unwrap_or(false) {
                            session.mark_all_dirty();
                        }
                    }
                }
            } else if redo {
                match session.state().selection {
                    ChannelSelection::Tracks(_) => {
                        if let Some(tracks) = session.annotations_mut().tracks_mut()
                            && tracks.redo().unwrap_or(false)
                        {
                            session.mark_all_dirty();
                        }
                    }
                    _ => {
                        if session.annotations_mut().redo_seg().unwrap_or(false) {
                            session.mark_all_dirty();
                        }
                    }
                }
            } else if space {
                session.toggle_playback(now);
            } else if left {
                session.dispatch(ViewerCommand::StepTimepoint(-1));
            } else if right {
                session.dispatch(ViewerCommand::StepTimepoint(1));
            } else if pg_up || pg_dn {
                let delta = if pg_up { -1i32 } else { 1i32 };
                match session.state().selection {
                    ChannelSelection::Segmentation(ch_id) => {
                        if let Some(seg) = session.annotations().seg()
                            && let Ok(labels) = seg.list_labels(ch_id)
                            && !labels.is_empty()
                        {
                            let cur = session.annotations().active_label_id;
                            let pos = labels.iter().position(|l| l.label_id == cur).unwrap_or(0);
                            let next =
                                (pos as i32 + delta).rem_euclid(labels.len() as i32) as usize;
                            session.annotations_mut().active_label_id = labels[next].label_id;
                        }
                    }
                    ChannelSelection::Tracks(ch_id) => {
                        if let Some(tracks) = session.annotations().tracks()
                            && let Ok(list) = tracks.list_tracks(ch_id)
                            && !list.is_empty()
                        {
                            let cur = session.annotations().active_track_id;
                            let pos = cur
                                .and_then(|id| list.iter().position(|t| t.id == id))
                                .unwrap_or(0);
                            let next = (pos as i32 + delta).rem_euclid(list.len() as i32) as usize;
                            session.annotations_mut().active_track_id = Some(list[next].id);
                            session.mark_all_dirty();
                        }
                    }
                    ChannelSelection::Intensity(_) => {}
                }
            }
        }

        let active_panel = session.state().active_panel;
        if move_xyz.length_squared() > 0.0 {
            if active_panel == PanelKind::Volume3D {
                session.dispatch(ViewerCommand::MoveCameraLocal {
                    local_xyz: move_xyz,
                    dt,
                });
            } else {
                session.dispatch(ViewerCommand::MoveSliceLocal {
                    kind: active_panel,
                    local_xyz: move_xyz,
                    dt,
                });
            }
            continuous = true;
        }
        if roll_dir.abs() > 0.0 && active_panel == PanelKind::Volume3D {
            session.dispatch(ViewerCommand::Roll3D(
                roll_dir * std::f64::consts::FRAC_PI_2 * dt,
            ));
            continuous = true;
        }
        continuous
    }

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
                }
                | DialogResult::PickImportFile {
                    row_id,
                    path: Some(path),
                } => {
                    if let Some(TabContent::Start { import_wizard, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        import_wizard.set_channel_source_by_id(row_id, path);
                    }
                }
                DialogResult::PickPackageOutputDir(Some(dir)) => {
                    if let Some(TabContent::Start { import_wizard, .. }) =
                        self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
                    {
                        import_wizard.set_destination_dir(dir);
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
                    if let Some(session) = self.session.as_mut()
                        && let Err(err) = session.annotations_mut().save_seg_sqlite(&path)
                    {
                        self.status_error = Some(err.to_string());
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
                    if let Some(session) = self.session.as_mut()
                        && let Err(err) = session.annotations_mut().save_tracks_sqlite(&path)
                    {
                        self.status_error = Some(err.to_string());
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
