use crate::camera::{CameraView, SlicePlane};
use crate::params::{ChannelAppearance, ClipBounds, Filtering, PickResult, finite_or};
use crate::picking_volume::{VolumePickQuery, pick_volume_ray_cached};
use m4d_format::{BRICK_CORE_DIM, BrickData, BrickKey, Manifest, PackageReader, physical_to_voxel};
use std::collections::HashMap;

pub fn pick_slice_voxel(
    reader: &PackageReader,
    plane: &SlicePlane,
    px: f64,
    py: f64,
    timepoint: u32,
    appearances: &[ChannelAppearance],
) -> PickResult {
    let mut cache: HashMap<BrickKey, BrickData> = HashMap::new();
    pick_slice_voxel_cached(
        reader.manifest(),
        plane,
        [px, py],
        timepoint,
        appearances,
        |t, c, xyz| read_brick_voxel(reader, &mut cache, t, c, 0, xyz),
    )
}

pub fn pick_slice_voxel_cached(
    manifest: &Manifest,
    plane: &SlicePlane,
    pixel: [f64; 2],
    timepoint: u32,
    appearances: &[ChannelAppearance],
    mut sample_voxel: impl FnMut(u32, u32, [u32; 3]) -> Option<f32>,
) -> PickResult {
    let world = plane.pixel_to_world(pixel[0], pixel[1]);
    let voxel = physical_to_voxel(manifest, world);
    let vx = voxel.x.floor() as i64;
    let vy = voxel.y.floor() as i64;
    let vz = voxel.z.floor() as i64;
    if vx < 0
        || vy < 0
        || vz < 0
        || vx >= i64::from(manifest.dimensions_xyz[0])
        || vy >= i64::from(manifest.dimensions_xyz[1])
        || vz >= i64::from(manifest.dimensions_xyz[2])
    {
        return PickResult::default();
    }
    let xyz = [vx as u32, vy as u32, vz as u32];
    let mut best_channel = 0u32;
    let mut best_raw = 0.0f32;
    let mut best_score = -1.0f32;
    let mut channel_values = vec![f32::NAN; appearances.len()];
    let max_value = f32::from(manifest.intensity_type.max_value());
    for (c, app) in appearances.iter().enumerate() {
        if !app.visible {
            continue;
        }
        let Some(raw) = sample_voxel(timepoint, c as u32, xyz) else {
            continue;
        };
        channel_values[c] = raw;
        let score =
            map_intensity_cpu(raw, app, max_value) * finite_or(app.opacity, 0.0).clamp(0.0, 1.0);
        if score > best_score {
            best_score = score;
            best_channel = c as u32;
            best_raw = raw;
        }
    }
    PickResult {
        hit: true,
        world_pos: world,
        voxel_pos: voxel,
        winning_channel: best_channel,
        raw_value: best_raw,
        surface_normal: None,
        channel_values,
    }
}

pub fn pick_volume_ray(
    reader: &PackageReader,
    view: &CameraView,
    pixel: [f64; 2],
    timepoint: u32,
    lod: u32,
    clip: &ClipBounds,
    appearances: &[ChannelAppearance],
) -> PickResult {
    let mut cache: HashMap<BrickKey, BrickData> = HashMap::new();
    let query = VolumePickQuery {
        view,
        pixel,
        timepoint,
        lod,
        filtering: Filtering::Trilinear,
        clip,
        clip_plane: None,
        appearances,
        pick_labels: false,
        section_planes: &[],
    };
    pick_volume_ray_cached(
        reader.manifest(),
        &query,
        |t, c, l, lxyz| read_brick_voxel(reader, &mut cache, t, c, l, lxyz),
        |_| 0,
    )
}

pub(crate) fn map_intensity_cpu(raw: f32, app: &ChannelAppearance, max_value: f32) -> f32 {
    if !raw.is_finite() {
        return 0.0;
    }
    let valid_max = if max_value.is_finite() && max_value > 1e-12 {
        max_value
    } else {
        1.0
    };
    let inv_max = 1.0 / valid_max;
    let lo = finite_or(app.window_low, 0.0) * inv_max;
    let hi = finite_or(app.window_high, valid_max) * inv_max;
    let span = (hi - lo).max(1e-6);
    let mut t = ((raw * inv_max - lo) / span).clamp(0.0, 1.0);
    if app.invert {
        t = 1.0 - t;
    }
    if t <= 0.0 {
        return 0.0;
    }
    let g = finite_or(app.gamma, 1.0).clamp(0.05, 20.0);
    if (g - 1.0).abs() > 1e-4 {
        t.powf(1.0 / g)
    } else {
        t
    }
}

fn read_brick_voxel(
    reader: &PackageReader,
    cache: &mut HashMap<BrickKey, BrickData>,
    t: u32,
    c: u32,
    lod: u32,
    xyz: [u32; 3],
) -> Option<f32> {
    let key = BrickKey {
        t,
        c,
        lod,
        bx: xyz[0] / BRICK_CORE_DIM,
        by: xyz[1] / BRICK_CORE_DIM,
        bz: xyz[2] / BRICK_CORE_DIM,
    };
    let cx = xyz[0] % BRICK_CORE_DIM;
    let cy = xyz[1] % BRICK_CORE_DIM;
    let cz = xyz[2] % BRICK_CORE_DIM;
    let lx = cx as usize + 1;
    let ly = cy as usize + 1;
    let lz = cz as usize + 1;
    let idx = (lz * 66 + ly) * 66 + lx;
    let entry = match cache.entry(key) {
        std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
        std::collections::hash_map::Entry::Vacant(v) => match reader.read_brick(key) {
            Ok(data) => v.insert(data),
            Err(_) => return None,
        },
    };
    if !entry.is_core_voxel_valid(cx, cy, cz) {
        return None;
    }
    match entry {
        BrickData::Void => None,
        BrickData::Constant(v) => Some(f32::from(*v)),
        BrickData::U8 { voxels, .. } => Some(f32::from(voxels[idx])),
        BrickData::U16 { voxels, .. } => Some(f32::from(voxels[idx])),
    }
}
