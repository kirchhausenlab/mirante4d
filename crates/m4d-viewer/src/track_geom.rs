use glam::DVec3;
use m4d_annotations::{TrackRecord, TracksStore};
use m4d_render::{CameraView, OverlayLine, SlicePlane, TrackSphereInstance};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct TrackOverlay2D {
    pub track_id: u32,
    pub color_srgb: [f32; 3],
    pub trail_px: Vec<[f32; 2]>,
    pub past_centroids_px: Vec<[f32; 2]>,
    pub current_px: Option<[f32; 2]>,
    pub current_radius_px: f32,
    pub line_width: f32,
    pub is_selected: bool,
}

pub fn project_world_to_slice(plane: &SlicePlane, world: DVec3) -> ([f32; 2], f64) {
    let rel = world - plane.origin_world;
    let u = rel.dot(plane.u_axis);
    let v = rel.dot(plane.v_axis);
    let dist = rel.dot(plane.normal()).abs();
    let w = f64::from(plane.viewport[0].max(1));
    let h = f64::from(plane.viewport[1].max(1));
    let px = ((u / plane.half_extent_uv[0]) * 0.5 + 0.5) * w;
    let py = ((v / plane.half_extent_uv[1]) * 0.5 + 0.5) * h;
    ([px as f32, py as f32], dist)
}

pub fn build_track_geometry_3d(
    tracks: &TracksStore,
    current_t: u32,
    selected_track_id: Option<u32>,
    pulse_phase_secs: f32,
    drag_override: Option<(u32, u32, DVec3)>,
) -> (Vec<OverlayLine>, Vec<TrackSphereInstance>) {
    let Ok(channels) = tracks.list_channels() else {
        return (Vec::new(), Vec::new());
    };
    let mut lines = Vec::new();
    let mut spheres = Vec::new();
    let pulse = 1.0 + 0.18 * (pulse_phase_secs * 5.0).sin();

    for ch in channels {
        if !ch.visible {
            continue;
        }
        let Ok(track_list) = tracks.list_tracks(ch.id) else {
            continue;
        };
        let track_map: HashMap<u32, TrackRecord> =
            track_list.into_iter().map(|t| (t.id, t)).collect();
        let Ok(points) = tracks.points_for_channel(ch.id) else {
            continue;
        };
        let min_t = if ch.all_past {
            0
        } else {
            current_t.saturating_sub(ch.trail_length)
        };
        let mut by_track: HashMap<u32, Vec<(u32, DVec3)>> = HashMap::new();
        for p in points {
            if p.t > current_t || p.t < min_t {
                continue;
            }
            let Some(tr) = track_map.get(&p.track_id) else {
                continue;
            };
            if !tr.visible {
                continue;
            }
            let pos = if let Some((dtid, drag_t, dpos)) = drag_override
                && p.t == drag_t
                && dtid == p.track_id
            {
                dpos
            } else {
                DVec3::new(p.x, p.y, p.z)
            };
            let col = if ch.override_color {
                ch.color_srgb
            } else {
                tr.color_override.unwrap_or(ch.color_srgb)
            };
            let is_sel = selected_track_id == Some(p.track_id);
            let base_r = ch.point_radius.max(0.25);
            if p.t == current_t {
                spheres.push(TrackSphereInstance {
                    center_world: pos,
                    radius_world: if is_sel { base_r * pulse } else { base_r },
                    color_srgb: col,
                    pick_id: p.track_id,
                });
            } else if ch.show_past_centroids {
                spheres.push(TrackSphereInstance {
                    center_world: pos,
                    radius_world: base_r * 0.55,
                    color_srgb: col,
                    pick_id: p.track_id,
                });
            }
            by_track.entry(p.track_id).or_default().push((p.t, pos));
        }
        for (tid, mut pts) in by_track {
            pts.sort_by_key(|(t, _)| *t);
            let col = if ch.override_color {
                ch.color_srgb
            } else {
                track_map
                    .get(&tid)
                    .and_then(|tr| tr.color_override)
                    .unwrap_or(ch.color_srgb)
            };
            for win in pts.windows(2) {
                lines.push(OverlayLine {
                    start_world: win[0].1,
                    end_world: win[1].1,
                    color_srgb: col,
                });
            }
        }
    }
    (lines, spheres)
}

