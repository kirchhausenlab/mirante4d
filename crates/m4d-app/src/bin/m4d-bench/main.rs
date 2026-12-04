mod bench_io_ann;
mod bench_render;
mod bench_vr;
mod stats;
mod synthetic;

use m4d_render::GpuContext;
use stats::{BenchEntry, BenchReport, compare_against_baseline, detect_git_sha, read_rss_mib};
use std::path::PathBuf;
use synthetic::SyntheticBenchSuite;

const USAGE: &str = "\
Usage: m4d-bench [OPTIONS] [DATASET.m4d ...]

Options:
  --suite                  Run built-in deterministic synthetic suite (default if no paths)
  --filter <SUBSTR>        Run only benchmarks whose category or name contains <SUBSTR>
  --zoom <FACTOR>          3D camera zoom factor (> 0.0, default 1.0)
  --stereo                 Benchmark VR stereo pipeline on custom dataset paths
  --eye-size <PX>          VR eye size in pixels (256..=2048, default 1024)
  --foveation <strong|off> Foveation mode for --stereo custom path runs (default strong)
  --json <PATH>            Write structured JSON benchmark report
  --compare <PATH>         Compare results against a baseline JSON report
  --threshold <PCT>        Regression threshold percentage for --compare (default 10.0)
  --rebuild-cache          Regenerate cached synthetic datasets
  -h, --help               Show this help message";

struct CliArgs {
    paths: Vec<PathBuf>,
    zoom_factor: f64,
    stereo_mode: bool,
    foveated: bool,
    eye_size: u32,
    filter: Option<String>,
    json_out: Option<PathBuf>,
    compare_path: Option<PathBuf>,
    threshold_pct: f64,
    rebuild_cache: bool,
}

impl CliArgs {
    fn parse() -> Result<Self, String> {
        let mut out = Self {
            paths: Vec::new(),
            zoom_factor: 1.0,
            stereo_mode: false,
            foveated: true,
            eye_size: 1024,
            filter: None,
            json_out: None,
            compare_path: None,
            threshold_pct: 10.0,
            rebuild_cache: false,
        };
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            let s = arg.to_string_lossy();
            match s.as_ref() {
                "-h" | "--help" => {
                    println!("{USAGE}");
                    std::process::exit(0);
                }
                "--suite" => {}
                "--rebuild-cache" => out.rebuild_cache = true,
                "--zoom" => {
                    let v = args.next().ok_or("--zoom requires a numeric argument")?;
                    let z: f64 = v
                        .to_string_lossy()
                        .parse()
                        .map_err(|_| format!("invalid --zoom value: {}", v.to_string_lossy()))?;
                    if !z.is_finite() || z <= 0.0 {
                        return Err(format!("--zoom must be finite and > 0, got {z}"));
                    }
                    out.zoom_factor = z;
                }
                "--stereo" => out.stereo_mode = true,
                "--eye-size" => {
                    let v = args
                        .next()
                        .ok_or("--eye-size requires an integer argument")?;
                    let sz: u32 = v.to_string_lossy().parse().map_err(|_| {
                        format!("invalid --eye-size value: {}", v.to_string_lossy())
                    })?;
                    if !(256..=2048).contains(&sz) {
                        return Err(format!("--eye-size must be in 256..=2048, got {sz}"));
                    }
                    out.eye_size = sz;
                }
                "--foveation" => {
                    let v = args
                        .next()
                        .ok_or("--foveation requires `strong` or `off`")?;
                    match v.to_string_lossy().as_ref() {
                        "strong" | "on" => out.foveated = true,
                        "off" => out.foveated = false,
                        other => {
                            return Err(format!(
                                "invalid --foveation value `{other}` (expected `strong` or `off`)"
                            ));
                        }
                    }
                }
                "--filter" => {
                    let v = args.next().ok_or("--filter requires a substring")?;
                    out.filter = Some(v.to_string_lossy().into_owned());
                }
                "--json" => {
                    let v = args.next().ok_or("--json requires a file path")?;
                    out.json_out = Some(PathBuf::from(v));
                }
                "--compare" => {
                    let v = args.next().ok_or("--compare requires a baseline path")?;
                    out.compare_path = Some(PathBuf::from(v));
                }
                "--threshold" => {
                    let v = args.next().ok_or("--threshold requires a percentage")?;
                    let t: f64 = v.to_string_lossy().parse().map_err(|_| {
                        format!("invalid --threshold value: {}", v.to_string_lossy())
                    })?;
                    if !t.is_finite() || t <= 0.0 {
                        return Err(format!("--threshold must be finite and > 0, got {t}"));
                    }
                    out.threshold_pct = t;
                }
                unknown if unknown.starts_with('-') => {
                    return Err(format!("unknown option `{unknown}`\n\n{USAGE}"));
                }
                _ => out.paths.push(PathBuf::from(arg)),
            }
        }
        Ok(out)
    }
}

