use egui::{Pos2, Vec2};
use glam::{DQuat, DVec3};
use m4d_annotations::ActiveRoi;
use m4d_render::ClipBounds;
use m4d_viewer::{PanelKind, RoiDrawKind, RoiPlaneBasis, ViewerCommand, ViewerSession};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoiHandleKind {
    LineEnd(usize),
    LineThickness,
    BoxCorner(usize),
    BoxFace { axis: usize, is_max: bool },
    Centroid,
    Rotate2d { edge_axis: usize, edge_is_max: bool },
    Rotate3d { axis: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusHandle2d {
    Corner { u_max: bool, v_max: bool },
    EdgeU { is_max: bool },
    EdgeV { is_max: bool },
    Interior,
}

#[derive(Debug, Clone, Copy)]
pub enum FocusDrag2d {
    Handle {
        kind: PanelKind,
        handle: FocusHandle2d,
        start_bounds: ClipBounds,
        anchor_world: DVec3,
    },
    DrawNew {
        kind: PanelKind,
        start_u_norm: f64,
        start_v_norm: f64,
        n_half: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusHandle3d {
    Face { axis: usize, is_max: bool },
    Edge { edge_idx: usize },
    Center,
}

#[derive(Debug, Clone, Copy)]
pub enum FocusDrag3d {
    HandleFace {
        axis: usize,
        is_max: bool,
    },
    HandleEdge {
        edge_idx: usize,
        anchor_pt: DVec3,
        plane_n: DVec3,
    },
    HandleMove {
        start_bounds: ClipBounds,
        anchor_pt: DVec3,
        plane_n: DVec3,
    },
    DrawNew {
        p0: DVec3,
        start_pos: Pos2,
        n_half: [f64; 3],
    },
}

#[derive(Debug, Clone)]
pub struct PendingRoiP0 {
    pub p0: DVec3,
    pub panel: PanelKind,
    pub plane_basis: RoiPlaneBasis,
    pub slice_rotation: DQuat,
    pub plane_origin: DVec3,
    pub prev_active: Option<ActiveRoi>,
}

#[derive(Debug, Clone)]
pub struct RoiDrawDrag {
    pub panel: PanelKind,
    pub kind: RoiDrawKind,
    pub p0: DVec3,
    pub start_pos: Pos2,
    pub plane_basis: RoiPlaneBasis,
    pub prev_active: Option<ActiveRoi>,
    pub dragged: bool,
    pub last_pick_time: Option<Instant>,
}

#[derive(Debug, Clone)]
pub struct RoiHandleDrag {
    pub panel: PanelKind,
    pub handle: RoiHandleKind,
    pub start_roi: ActiveRoi,
    pub start_world: DVec3,
    pub plane_origin: DVec3,
    pub plane_normal: DVec3,
    pub radial_dir: DVec3,
    pub rot_axis: DVec3,
    pub start_angle: f64,
    pub start_screen_pos: Pos2,
    pub screen_tangent: Vec2,
    pub use_tangent_mode: bool,
    pub last_delta_rad: f64,
    pub drag_angle_deg: Option<f64>,
}

#[derive(Debug, Clone)]
pub enum ActiveRoiGesture {
    Draw(RoiDrawDrag),
    Handle(RoiHandleDrag),
}

#[derive(Debug, Default)]
pub struct RoiInteractState {
    pub ctrl_press_latched: bool,
    pub esc_canceled_primary: bool,
    pub esc_canceled_secondary: bool,
    pub primary_drag_moved: bool,
    pub pending_p0: Option<PendingRoiP0>,
    pub roi_gesture: Option<ActiveRoiGesture>,
    pub focus_drag_2d: Option<FocusDrag2d>,
    pub focus_drag_3d: Option<FocusDrag3d>,
    pub focus_hover_3d: Option<FocusHandle3d>,
    pub roi_hover_handle: Option<(PanelKind, RoiHandleKind)>,
    pub plot_hover_world: Option<DVec3>,
    pub stamped_tab_id: u64,
    pub stamped_tool_epoch: u64,
}

impl RoiInteractState {
    pub fn is_dragging(&self) -> bool {
        self.roi_gesture.is_some() || self.focus_drag_2d.is_some() || self.focus_drag_3d.is_some()
    }

    pub fn has_pending_p0(&self) -> bool {
        self.pending_p0.is_some()
    }

    pub fn sync_epoch(&mut self, tab_id: u64, tool_epoch: u64, session: &mut ViewerSession) {
        if self.stamped_tab_id != tab_id || self.stamped_tool_epoch != tool_epoch {
            if self.stamped_tab_id == tab_id {
                self.cancel_all(session);
            } else {
                self.clear_all();
            }
            self.stamped_tab_id = tab_id;
            self.stamped_tool_epoch = tool_epoch;
        }
    }

    pub fn cancel_all(&mut self, session: &mut ViewerSession) -> bool {
        let mut changed = false;
        if let Some(gesture) = self.roi_gesture.take() {
            let restore = match gesture {
                ActiveRoiGesture::Draw(d) => d.prev_active,
                ActiveRoiGesture::Handle(h) => Some(h.start_roi),
            };
            if let Some(store) = session.annotations_mut().rois_mut() {
                store.set_active_roi_live(restore);
            }
            session.dispatch(ViewerCommand::SetInteracting(false));
            session.mark_all_dirty();
            changed = true;
        }
        if self.pending_p0.take().is_some() {
            session.mark_all_dirty();
            changed = true;
        }
        if self.focus_drag_2d.take().is_some() || self.focus_drag_3d.take().is_some() {
            session.dispatch(ViewerCommand::CancelFocusRoiDraft);
            session.dispatch(ViewerCommand::SetInteracting(false));
            changed = true;
        }
        self.roi_hover_handle = None;
        self.focus_hover_3d = None;
        changed
    }

    pub fn clear_all(&mut self) {
        self.ctrl_press_latched = false;
        self.esc_canceled_primary = false;
        self.esc_canceled_secondary = false;
        self.primary_drag_moved = false;
        self.pending_p0 = None;
        self.roi_gesture = None;
        self.focus_drag_2d = None;
        self.focus_drag_3d = None;
        self.focus_hover_3d = None;
        self.roi_hover_handle = None;
        self.plot_hover_world = None;
    }

    pub fn clear_latches_if_released(&mut self, primary_down: bool, secondary_down: bool) {
        if !primary_down {
            self.ctrl_press_latched = false;
            self.esc_canceled_primary = false;
            self.primary_drag_moved = false;
        }
        if !secondary_down {
            self.esc_canceled_secondary = false;
        }
    }
}
