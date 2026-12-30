use crate::authoring_roi::{VrRoiHandle, apply_vr_roi_handle_drag};
use crate::rig::DatasetRig;
use crate::slice::VrSliceMode;
use glam::DVec3;
use m4d_annotations::{ALIGNED_AXIS_DOT_MIN, ActiveRoi};
use m4d_render::SlicePlane;
use m4d_viewer::{RoiDrawKind, RoiPlaneBasis, ViewerSession, build_roi_shape_from_points};

pub const VR_SLICE_SNAP_MARGIN_M: f64 = 0.02;

#[derive(Debug, Clone)]
pub struct VrRoiDragState {
    pub handle: VrRoiHandle,
    pub start_roi: ActiveRoi,
    pub start_tip_ds: DVec3,
    pub start_world: DVec3,
    pub rot_axis: DVec3,
    pub last_delta_rad: f64,
    pub radial_dir: DVec3,
    pub start_thickness: u32,
}

#[derive(Debug, Clone)]
pub struct VrRoiDrawState {
    pub kind: RoiDrawKind,
    pub start_tip_ds: DVec3,
    pub p0: DVec3,
    pub plane_basis: RoiPlaneBasis,
    pub prev_active: Option<ActiveRoi>,
}

#[derive(Debug, Clone)]
pub struct VrPendingRoiP0 {
    pub p0: DVec3,
    pub plane_basis: RoiPlaneBasis,
    pub prev_active: Option<ActiveRoi>,
}

#[derive(Debug, Clone, Copy)]
pub struct VrSliceSig {
    pub mode: VrSliceMode,
    pub origin_world: DVec3,
    pub normal: DVec3,
}

impl VrSliceSig {
    pub fn from_input(vr_slice: Option<(VrSliceMode, SlicePlane)>) -> Option<Self> {
        vr_slice.map(|(mode, plane)| Self {
            mode,
            origin_world: plane.origin_world,
            normal: plane.normal().normalize_or_zero(),
        })
    }

