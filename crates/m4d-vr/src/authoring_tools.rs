use crate::authoring::VrAuthoringStepInput;
use crate::authoring_hover::{find_nearest_editable_track, resolve_fill_source_channel};
use crate::rig::DatasetRig;
use glam::DVec3;
use m4d_render::RenderMode;
use m4d_viewer::{FillSeedRequest, SegToolKind, TrackToolKind, ViewerSession};
use std::sync::Arc;

pub(crate) struct SegTriggerOutcome {
    pub mutated: bool,
    pub stroke_started: Option<(u32, u32)>,
}

pub(crate) struct TrackTriggerOutcome {
    pub mutated: bool,
    pub drag_started: Option<(u32, u32, u32)>,
}

pub(crate) fn handle_seg_trigger(
    session: &mut ViewerSession,
    tool: SegToolKind,
    t: u32,
    voxel_f64: [f64; 3],
    voxel_u32: [u32; 3],
    input: &VrAuthoringStepInput<'_>,
) -> SegTriggerOutcome {
    match tool {
        SegToolKind::PaintBrush | SegToolKind::EraseBrush => {
            let erase = tool == SegToolKind::EraseBrush;
            if session
                .annotations_mut()
                .begin_seg_stroke_3d_sphere(t, voxel_f64, erase)
                .is_ok()
                && session.annotations().active_seg_stroke_panel().is_some()
            {
                session.mark_all_dirty();
                return SegTriggerOutcome {
                    mutated: true,
                    stroke_started: Some((t, input.rig.placement_seq())),
                };
            }
            SegTriggerOutcome {
                mutated: false,
                stroke_started: None,
            }
        }
        SegToolKind::PaintFill => {
            let source_channel = resolve_fill_source_channel(session);
            let max_val = f32::from(session.manifest().intensity_type.max_value());
            let iso_range = session
                .state()
                .channels
                .get(source_channel as usize)
                .filter(|c| c.mode == RenderMode::Iso)
                .map(|c| {
                    let lo = c.iso_low.round().clamp(0.0, max_val);
                    let hi = c.iso_high.round().clamp(lo, max_val);
                    [lo, hi]
                });
            let displayed_scale = session
                .manifest()
                .levels
                .get(input.volume_lod as usize)
                .map(|l| f64::from(l.scale_xyz[0].max(l.scale_xyz[1]).max(l.scale_xyz[2])))
                .unwrap_or_else(|| f64::from(1u32 << input.volume_lod.min(16)));
            let reader = Arc::clone(session.reader());
            let req = FillSeedRequest {
                source_channel,
                t,
                voxel: voxel_u32,
                iso_range,
                seed_ray_voxel: None,
                displayed_scale,
            };
            let started = session.annotations_mut().start_fill_at(reader, &req);
            if started {
                session.mark_all_dirty();
            }
            SegTriggerOutcome {
                mutated: started,
                stroke_started: None,
            }
        }
        SegToolKind::EraseFill => {
            let erased = session
                .annotations_mut()
                .erase_component_at(t, voxel_u32)
                .unwrap_or(0);
            if erased > 0 {
                session.mark_all_dirty();
                SegTriggerOutcome {
                    mutated: true,
                    stroke_started: None,
                }
            } else {
                SegTriggerOutcome {
                    mutated: false,
                    stroke_started: None,
                }
            }
        }
        SegToolKind::PickLabel => {
            let picked = session
                .annotations_mut()
                .pick_label_at(t, voxel_u32)
                .unwrap_or(0);
            SegTriggerOutcome {
                mutated: picked != 0,
                stroke_started: None,
            }
        }
        SegToolKind::ExpandShrink => {
            if session.annotations().is_seg_job_running()
                || session.annotations().expand_shrink_voxels == 0
            {
                return SegTriggerOutcome {
                    mutated: false,
                    stroke_started: None,
                };
            }
            let picked = session
                .annotations_mut()
                .pick_label_at(t, voxel_u32)
                .unwrap_or(0);
            let started = picked != 0
                && session
                    .annotations_mut()
                    .start_expand_shrink(t)
                    .unwrap_or(false);
            if started {
                session.mark_all_dirty();
            }
            SegTriggerOutcome {
                mutated: started,
                stroke_started: None,
            }
        }
    }
}

pub(crate) fn handle_track_trigger(
    session: &mut ViewerSession,
    tool: TrackToolKind,
    ch_id: u32,
    t: u32,
    tip_ds: DVec3,
    rig: &DatasetRig,
) -> TrackTriggerOutcome {
    match tool {
        TrackToolKind::Place => {
            let ann = session.annotations_mut();
            let current_active = ann.active_track_id;
            let Some(tracks) = ann.tracks_mut() else {
                return TrackTriggerOutcome {
                    mutated: false,
                    drag_started: None,
                };
            };
            let existing = current_active
                .and_then(|tid| tracks.get_track(tid).ok().flatten())
                .filter(|tr| tr.channel_id == ch_id && !tr.locked)
                .map(|tr| tr.id);
            let (track_id, created) = match existing {
                Some(tid) => (tid, false),
                None => match tracks.create_track(ch_id, None, None) {
                    Ok(tr) => (tr.id, true),
                    Err(_) => {
                        return TrackTriggerOutcome {
                            mutated: false,
                            drag_started: None,
                        };
                    }
                },
            };
            let ok = tracks
                .set_point(track_id, t, [tip_ds.x, tip_ds.y, tip_ds.z])
                .is_ok();
            if created {
                ann.active_track_id = Some(track_id);
            }
            if ok {
                session.mark_all_dirty();
            }
            TrackTriggerOutcome {
                mutated: ok,
                drag_started: None,
            }
        }
        TrackToolKind::Edit => {
            let Some(tid) = find_nearest_editable_track(session, ch_id, t, tip_ds, rig) else {
                return TrackTriggerOutcome {
                    mutated: false,
                    drag_started: None,
                };
            };
            let ann = session.annotations_mut();
            ann.active_track_id = Some(tid);
            ann.drag_track_override = Some((tid, t, tip_ds));
            session.mark_all_dirty();
            TrackTriggerOutcome {
                mutated: true,
                drag_started: Some((tid, t, rig.placement_seq())),
            }
        }
        TrackToolKind::Erase => {
            let Some(tid) = find_nearest_editable_track(session, ch_id, t, tip_ds, rig) else {
                return TrackTriggerOutcome {
                    mutated: false,
                    drag_started: None,
                };
            };
            let ok = session
                .annotations_mut()
                .tracks_mut()
                .is_some_and(|tracks| tracks.delete_point(tid, t).is_ok());
            if ok {
                session.mark_all_dirty();
            }
            TrackTriggerOutcome {
                mutated: ok,
                drag_started: None,
            }
        }
    }
}
