use crate::error::AnnotationError;
use m4d_format::{BRICK_CORE_DIM, BrickData, BrickKey, PackageReader};
use std::collections::{HashMap, VecDeque};

pub(crate) struct BrickLru {
    entries: HashMap<BrickKey, (BrickData, u64)>,
    order: VecDeque<(BrickKey, u64)>,
    tick: u64,
    limit: usize,
    hot: Option<(BrickKey, BrickData)>,
}

impl BrickLru {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            tick: 0,
            limit: limit.max(8),
            hot: None,
        }
    }

    pub(crate) fn get_brick(
        &mut self,
        reader: &PackageReader,
        key: BrickKey,
    ) -> Result<&BrickData, AnnotationError> {
        let hit_hot = self.hot.as_ref().is_some_and(|(hk, _)| *hk == key);
        if !hit_hot {
            if let Some((prev_k, prev_d)) = self.hot.take() {
                self.put_lru(prev_k, prev_d);
            }
            let data = if let Some((cached, _)) = self.entries.remove(&key) {
                cached
            } else {
                reader.read_brick(key)?
            };
            self.hot = Some((key, data));
        }
        Ok(&self.hot.as_ref().unwrap().1)
    }

    pub(crate) fn sample_u16(
        &mut self,
        reader: &PackageReader,
        t: u32,
        c: u32,
        x: u32,
        y: u32,
        z: u32,
    ) -> Result<Option<u16>, AnnotationError> {
        let key = BrickKey {
            t,
            c,
            lod: 0,
            bx: x / BRICK_CORE_DIM,
            by: y / BRICK_CORE_DIM,
            bz: z / BRICK_CORE_DIM,
        };
        let cx = x % BRICK_CORE_DIM;
        let cy = y % BRICK_CORE_DIM;
        let cz = z % BRICK_CORE_DIM;
        let lx = cx as usize + 1;
        let ly = cy as usize + 1;
        let lz = cz as usize + 1;
        let idx = (lz * 66 + ly) * 66 + lx;
        let data = self.get_brick(reader, key)?;
        if !data.is_core_voxel_valid(cx, cy, cz) {
            return Ok(None);
        }
        Ok(match data {
            BrickData::Void => None,
            BrickData::Constant(v) => Some(*v),
            BrickData::U8 { voxels, .. } => Some(u16::from(voxels[idx])),
            BrickData::U16 { voxels, .. } => Some(voxels[idx]),
        })
    }

    fn put_lru(&mut self, key: BrickKey, data: BrickData) {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        self.entries.insert(key, (data, tick));
        self.order.push_back((key, tick));
        while self.entries.len() > self.limit {
            let Some((old_k, old_t)) = self.order.pop_front() else {
                break;
            };
            if self.entries.get(&old_k).is_some_and(|(_, t)| *t == old_t) {
                self.entries.remove(&old_k);
            }
        }
    }
}

pub(crate) struct IsoSeedQuery {
    pub t: u32,
    pub source_channel: u32,
    pub origin: [f64; 3],
    pub dir: [f64; 3],
    pub dims: [u32; 3],
    pub lo: u16,
    pub hi: u16,
    pub max_dist: f64,
}

pub(crate) fn find_iso_seed_forward_dda(
    brick_cache: &mut BrickLru,
    reader: &PackageReader,
    query: &IsoSeedQuery,
) -> Result<Option<[u32; 3]>, AnnotationError> {
    if query.dims[0] == 0 || query.dims[1] == 0 || query.dims[2] == 0 {
        return Ok(None);
    }
    let dir = query.dir;
    let origin = query.origin;
    if !origin.iter().all(|v| v.is_finite()) || !dir.iter().all(|v| v.is_finite()) {
        return Ok(None);
    }
    let max_dir = dir[0].abs().max(dir[1].abs()).max(dir[2].abs());
    if max_dir <= 1e-12 || !query.max_dist.is_finite() || query.max_dist < 0.0 {
        return Ok(None);
    }
    let sd = [dir[0] / max_dir, dir[1] / max_dir, dir[2] / max_dir];
    let len = (sd[0] * sd[0] + sd[1] * sd[1] + sd[2] * sd[2]).sqrt();
    let u = [sd[0] / len, sd[1] / len, sd[2] / len];

    let mut t_enter = 0.0_f64;
    let mut t_exit = query.max_dist;
    for a in 0..3 {
        let hi = f64::from(query.dims[a]);
        if u[a].abs() <= 1e-12 {
            if origin[a] < 0.0 || origin[a] >= hi {
                return Ok(None);
            }
        } else {
            let t0 = -origin[a] / u[a];
            let t1 = (hi - origin[a]) / u[a];
            t_enter = t_enter.max(t0.min(t1));
            t_exit = t_exit.min(t0.max(t1));
        }
    }
    if !t_enter.is_finite() || !t_exit.is_finite() || t_enter > t_exit {
        return Ok(None);
    }

    let start = [
        origin[0] + u[0] * t_enter,
        origin[1] + u[1] * t_enter,
        origin[2] + u[2] * t_enter,
    ];
    let remaining = t_exit - t_enter;
    let [nx, ny, nz] = [
        i64::from(query.dims[0]),
        i64::from(query.dims[1]),
        i64::from(query.dims[2]),
    ];
    let mut cell = [
        (start[0].floor() as i64).clamp(0, nx - 1),
        (start[1].floor() as i64).clamp(0, ny - 1),
        (start[2].floor() as i64).clamp(0, nz - 1),
    ];
    let mut step = [0i64; 3];
    let mut t_delta = [f64::INFINITY; 3];
    let mut t_max = [f64::INFINITY; 3];
    for a in 0..3 {
        if u[a] > 1e-12 {
            step[a] = 1;
            t_delta[a] = 1.0 / u[a];
            t_max[a] = ((cell[a] as f64 + 1.0) - start[a]) / u[a];
        } else if u[a] < -1e-12 {
            step[a] = -1;
            t_delta[a] = -1.0 / u[a];
            t_max[a] = (start[a] - cell[a] as f64) / (-u[a]);
        }
    }

    loop {
        if cell[0] < 0
            || cell[1] < 0
            || cell[2] < 0
            || cell[0] >= nx
            || cell[1] >= ny
            || cell[2] >= nz
        {
            break;
        }
        if let Some(v) = brick_cache.sample_u16(
            reader,
            query.t,
            query.source_channel,
            cell[0] as u32,
            cell[1] as u32,
            cell[2] as u32,
        )? && v >= query.lo
            && v <= query.hi
        {
            return Ok(Some([cell[0] as u32, cell[1] as u32, cell[2] as u32]));
        }
        let axis = if t_max[0] <= t_max[1] && t_max[0] <= t_max[2] {
            0
        } else if t_max[1] <= t_max[2] {
            1
        } else {
            2
        };
        let next_t = t_max[axis];
        if !next_t.is_finite() || next_t > remaining {
            break;
        }
        cell[axis] += step[axis];
        t_max[axis] += t_delta[axis];
    }
    Ok(None)
}
