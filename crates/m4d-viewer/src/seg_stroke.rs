use crate::state::PanelKind;
use glam::{DQuat, DVec3};
use m4d_annotations::{
    AnnotationError, BrushParams, BrushShape, LABEL_CHUNK_DIM, LabelChunkKey, SegmentationStore,
    stamp_brush_into_chunks,
};
use std::collections::{HashMap, HashSet};

pub(crate) struct ActiveSegStroke {
    pub panel: PanelKind,
    pub params: BrushParams,
    pub locked: HashSet<u16>,
    pub last_voxel: [f64; 3],
    pub touched_l0: HashMap<LabelChunkKey, Vec<u16>>,
    pub coarse_preview: HashMap<LabelChunkKey, Vec<u16>>,
    pub pending_gpu: HashMap<LabelChunkKey, Vec<u16>>,
}

impl ActiveSegStroke {
    pub fn begin(
        seg: &mut SegmentationStore,
        panel: PanelKind,
        params: BrushParams,
        voxel: [f64; 3],
    ) -> Result<Self, AnnotationError> {
        let locked = seg.locked_label_ids(params.channel_id)?;
        let mut stroke = Self {
            panel,
            params,
            locked,
            last_voxel: voxel,
            touched_l0: HashMap::new(),
            coarse_preview: HashMap::new(),
            pending_gpu: HashMap::new(),
        };
        stroke.stamp_points(seg, &[voxel])?;
        Ok(stroke)
    }

    pub fn move_to(
        &mut self,
        seg: &mut SegmentationStore,
        voxel: [f64; 3],
    ) -> Result<bool, AnnotationError> {
        let a = DVec3::from_array(self.last_voxel);
        let b = DVec3::from_array(voxel);
        let dist = a.distance(b);
        if dist < 0.2 {
            return Ok(false);
        }
        let min_r = if self.params.physical_radius {
            let max_sp = self.params.spacing_um[0]
                .max(self.params.spacing_um[1])
                .max(self.params.spacing_um[2])
                .max(1e-6);
            (self.params.radius_voxels / max_sp).max(0.5)
        } else {
            self.params.radius_voxels.max(0.5)
        };
        let step = (min_r * 0.35).clamp(0.5, 4.0);
        let count = ((dist / step).ceil() as usize).clamp(1, 256);
        let mut pts = Vec::with_capacity(count);
        for i in 1..=count {
            let f = (i as f64) / (count as f64);
            let p = a.lerp(b, f);
            pts.push([p.x, p.y, p.z]);
        }
        self.last_voxel = voxel;
        self.stamp_points(seg, &pts)
    }

    pub fn peek_voxel(&self, t: u32, channel: u32, voxel: [u32; 3]) -> Option<u16> {
        if self.params.t != t || self.params.channel_id != channel {
            return None;
        }
        let key = LabelChunkKey {
            channel,
            t,
            lod: 0,
            bx: voxel[0] / LABEL_CHUNK_DIM,
            by: voxel[1] / LABEL_CHUNK_DIM,
            bz: voxel[2] / LABEL_CHUNK_DIM,
        };
        let chunk = self.touched_l0.get(&key)?;
        let lx = (voxel[0] % LABEL_CHUNK_DIM) as usize;
        let ly = (voxel[1] % LABEL_CHUNK_DIM) as usize;
        let lz = (voxel[2] % LABEL_CHUNK_DIM) as usize;
        Some(chunk[(lz * 64 + ly) * 64 + lx])
    }

    fn stamp_points(
        &mut self,
        seg: &mut SegmentationStore,
        points: &[[f64; 3]],
    ) -> Result<bool, AnnotationError> {
        let dirty_l0 = stamp_brush_into_chunks(
            seg,
            &self.params,
            points,
            &self.locked,
            &mut self.touched_l0,
        )?;
        if dirty_l0.is_empty() {
            return Ok(false);
        }
        for key in &dirty_l0 {
            if let Some(vox) = self.touched_l0.get(key) {
                self.pending_gpu.insert(*key, vox.clone());
            }
        }
        let coarse = seg.compute_coarse_preview(&self.touched_l0, &dirty_l0)?;
        for (k, v) in coarse {
            self.coarse_preview.insert(k, v.clone());
            self.pending_gpu.insert(k, v);
        }
        Ok(true)
    }
}

pub(crate) fn choose_brush_shape(
    brush_3d: bool,
    panel: PanelKind,
    slice_rotation: DQuat,
    plane_normal: Option<DVec3>,
) -> BrushShape {
    if brush_3d {
        return BrushShape::Sphere3D;
    }
    if !panel.is_slice() {
        if let Some(n) = plane_normal {
            return BrushShape::DiskNormal([n.x, n.y, n.z]);
        }
        return BrushShape::Sphere3D;
    }
    let is_axis_aligned = slice_rotation.w.abs() > 0.999999;
    if is_axis_aligned {
        match panel {
            PanelKind::Xy => BrushShape::DiskXy,
            PanelKind::Xz => BrushShape::DiskXz,
            PanelKind::Yz => BrushShape::DiskYz,
            PanelKind::Volume3D => BrushShape::Sphere3D,
        }
    } else if let Some(n) = plane_normal {
        BrushShape::DiskNormal([n.x, n.y, n.z])
    } else {
        BrushShape::DiskXy
    }
}
