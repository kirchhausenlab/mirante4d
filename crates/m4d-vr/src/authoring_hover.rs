use crate::input::active_annotation_color_srgb;
use crate::rig::DatasetRig;
use glam::DVec3;
use m4d_render::HoverAid;
use m4d_viewer::{ActiveTool, DEFAULT_ACTIVE_ROI_COLOR, SegToolKind, TrackToolKind, ViewerSession};

pub(crate) fn build_authoring_hover(
    session: &ViewerSession,
    rig: &DatasetRig,
    tip_ds: DVec3,
    synchronized: bool,
    over_roi_handle: bool,
) -> Option<HoverAid> {
    let ann = session.annotations();
    let sp = session.manifest().effective_spacing_micrometers();
    let min_sp = sp[0].min(sp[1]).min(sp[2]).max(1e-6);
    let dim_scale = if synchronized { 1.0 } else { 0.4 };

    if over_roi_handle {
        return Some(HoverAid {
            world_pos: tip_ds,
            radius_world: (0.012 * rig.um_per_meter()).max(min_sp),
            color_srgb: [0.3 * dim_scale, 0.95 * dim_scale, 1.0 * dim_scale],
            tangent_normal: None,
        });
    }

    match session.state().active_tool {
        ActiveTool::Seg(seg_tool) => {
            let (radius_world, base_col) = match seg_tool {
                SegToolKind::PaintBrush => {
                    let r = if ann.brush_physical {
                        ann.brush_radius
                    } else {
                        ann.brush_radius * min_sp
                    };
                    let col = active_annotation_color_srgb(session).unwrap_or([0.2, 0.95, 0.45]);
                    (r.max(min_sp * 0.5), col)
                }
                SegToolKind::EraseBrush => {
                    let r = if ann.brush_physical {
                        ann.brush_radius
                    } else {
                        ann.brush_radius * min_sp
                    };
                    (r.max(min_sp * 0.5), [1.0, 0.35, 0.30])
                }
                SegToolKind::PaintFill => {
                    let r = (2.0 * min_sp).max(0.008 * rig.um_per_meter());
                    let col = active_annotation_color_srgb(session).unwrap_or([0.2, 0.95, 0.45]);
                    (r, col)
                }
                SegToolKind::EraseFill => {
                    let r = (2.0 * min_sp).max(0.008 * rig.um_per_meter());
                    (r, [1.0, 0.35, 0.30])
                }
                SegToolKind::PickLabel => {
                    let r = (1.5 * min_sp).max(0.007 * rig.um_per_meter());
                    (r, [0.35, 0.85, 1.0])
                }
                SegToolKind::ExpandShrink => return None,
            };
            Some(HoverAid {
                world_pos: tip_ds,
                radius_world,
                color_srgb: [
                    base_col[0] * dim_scale,
                    base_col[1] * dim_scale,
                    base_col[2] * dim_scale,
                ],
                tangent_normal: None,
            })
        }
        ActiveTool::Track(tr_tool) => {
            let base_col = match tr_tool {
                TrackToolKind::Place | TrackToolKind::Edit => {
                    active_annotation_color_srgb(session).unwrap_or([1.0, 0.85, 0.25])
                }
                TrackToolKind::Erase => [1.0, 0.35, 0.30],
            };
            let point_radius = ann
                .active_track_channel
                .and_then(|ch_id| {
                    ann.tracks()
                        .and_then(|t| t.list_channels().ok())
                        .and_then(|list| list.into_iter().find(|c| c.id == ch_id))
                })
                .map(|c| f64::from(c.point_radius.max(0.5)))
                .unwrap_or(1.5);
            Some(HoverAid {
                world_pos: tip_ds,
                radius_world: point_radius,
                color_srgb: [
                    base_col[0] * dim_scale,
                    base_col[1] * dim_scale,
                    base_col[2] * dim_scale,
                ],
                tangent_normal: None,
            })
        }
        ActiveTool::Roi(_) => Some(HoverAid {
            world_pos: tip_ds,
            radius_world: (0.009 * rig.um_per_meter()).max(min_sp * 0.5),
            color_srgb: [
                DEFAULT_ACTIVE_ROI_COLOR[0] * dim_scale,
                DEFAULT_ACTIVE_ROI_COLOR[1] * dim_scale,
                DEFAULT_ACTIVE_ROI_COLOR[2] * dim_scale,
            ],
            tangent_normal: None,
        }),
        ActiveTool::Hand | ActiveTool::FocusBox => None,
    }
}

pub(crate) fn world_to_voxel_f64(manifest: &m4d_format::Manifest, world_um: DVec3) -> [f64; 3] {
    let sp = manifest.effective_spacing_micrometers();
    [
        world_um.x / sp[0].max(1e-9),
        world_um.y / sp[1].max(1e-9),
        world_um.z / sp[2].max(1e-9),
    ]
}

pub(crate) fn voxel_f64_to_u32(dims: [u32; 3], voxel: [f64; 3]) -> [u32; 3] {
    let clamp_axis = |v: f64, dim: u32| -> u32 {
        let hi = dim.saturating_sub(1) as f64;
        v.floor().clamp(0.0, hi) as u32
    };
    [
        clamp_axis(voxel[0], dims[0]),
        clamp_axis(voxel[1], dims[1]),
        clamp_axis(voxel[2], dims[2]),
    ]
}

pub(crate) fn resolve_fill_source_channel(session: &ViewerSession) -> u32 {
    if let Some(ch) = session.annotations().fill_source_channel
        && ch < session.state().channels.len()
    {
        return ch as u32;
    }
    session
        .state()
        .channels
        .iter()
        .position(|c| c.visible)
        .unwrap_or(0) as u32
}

pub(crate) fn find_nearest_editable_track(
    session: &ViewerSession,
    ch_id: u32,
    t: u32,
    tip_ds: DVec3,
    rig: &DatasetRig,
) -> Option<u32> {
    let ann = session.annotations();
    let tracks = ann.tracks()?;
    let ch = tracks
        .list_channels()
        .ok()?
        .into_iter()
        .find(|c| c.id == ch_id)?;
    let threshold = (f64::from(ch.point_radius.max(0.5)) * 2.5).max(0.04 * rig.um_per_meter());
    let track_list = tracks.list_tracks(ch_id).ok()?;
    let points = tracks.points_for_channel(ch_id).ok()?;

    let mut best: Option<(u32, f64)> = None;
    for p in points {
        if p.t != t {
            continue;
        }
        let Some(tr) = track_list.iter().find(|tr| tr.id == p.track_id) else {
            continue;
        };
        if !tr.visible || tr.locked {
            continue;
        }
        let d = DVec3::new(p.x, p.y, p.z).distance(tip_ds);
        if d <= threshold && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((p.track_id, d));
        }
    }
    best.map(|(tid, _)| tid)
}