pub fn build_track_overlay_2d(
    tracks: &TracksStore,
    plane: &SlicePlane,
    current_t: u32,
    selected_track_id: Option<u32>,
    pulse_phase_secs: f32,
    drag_override: Option<(u32, u32, DVec3)>,
) -> Vec<TrackOverlay2D> {
    let Ok(channels) = tracks.list_channels() else {
        return Vec::new();
    };
    let um_per_px = plane.micrometers_per_pixel().max(1e-6);
    let pulse = 1.0 + 0.22 * (pulse_phase_secs * 5.0).sin();
    let mut out = Vec::new();

    for ch in channels {
        if !ch.visible {
            continue;
        }
        let Ok(track_list) = tracks.list_tracks(ch.id) else {
            continue;
        };
        let track_map: HashMap<u32, TrackRecord> =
            track_list.into_iter().map(|t| (t.id, t)).collect();
        let Ok(points) = tracks.points_for_channel(ch.id) else {
            continue;
        };
        let min_t = if ch.all_past {
            0
        } else {
            current_t.saturating_sub(ch.trail_length)
        };
        let mut by_track: HashMap<u32, Vec<(u32, DVec3)>> = HashMap::new();
        for p in points {
            if p.t > current_t || p.t < min_t {
                continue;
            }
            if !track_map.get(&p.track_id).is_some_and(|tr| tr.visible) {
                continue;
            }
            let pos = if let Some((dtid, drag_t, dpos)) = drag_override
                && p.t == drag_t
                && dtid == p.track_id
            {
                dpos
            } else {
                DVec3::new(p.x, p.y, p.z)
            };
            by_track.entry(p.track_id).or_default().push((p.t, pos));
        }

        let slab_half = (f64::from(ch.point_radius.max(0.5)) * 2.5).max(um_per_px * 6.0);
        for (tid, mut pts) in by_track {
            pts.sort_by_key(|(t, _)| *t);
            let col = if ch.override_color {
                ch.color_srgb
            } else {
                track_map
                    .get(&tid)
                    .and_then(|tr| tr.color_override)
                    .unwrap_or(ch.color_srgb)
            };
            let is_sel = selected_track_id == Some(tid);
            let mut trail_px = Vec::with_capacity(pts.len());
            let mut past_centroids_px = Vec::new();
            let mut current_px = None;
            let mut any_near = false;
            for &(t, pos) in &pts {
                let (px, dist) = project_world_to_slice(plane, pos);
                if dist <= slab_half {
                    any_near = true;
                }
                trail_px.push(px);
                if t == current_t {
                    if dist <= slab_half {
                        current_px = Some(px);
                    }
                } else if ch.show_past_centroids && dist <= slab_half {
                    past_centroids_px.push(px);
                }
            }
            if !any_near {
                continue;
            }
            let base_r_px = ((f64::from(ch.point_radius) / um_per_px) as f32).clamp(3.0, 24.0);
            out.push(TrackOverlay2D {
                track_id: tid,
                color_srgb: col,
                trail_px,
                past_centroids_px,
                current_px,
                current_radius_px: if is_sel { base_r_px * pulse } else { base_r_px },
                line_width: ch.line_width.clamp(0.5, 6.0),
                is_selected: is_sel,
            });
        }
    }
    out
}

pub fn pick_track_2d(
    tracks: &TracksStore,
    plane: &SlicePlane,
    px: f64,
    py: f64,
    current_t: u32,
) -> Option<(u32, u32)> {
    let overlays = build_track_overlay_2d(tracks, plane, current_t, None, 0.0, None);
    let mut best: Option<(u32, f64)> = None;
    for ov in overlays {
        if let Some([cx, cy]) = ov.current_px {
            let d = ((f64::from(cx) - px).powi(2) + (f64::from(cy) - py).powi(2)).sqrt();
            let hit_r = f64::from(ov.current_radius_px).max(8.0) + 4.0;
            if d <= hit_r && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((ov.track_id, d));
            }
        }
    }
    let tid = best?.0;
    let ch_id = tracks.get_track(tid).ok()??.channel_id;
    Some((ch_id, tid))
}

pub fn pick_track_3d(
    tracks: &TracksStore,
    view: &CameraView,
    px: f64,
    py: f64,
    current_t: u32,
) -> Option<(u32, u32)> {
    let (_, spheres) = build_track_geometry_3d(tracks, current_t, None, 0.0, None);
    let (ro_rel, rd_f32) = view.pixel_ray_camera_relative(px, py);
    let ro = view.eye_world + ro_rel.as_dvec3();
    let rd = rd_f32.as_dvec3().normalize();
    let mut best: Option<(u32, f64)> = None;
    for sp in spheres {
        let oc = ro - sp.center_world;
        let b = oc.dot(rd);
        let r = f64::from(sp.radius_world).max(0.4) * 1.25;
        let c = oc.dot(oc) - r * r;
        let disc = b * b - c;
        if disc >= 0.0 {
            let t_hit = -b - disc.sqrt();
            if t_hit > 0.0 && best.is_none_or(|(_, bt)| t_hit < bt) {
                best = Some((sp.pick_id, t_hit));
            }
        }
    }
    let tid = best?.0;
    let ch_id = tracks.get_track(tid).ok()??.channel_id;
    Some((ch_id, tid))
}
