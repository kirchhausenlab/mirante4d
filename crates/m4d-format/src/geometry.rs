use crate::manifest::{BRICK_CORE_DIM, Manifest};
use glam::DVec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BrickKey {
    pub t: u32,
    pub c: u32,
    pub lod: u32,
    pub bx: u32,
    pub by: u32,
    pub bz: u32,
}

impl BrickKey {
    pub fn linear_index(self, grid_xyz: [u32; 3]) -> u64 {
        let gx = u64::from(grid_xyz[0]);
        let gy = u64::from(grid_xyz[1]);
        u64::from(self.bx) + gx * (u64::from(self.by) + gy * u64::from(self.bz))
    }
}

pub fn dataset_physical_extent(manifest: &Manifest) -> DVec3 {
    let s = manifest.effective_spacing_micrometers();
    DVec3::new(
        f64::from(manifest.dimensions_xyz[0]) * s[0],
        f64::from(manifest.dimensions_xyz[1]) * s[1],
        f64::from(manifest.dimensions_xyz[2]) * s[2],
    )
}

pub fn dataset_physical_center(manifest: &Manifest) -> DVec3 {
    dataset_physical_extent(manifest) * 0.5
}

pub fn voxel_to_physical(manifest: &Manifest, voxel: DVec3) -> DVec3 {
    let s = manifest.effective_spacing_micrometers();
    DVec3::new(voxel.x * s[0], voxel.y * s[1], voxel.z * s[2])
}

pub fn physical_to_voxel(manifest: &Manifest, physical: DVec3) -> DVec3 {
    let s = manifest.effective_spacing_micrometers();
    DVec3::new(physical.x / s[0], physical.y / s[1], physical.z / s[2])
}

pub fn brick_physical_bounds(manifest: &Manifest, key: BrickKey) -> (DVec3, DVec3) {
    let level = &manifest.levels[key.lod as usize];
    let ls = manifest.level_spacing_micrometers(key.lod as usize);
    let extent = dataset_physical_extent(manifest);
    let min_x = f64::from(key.bx) * f64::from(BRICK_CORE_DIM) * ls[0];
    let min_y = f64::from(key.by) * f64::from(BRICK_CORE_DIM) * ls[1];
    let min_z = f64::from(key.bz) * f64::from(BRICK_CORE_DIM) * ls[2];
    let max_x = (f64::from(key.bx + 1) * f64::from(BRICK_CORE_DIM) * ls[0]).min(extent.x);
    let max_y = (f64::from(key.by + 1) * f64::from(BRICK_CORE_DIM) * ls[1]).min(extent.y);
    let max_z = (f64::from(key.bz + 1) * f64::from(BRICK_CORE_DIM) * ls[2]).min(extent.z);
    let _ = level;
    (
        DVec3::new(min_x, min_y, min_z),
        DVec3::new(max_x, max_y, max_z),
    )
}
