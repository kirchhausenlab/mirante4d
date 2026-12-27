use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::Path;

pub fn should_update_goldens() -> bool {
    matches!(
        std::env::var("M4D_UPDATE_GOLDENS").as_deref(),
        Ok("1" | "true" | "TRUE" | "yes")
    )
}

pub fn assert_golden_bytes(golden_path: &Path, actual: &[u8]) {
    if should_update_goldens() {
        if let Some(parent) = golden_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(golden_path, actual).unwrap();
        return;
    }
    let expected = fs::read(golden_path).unwrap_or_else(|e| {
        panic!(
            "missing golden file {} ({e}); run with M4D_UPDATE_GOLDENS=1 to generate",
            golden_path.display()
        )
    });
    assert_eq!(
        actual,
        expected.as_slice(),
        "binary golden mismatch at {} (actual {} B vs expected {} B); run M4D_UPDATE_GOLDENS=1 if intentional",
        golden_path.display(),
        actual.len(),
        expected.len()
    );
}

pub fn assert_golden_text(golden_path: &Path, actual: &str) {
    assert_golden_bytes(golden_path, actual.as_bytes());
}

pub fn write_rgba8_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let file = File::create(path).unwrap();
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(rgba).unwrap();
}

pub fn read_rgba8_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = File::open(path).unwrap_or_else(|e| {
        panic!(
            "missing golden PNG {} ({e}); run with M4D_UPDATE_GOLDENS=1 to generate",
            path.display()
        )
    });
    let decoder = png::Decoder::new(BufReader::new(file));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    (info.width, info.height, buf)
}

#[derive(Debug, Clone, Copy)]
pub struct GoldenTolerance {
    pub max_channel_diff: u8,
    pub max_outlier_pixels: usize,
    pub max_rmse: f64,
}

pub fn check_golden_png(
    golden_path: &Path,
    diff_dir: &Path,
    width: u32,
    height: u32,
    actual_rgba: &[u8],
    tol: GoldenTolerance,
) -> Result<(), String> {
    assert_eq!(actual_rgba.len(), (width * height * 4) as usize);
    if should_update_goldens() {
        write_rgba8_png(golden_path, width, height, actual_rgba);
        return Ok(());
    }
    let (exp_w, exp_h, expected) = read_rgba8_png(golden_path);
    assert_eq!(
        (width, height),
        (exp_w, exp_h),
        "golden PNG dimension mismatch at {}",
        golden_path.display()
    );

    let mut max_diff = 0u8;
    let mut outlier_pixels = 0usize;
    let mut worst_pixel = (0u32, 0u32);
    let mut sum_sq = 0.0f64;
    let mut diff_img = vec![0u8; actual_rgba.len()];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            let mut px_max = 0u8;
            for c in 0..4 {
                let d = actual_rgba[idx + c].abs_diff(expected[idx + c]);
                sum_sq += f64::from(d) * f64::from(d);
                if d > px_max {
                    px_max = d;
                }
                if d > max_diff {
                    max_diff = d;
                    worst_pixel = (x, y);
                }
            }
            if px_max > tol.max_channel_diff {
                outlier_pixels += 1;
            }
            let amp = px_max.saturating_mul(16);
            diff_img[idx] = amp;
            diff_img[idx + 1] = if px_max > tol.max_channel_diff {
                0
            } else {
                amp
            };
            diff_img[idx + 2] = 0;
            diff_img[idx + 3] = 255;
        }
    }
    let rmse = (sum_sq / (actual_rgba.len() as f64)).sqrt();
    if outlier_pixels > tol.max_outlier_pixels || rmse > tol.max_rmse {
        let stem = golden_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("golden");
        let actual_path = diff_dir.join(format!("{stem}.actual.png"));
        let diff_path = diff_dir.join(format!("{stem}.diff.png"));
        write_rgba8_png(&actual_path, width, height, actual_rgba);
        write_rgba8_png(&diff_path, width, height, &diff_img);
        return Err(format!(
            "golden PNG mismatch at {}: outliers={outlier_pixels} (limit {}), max_diff={max_diff} (limit {}) at {:?}, rmse={rmse:.3} (limit {:.3}); wrote {} and {}",
            golden_path.display(),
            tol.max_outlier_pixels,
            tol.max_channel_diff,
            worst_pixel,
            tol.max_rmse,
            actual_path.display(),
            diff_path.display()
        ));
    }
    Ok(())
}

pub fn assert_golden_png(
    golden_path: &Path,
    diff_dir: &Path,
    width: u32,
    height: u32,
    actual_rgba: &[u8],
    tol: GoldenTolerance,
) {
    if let Err(msg) = check_golden_png(golden_path, diff_dir, width, height, actual_rgba, tol) {
        panic!("{msg}");
    }
}