    pub fn differs_from(self, other: Self, sp: [f64; 3]) -> bool {
        if self.mode != other.mode {
            return true;
        }
        if self.normal.dot(other.normal).abs() <= ALIGNED_AXIS_DOT_MIN {
            return true;
        }
        let eps_plane = 0.5
            * sp.iter()
                .zip(self.normal.to_array())
                .map(|(s, ni)| s * ni.abs())
                .sum::<f64>();
        (other.origin_world - self.origin_world)
            .dot(self.normal)
            .abs()
            > eps_plane.max(1e-6)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VrSliceSnap {
    pub point_ds: DVec3,
    pub basis: RoiPlaneBasis,
    pub inside: bool,
}

pub fn snap_tip_to_vr_slice(
    tip_ds: DVec3,
    rig: &DatasetRig,
    vr_slice: Option<(VrSliceMode, SlicePlane)>,
) -> Option<VrSliceSnap> {
    let (mode, plane) = vr_slice?;
    let n = plane.normal().normalize_or_zero();
    let d = tip_ds - plane.origin_world;
    let dist_um = d.dot(n).abs();
    let proj = tip_ds - n * d.dot(n);
    let u = (proj - plane.origin_world).dot(plane.u_axis);
    let v = (proj - plane.origin_world).dot(plane.v_axis);
    let snap_um = VR_SLICE_SNAP_MARGIN_M * rig.um_per_meter().max(1e-9);
    let basis = RoiPlaneBasis::SlicePlane {
        origin: plane.origin_world,
        u_axis: plane.u_axis,
        v_axis: plane.v_axis,
        normal: n,
    };
    let inside = rig.point_inside_dataset(proj);
    match mode {
        VrSliceMode::SliceOnly => Some(VrSliceSnap {
            point_ds: proj,
            basis,
            inside,
        }),
        VrSliceMode::ClipAndSlice => {
            if dist_um <= snap_um
                && u.abs() <= plane.half_extent_uv[0] + snap_um
                && v.abs() <= plane.half_extent_uv[1] + snap_um
                && inside
            {
                Some(VrSliceSnap {
                    point_ds: proj,
                    basis,
                    inside: true,
                })
            } else {
                None
            }
        }
        VrSliceMode::Off | VrSliceMode::ClipOnly => None,
    }
}

pub fn project_point_onto_basis(p: DVec3, basis: RoiPlaneBasis) -> DVec3 {
    match basis {
        RoiPlaneBasis::Free3D => p,
        RoiPlaneBasis::SlicePlane { origin, normal, .. } => {
            let n = normal.normalize_or_zero();
            p - n * (p - origin).dot(n)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn step_active_roi_drag(
    drag: VrRoiDragState,
    invalid: bool,
    right_trigger: bool,
    tip_ds: DVec3,
    rig: &DatasetRig,
    dims: [u32; 3],
    sp: [f64; 3],
    session: &mut ViewerSession,
) -> (Option<VrRoiDragState>, bool) {
    if invalid {
        if let Some(store) = session.annotations_mut().rois_mut() {
            store.set_active_roi_live(Some(drag.start_roi));
        }
        session.mark_all_dirty();
        (None, true)
    } else if !right_trigger {
        let mut drag = drag;
        let final_shape = apply_vr_roi_handle_drag(&mut drag, tip_ds, rig, dims, sp);
        let mut after = drag.start_roi.clone();
        after.shape = final_shape;
        session
            .annotations_mut()
            .commit_active_roi_edit(Some(drag.start_roi), Some(after));
        session.mark_all_dirty();
        (None, true)
    } else {
        let mut drag = drag;
        let shape = apply_vr_roi_handle_drag(&mut drag, tip_ds, rig, dims, sp);
        session.annotations_mut().set_active_roi_shape_live(shape);
        session.mark_all_dirty();
        (Some(drag), false)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn step_active_roi_draw(
    draw: VrRoiDrawState,
    invalid: bool,
    right_trigger: bool,
    tip_ds: DVec3,
    rig: &DatasetRig,
    dims: [u32; 3],
    sp: [f64; 3],
    session: &mut ViewerSession,
    pending_p0: &mut Option<VrPendingRoiP0>,
) -> (Option<VrRoiDrawState>, bool) {
    let moved_m = tip_ds.distance(draw.start_tip_ds) / rig.um_per_meter().max(1e-9);
    let p1 = project_point_onto_basis(tip_ds, draw.plane_basis);
    if invalid {
        if let Some(store) = session.annotations_mut().rois_mut() {
            store.set_active_roi_live(draw.prev_active);
        }
        session.mark_all_dirty();
        (None, true)
    } else if !right_trigger {
        let committed = (moved_m >= 0.015)
            .then(|| {
                build_roi_shape_from_points(draw.kind, draw.p0, p1, draw.plane_basis, dims, sp)
            })
            .flatten();
        if let Some(shape) = committed {
            session.annotations_mut().commit_active_roi_edit(
                draw.prev_active,
                Some(ActiveRoi {
                    shape,
                    timepoint: None,
                    linked_saved_id: None,
                }),
            );
            *pending_p0 = None;
        } else {
            if let Some(store) = session.annotations_mut().rois_mut() {
                store.set_active_roi_live(draw.prev_active.clone());
            }
            *pending_p0 = Some(VrPendingRoiP0 {
                p0: draw.p0,
                plane_basis: draw.plane_basis,
                prev_active: draw.prev_active,
            });
        }
        session.mark_all_dirty();
        (None, true)
    } else {
        let mut mutated = false;
        if moved_m >= 0.015
            && let Some(shape) =
                build_roi_shape_from_points(draw.kind, draw.p0, p1, draw.plane_basis, dims, sp)
        {
            let had_active = session.annotations().active_roi().is_some();
            if let Some(store) = session.annotations_mut().rois_mut() {
                store.set_active_roi_live(Some(ActiveRoi {
                    shape,
                    timepoint: None,
                    linked_saved_id: None,
                }));
            }
            session.mark_all_dirty();
            mutated = !had_active;
        }
        (Some(draw), mutated)
    }
}
