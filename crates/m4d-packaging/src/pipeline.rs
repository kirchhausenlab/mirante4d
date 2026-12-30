use crate::background::BrickBackgroundMask;
use crate::calibration::{ChannelCalibration, calibrate_channels};
use crate::error::PackagingError;
use crate::hierarchy::{HierarchyBuildParams, build_volume_hierarchy};
use crate::pipeline_seg::{PackagedSegSpec, write_packaged_segmentation};
pub use crate::pipeline_types::{
    ChannelSourceConfig, ChannelSourceKind, PackagingConfig, PackagingOutput, PackagingPhase,
    PackagingProgress, PackagingWarning,
};
use crate::source::{SourceDataset, SourceInspection};
use crossbeam_channel::Sender;
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, ChannelInfo, FORMAT_VERSION, GlassReference, Manifest,
    PackageWriter, PackagedSegmentationInfo, compute_anisotropy_aware_levels,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use uuid::Uuid;

struct OpenedRow {
    dataset: SourceDataset,
    inspection: SourceInspection,
    cfg: ChannelSourceConfig,
}

struct IntensityEntry {
    row_idx: usize,
    sub_c: u32,
    label: String,
    source_type: String,
    cal: ChannelCalibration,
    remove_nonfinite: bool,
}

pub fn run_packaging(
    config: &PackagingConfig,
    cancel: &Arc<AtomicBool>,
    progress: Option<&Sender<PackagingProgress>>,
) -> Result<PackagingOutput, PackagingError> {
    let start_time = Instant::now();
    if config.dataset_name.trim().is_empty() {
        return Err(PackagingError::InvalidConfig(
            "dataset name is empty".into(),
        ));
    }
    if let Some(gr) = config.glass_reference
        && !gr.is_valid()
    {
        return Err(PackagingError::InvalidConfig(
            "glass reference angle must be finite and within -90..=90 degrees".into(),
        ));
    }
    if std::fs::symlink_metadata(&config.destination_path).is_ok() && !config.overwrite {
        return Err(PackagingError::InvalidConfig(format!(
            "destination already exists: {}",
            config.destination_path.display()
        )));
    }
    emit_progress(
        progress,
        PackagingPhase::Inspecting,
        0.0,
        0,
        1,
        start_time,
        "Inspecting sources",
    );

    let rows_cfg: Vec<ChannelSourceConfig> = if config.channels.is_empty() {
        vec![ChannelSourceConfig {
            source_paths: vec![config.source_path.clone()],
            label: String::new(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            background: config.background.clone(),
        }]
    } else {
        config.channels.clone()
    };

    let mut opened: Vec<OpenedRow> = Vec::with_capacity(rows_cfg.len());
    for rcfg in rows_cfg {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let (dataset, inspection) = SourceDataset::open_paths(&rcfg.source_paths)?;
        opened.push(OpenedRow {
            dataset,
            inspection,
            cfg: rcfg,
        });
    }

    let first_dims = opened[0].inspection.dimensions_xyz;
    if first_dims[0] == 0 || first_dims[1] == 0 || first_dims[2] == 0 {
        return Err(PackagingError::InvalidConfig(format!(
            "source dimensions must be non-zero, got {first_dims:?}"
        )));
    }
    let mut timepoint_count: Option<u32> = None;
    let mut detected_spacing = None;
    let mut detected_unit = None;
    let mut detected_dt = None;

    for row in &opened {
        if row.inspection.dimensions_xyz != first_dims {
            return Err(PackagingError::InvalidConfig(format!(
                "channel dimensions {:?} do not match {:?}",
                row.inspection.dimensions_xyz, first_dims
            )));
        }
        if row.inspection.timepoint_count == 0 {
            return Err(PackagingError::InvalidConfig(
                "channel timepoint count must be non-zero".into(),
            ));
        }
        let is_repeated_static_seg = row.cfg.kind == ChannelSourceKind::Segmentation
            && row.cfg.repeat_across_time
            && row.inspection.timepoint_count == 1;
        if !is_repeated_static_seg {
            match timepoint_count {
                None => timepoint_count = Some(row.inspection.timepoint_count),
                Some(expected) if row.inspection.timepoint_count != expected => {
                    return Err(PackagingError::InvalidConfig(format!(
                        "channel timepoint count {} does not match {expected}",
                        row.inspection.timepoint_count
                    )));
                }
                Some(_) => {}
            }
        }
        detected_spacing = detected_spacing.or(row.inspection.voxel_spacing_micrometers);
        detected_unit = detected_unit.or(row.inspection.preferred_physical_unit);
        detected_dt = detected_dt.or(row.inspection.time_step_seconds);
    }
    let timepoint_count = timepoint_count.unwrap_or(1);

    let spacing = config.voxel_spacing_micrometers.or(detected_spacing);
    let unit = config.preferred_physical_unit.or(detected_unit);
    let dt = config.time_step_seconds.or(detected_dt);
    let levels = compute_anisotropy_aware_levels(first_dims, spacing);

    emit_progress(
        progress,
        PackagingPhase::Calibrating,
        0.04,
        0,
        opened.len() as u64,
        start_time,
        "Building background masks",
    );

    let shared_owner_row = opened.iter().position(|r| {
        r.cfg.kind == ChannelSourceKind::Intensity && r.cfg.background.share_with_other_channels
    });
    let shared_mask: Option<BrickBackgroundMask> = if let Some(owner_idx) = shared_owner_row {
        Some(BrickBackgroundMask::build_for_volume(
            &opened[owner_idx].dataset,
            0,
            0,
            &opened[owner_idx].cfg.background,
            cancel,
        )?)
    } else {
        None
    };
    let shared_remove_nonfinite = shared_owner_row
        .map(|idx| opened[idx].cfg.background.remove_nonfinite)
        .unwrap_or(false);

    let mut row_masks: Vec<Vec<BrickBackgroundMask>> = Vec::with_capacity(opened.len());
    for row in &opened {
        if row.cfg.kind != ChannelSourceKind::Intensity || shared_mask.is_some() {
            row_masks.push(Vec::new());
            continue;
        }
        let mut ch_masks = Vec::with_capacity(row.inspection.channels.len());
        for sub_c in 0..row.inspection.channels.len() as u32 {
            ch_masks.push(BrickBackgroundMask::build_for_volume(
                &row.dataset,
                0,
                sub_c,
                &row.cfg.background,
                cancel,
            )?);
        }
        row_masks.push(ch_masks);
    }

    emit_progress(
        progress,
        PackagingPhase::Calibrating,
        0.08,
        0,
        opened.len() as u64,
        start_time,
        "Calibrating intensity channels",
    );

    let mut intensity_entries: Vec<IntensityEntry> = Vec::new();
    let mut seg_rows: Vec<(usize, u32, String)> = Vec::new();
    let mut warnings = Vec::new();
    let mut global_ch_idx = 0usize;

    for (row_idx, row) in opened.iter().enumerate() {
        match row.cfg.kind {
            ChannelSourceKind::Intensity => {
                let native_types: Vec<String> = row
                    .inspection
                    .channels
                    .iter()
                    .map(|c| c.source_type.clone())
                    .collect();
                let mask_refs: Vec<Option<&BrickBackgroundMask>> =
                    (0..row.inspection.channels.len())
                        .map(|sub_c| {
                            shared_mask
                                .as_ref()
                                .or_else(|| row_masks[row_idx].get(sub_c))
                        })
                        .collect();
                let cals = calibrate_channels(
                    &row.dataset,
                    config.target_intensity,
                    &native_types,
                    &mask_refs,
                    cancel,
                )?;
                let rem_nf = if shared_owner_row.is_some() {
                    shared_remove_nonfinite
                } else {
                    row.cfg.background.remove_nonfinite
                };
                for (sub_c, ch) in row.inspection.channels.iter().enumerate() {
                    let lbl = config
                        .channel_labels
                        .get(global_ch_idx)
                        .filter(|s| !s.trim().is_empty())
                        .cloned()
                        .or_else(|| {
                            if !row.cfg.label.trim().is_empty() {
                                if row.inspection.channels.len() == 1 {
                                    Some(row.cfg.label.trim().to_string())
                                } else {
                                    Some(format!("{} {}", row.cfg.label.trim(), sub_c + 1))
                                }
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| {
                            if ch.has_explicit_label {
                                ch.label.clone()
                            } else {
                                format!("Channel {}", global_ch_idx + 1)
                            }
                        });
                    let cal = cals[sub_c];
                    let span = cal.quant_max - cal.quant_min;
                    let step = span / f64::from(config.target_intensity.max_value()).max(1.0);
                    if !cal.identity
                        && matches!(ch.source_type.as_str(), "u16" | "i16")
                        && step > 1.0001
                    {
                        warnings.push(PackagingWarning::PoorQuantization {
                            channel: lbl.clone(),
                        });
                    }
                    intensity_entries.push(IntensityEntry {
                        row_idx,
                        sub_c: sub_c as u32,
                        label: lbl,
                        source_type: ch.source_type.clone(),
                        cal,
                        remove_nonfinite: rem_nf,
                    });
                    global_ch_idx += 1;
                }
            }
            ChannelSourceKind::Segmentation => {
                let row_ch_count = row.inspection.channels.len();
                let custom_lbl = row.cfg.label.trim();
                for (sub_c, ch) in row.inspection.channels.iter().enumerate() {
                    let lbl = if !custom_lbl.is_empty() {
                        if row_ch_count == 1 {
                            custom_lbl.to_string()
                        } else {
                            format!("{custom_lbl} {}", sub_c + 1)
                        }
                    } else if ch.has_explicit_label && !ch.label.trim().is_empty() {
                        ch.label.trim().to_string()
                    } else {
                        format!("Segmentation {}", seg_rows.len() + 1)
                    };
                    seg_rows.push((row_idx, sub_c as u32, lbl));
                }
            }
        }
    }

    if intensity_entries.is_empty() {
        return Err(PackagingError::InvalidConfig(
            "at least one intensity channel is required".into(),
        ));
    }

    let channels: Vec<ChannelInfo> = intensity_entries
        .iter()
        .map(|entry| ChannelInfo {
            label: entry.label.clone(),
            source_type: entry.source_type.clone(),
            package_range: [0, config.target_intensity.max_value()],
            source_range: [entry.cal.quant_min, entry.cal.quant_max],
            valid_observed_range: [entry.cal.observed_min, entry.cal.observed_max],
        })
        .collect();

    let packaged_segmentations: Vec<PackagedSegmentationInfo> = seg_rows
        .iter()
        .enumerate()
        .map(|(i, (_, _, lbl))| PackagedSegmentationInfo {
            label: lbl.clone(),
            relative_path: format!("labels/seg_{i}.sqlite"),
        })
        .collect();

    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: config.dataset_name.clone(),
        dataset_description: config.dataset_description.clone(),
        dimensions_xyz: first_dims,
        timepoint_count,
        voxel_spacing_micrometers: spacing,
        preferred_physical_unit: unit,
        time_step_seconds: dt,
        glass_reference: config.glass_reference.map(GlassReference::normalized),
        intensity_type: config.target_intensity,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: levels.clone(),
        channels,
        shard_count: 1,
        packaged_segmentations: packaged_segmentations.clone(),
    };

    let mut writer = PackageWriter::create(&config.destination_path, manifest)?;
    let empty_mask = BrickBackgroundMask::empty(first_dims);

    let total_vols =
        u64::from(timepoint_count) * (intensity_entries.len() as u64) + (seg_rows.len() as u64);
    let hist_len = config.target_intensity.histogram_bins();
    let mut global_histograms = vec![vec![0u64; hist_len]; intensity_entries.len()];
    let mut nonfinite_counts = vec![0u64; intensity_entries.len()];
    let mut used_mode_b = false;
    let mut done_vols = 0u64;

    for t in 0..timepoint_count {
        for (out_c, entry) in intensity_entries.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(PackagingError::Cancelled);
            }
            let frac = 0.15 + 0.80 * (done_vols as f32 / total_vols.max(1) as f32);
            emit_progress(
                progress,
                PackagingPhase::Building,
                frac,
                done_vols,
                total_vols,
                start_time,
                &format!("Building T{t}/C{out_c}"),
            );
            let bg_mask = shared_mask
                .as_ref()
                .or_else(|| row_masks[entry.row_idx].get(entry.sub_c as usize))
                .unwrap_or(&empty_mask);
            let stats = build_volume_hierarchy(
                &opened[entry.row_idx].dataset,
                &mut writer,
                &HierarchyBuildParams {
                    levels: &levels,
                    t,
                    src_c: entry.sub_c,
                    dst_c: out_c as u32,
                    cal: entry.cal,
                    target_type: config.target_intensity,
                    bg_mask,
                    remove_nonfinite: entry.remove_nonfinite,
                    ram_budget_bytes: config.ram_budget_bytes,
                    force_mode_b: config.force_mode_b,
                    zstd_level: config.zstd_level,
                    cancel,
                },
            )?;
            used_mode_b |= stats.used_mode_b;
            nonfinite_counts[out_c] += stats.nonfinite_replacements;
            for (dst, &cnt) in global_histograms[out_c].iter_mut().zip(&stats.histogram) {
                *dst += cnt;
            }
            done_vols += 1;
        }
    }

    for (out_c, &count) in nonfinite_counts.iter().enumerate() {
        if count > 0 {
            warnings.push(PackagingWarning::NonfiniteReplacements {
                channel: intensity_entries[out_c].label.clone(),
                count,
            });
        }
    }

    for (seg_idx, (r_idx, src_c, seg_label)) in seg_rows.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let frac = 0.15 + 0.80 * (done_vols as f32 / total_vols.max(1) as f32);
        emit_progress(
            progress,
            PackagingPhase::Building,
            frac,
            done_vols,
            total_vols,
            start_time,
            &format!("Packaging labels: {seg_label}"),
        );
        let db_path = writer
            .temp_dir()
            .join(&packaged_segmentations[seg_idx].relative_path);
        let discarded = write_packaged_segmentation(
            &opened[*r_idx].dataset,
            &PackagedSegSpec {
                db_path: &db_path,
                label_name: seg_label,
                src_c: *src_c,
                dims: first_dims,
                levels: &levels,
                target_timepoints: timepoint_count,
                repeat_across_time: opened[*r_idx].cfg.repeat_across_time,
                cancel,
            },
        )?;
        if discarded > 0 {
            warnings.push(PackagingWarning::DiscardedLabels {
                channel: seg_label.clone(),
                voxels: discarded,
            });
        }
        done_vols += 1;
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(PackagingError::Cancelled);
    }
    emit_progress(
        progress,
        PackagingPhase::Finalizing,
        0.97,
        done_vols,
        total_vols,
        start_time,
        "Publishing package",
    );
    let published = writer.finish(&global_histograms, config.overwrite)?;
    let reader = m4d_format::PackageReader::open(&published)?;
    let final_manifest = reader.manifest().clone();
    emit_progress(
        progress,
        PackagingPhase::Done,
        1.0,
        total_vols,
        total_vols,
        start_time,
        "Complete",
    );

    Ok(PackagingOutput {
        destination_path: published,
        manifest: final_manifest,
        used_mode_b,
        warnings,
    })
}

fn emit_progress(
    tx: Option<&Sender<PackagingProgress>>,
    phase: PackagingPhase,
    fraction: f32,
    completed: u64,
    total: u64,
    start_time: Instant,
    detail: &str,
) {
    if let Some(ch) = tx {
        let elapsed_secs = start_time.elapsed().as_secs_f64();
        let eta_secs = if completed > 0 && total > completed && elapsed_secs > 0.1 {
            Some(elapsed_secs * ((total - completed) as f64 / completed as f64))
        } else {
            None
        };
        let _ = ch.send(PackagingProgress {
            phase,
            fraction,
            completed,
            total,
            elapsed_secs,
            eta_secs,
            detail: detail.to_string(),
        });
    }
}