fn main() {
    let cli = match CliArgs::parse() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    let filter = cli.filter.as_deref();
    let gpu = GpuContext::new_headless().expect("headless GPU");
    println!(
        "GPU: {} ({:?}) | timestamp_query={}",
        gpu.capabilities.adapter_name,
        gpu.capabilities.backend,
        gpu.capabilities.supports_timestamp_query
    );

    let mut entries: Vec<BenchEntry> = Vec::new();
    if cli.paths.is_empty() {
        let suite = SyntheticBenchSuite::ensure_cached(cli.rebuild_cache);
        entries.extend(bench_io_ann::bench_packaging(&suite.source_ome_tif, filter));
        entries.extend(bench_io_ann::bench_brick_io(
            &gpu,
            &suite.dense_256_2ch,
            filter,
        ));
        entries.extend(bench_render::bench_2d_slices(
            &gpu,
            &suite.dense_256_2ch,
            filter,
        ));
        entries.extend(bench_render::bench_3d_modes_and_hover(
            &gpu,
            &suite.dense_256_2ch,
            cli.zoom_factor,
            filter,
        ));
        entries.extend(bench_render::bench_playback_4d(
            &gpu,
            &suite.series_4d_128,
            filter,
        ));
        entries.extend(bench_vr::bench_vr_stereo(
            &gpu,
            &suite.dense_256_2ch,
            cli.eye_size,
            false,
            filter,
        ));
        entries.extend(bench_vr::bench_vr_stereo(
            &gpu,
            &suite.dense_256_2ch,
            cli.eye_size,
            true,
            filter,
        ));
        entries.extend(bench_io_ann::bench_annotations(
            &suite.dense_256_2ch,
            filter,
        ));
    } else {
        for p in &cli.paths {
            if cli.stereo_mode {
                entries.extend(bench_vr::bench_vr_stereo(
                    &gpu,
                    p,
                    cli.eye_size,
                    cli.foveated,
                    filter,
                ));
            } else {
                entries.extend(bench_render::bench_2d_slices(&gpu, p, filter));
                entries.extend(bench_render::bench_3d_modes_and_hover(
                    &gpu,
                    p,
                    cli.zoom_factor,
                    filter,
                ));
                entries.extend(bench_render::bench_playback_4d(&gpu, p, filter));
            }
        }
    }

    if entries.is_empty() {
        eprintln!("No benchmarks matched filter {:?}", cli.filter);
        std::process::exit(2);
    }

    let report = BenchReport {
        gpu_adapter: gpu.capabilities.adapter_name.clone(),
        gpu_backend: format!("{:?}", gpu.capabilities.backend),
        supports_timestamp_query: gpu.capabilities.supports_timestamp_query,
        git_sha: detect_git_sha(),
        rss_mib: read_rss_mib(),
        entries,
    };
    println!("Process RSS: {:.1} MiB", report.rss_mib);

    if let Some(ref json_path) = cli.json_out {
        if let Some(parent) = json_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).unwrap();
        }
        let body = serde_json::to_string_pretty(&report).unwrap() + "\n";
        std::fs::write(json_path, body).unwrap();
        println!("Wrote JSON report to {}", json_path.display());
    }

    if let Some(ref baseline_path) = cli.compare_path {
        match compare_against_baseline(
            baseline_path,
            &report,
            cli.threshold_pct,
            cli.filter.is_some(),
        ) {
            Ok(true) => {}
            Ok(false) => std::process::exit(1),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }
}
