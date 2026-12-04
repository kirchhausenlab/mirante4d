use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatencyStats {
    pub count: usize,
    pub min_ms: f64,
    pub p50_ms: f64,
    pub mean_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub fps: f64,
}

impl LatencyStats {
    pub fn from_samples(samples_ms: &[f64]) -> Self {
        if samples_ms.is_empty() {
            return Self {
                count: 0,
                min_ms: 0.0,
                p50_ms: 0.0,
                mean_ms: 0.0,
                p95_ms: 0.0,
                p99_ms: 0.0,
                max_ms: 0.0,
                fps: 0.0,
            };
        }
        let mut sorted = samples_ms.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let count = sorted.len();
        let mean_ms = sorted.iter().sum::<f64>() / (count as f64);
        let p50_ms = percentile(&sorted, 0.50);
        let p95_ms = percentile(&sorted, 0.95);
        let p99_ms = percentile(&sorted, 0.99);
        let min_ms = sorted[0];
        let max_ms = sorted[count - 1];
        let fps = if mean_ms > 1e-6 {
            1000.0 / mean_ms
        } else {
            0.0
        };
        Self {
            count,
            min_ms,
            p50_ms,
            mean_ms,
            p95_ms,
            p99_ms,
            max_ms,
            fps,
        }
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.len() == 1 {
        return sorted[0];
    }
    let idx = p.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        let frac = idx - (lo as f64);
        sorted[lo] * (1.0 - frac) + sorted[hi] * frac
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuPassStats {
    pub pass: String,
    pub stats: LatencyStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchEntry {
    pub name: String,
    pub category: String,
    pub unit: String,
    pub lower_is_better: bool,
    pub value: f64,
    pub wall: Option<LatencyStats>,
    pub gpu_passes: Vec<GpuPassStats>,
    pub extra: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchReport {
    pub gpu_adapter: String,
    pub gpu_backend: String,
    pub supports_timestamp_query: bool,
    pub git_sha: String,
    pub rss_mib: f64,
    pub entries: Vec<BenchEntry>,
}

pub fn entry_matches(filter: Option<&str>, category: &str, name: &str) -> bool {
    let Some(f) = filter else {
        return true;
    };
    category.contains(f) || name.contains(f)
}

pub fn read_rss_mib() -> f64 {
    let Ok(text) = std::fs::read_to_string("/proc/self/status") else {
        return 0.0;
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: f64 = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.0);
            return kb / 1024.0;
        }
    }
    0.0
}

pub fn detect_git_sha() -> String {
    std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

pub fn print_entry(entry: &BenchEntry) {
    let mut parts = vec![format!(
        "{:<32} {:>9.2} {}",
        entry.name, entry.value, entry.unit
    )];
    if let Some(ref w) = entry.wall {
        parts.push(format!(
            "wall p50={:.2}ms p95={:.2}ms p99={:.2}ms ({:.1} FPS)",
            w.p50_ms, w.p95_ms, w.p99_ms, w.fps
        ));
    }
    if !entry.gpu_passes.is_empty() {
        let gpu_str = entry
            .gpu_passes
            .iter()
            .map(|p| {
                format!(
                    "{}={:.2}ms(p95={:.2})",
                    p.pass, p.stats.p50_ms, p.stats.p95_ms
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        parts.push(format!("gpu[{gpu_str}]"));
    }
    for (k, v) in &entry.extra {
        parts.push(format!("{k}={v:.2}"));
    }
    println!("{}", parts.join("  |  "));
}

pub fn compare_against_baseline(
    baseline_path: &Path,
    current: &BenchReport,
    threshold_pct: f64,
    filtered: bool,
) -> Result<bool, String> {
    let text = std::fs::read_to_string(baseline_path)
        .map_err(|e| format!("failed to read baseline {}: {e}", baseline_path.display()))?;
    let baseline: BenchReport = serde_json::from_str(&text)
        .map_err(|e| format!("invalid baseline JSON {}: {e}", baseline_path.display()))?;

    if baseline.gpu_adapter != current.gpu_adapter || baseline.gpu_backend != current.gpu_backend {
        eprintln!(
            "WARNING: adapter/backend mismatch: baseline={} ({}) vs current={} ({})",
            baseline.gpu_adapter, baseline.gpu_backend, current.gpu_adapter, current.gpu_backend
        );
    }

    let base_map: BTreeMap<&str, &BenchEntry> = baseline
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e))
        .collect();
    let seen: BTreeSet<&str> = current.entries.iter().map(|e| e.name.as_str()).collect();

    println!(
        "\nComparison vs baseline ({}, git={}): threshold={threshold_pct:.1}%",
        baseline.gpu_adapter, baseline.git_sha
    );
    println!(
        "{:<32} {:>12} {:>12} {:>10} {:>10}",
        "Benchmark", "Baseline", "Current", "Delta", "Status"
    );
    println!("{}", "-".repeat(82));

    let mut all_ok = true;
    for cur in &current.entries {
        let Some(base) = base_map.get(cur.name.as_str()) else {
            println!(
                "{:<32} {:>12} {:>10.2} {} {:>10} {:>10}",
                cur.name, "n/a", cur.value, cur.unit, "-", "NEW"
            );
            continue;
        };
        if base.unit != cur.unit || base.lower_is_better != cur.lower_is_better {
            return Err(format!(
                "incompatible baseline schema for `{}`: baseline=({}, lower_is_better={}) vs current=({}, lower_is_better={})",
                cur.name, base.unit, base.lower_is_better, cur.unit, cur.lower_is_better
            ));
        }
        if base.value.abs() < 1e-9 {
            println!(
                "{:<32} {:>10.2} {} {:>10.2} {} {:>10} {:>10}",
                cur.name, base.value, base.unit, cur.value, cur.unit, "n/a", "ZERO_BASE"
            );
            continue;
        }
        let delta_pct = ((cur.value - base.value) / base.value) * 100.0;
        let regressed = if cur.lower_is_better {
            delta_pct > threshold_pct
        } else {
            delta_pct < -threshold_pct
        };
        let improved = if cur.lower_is_better {
            delta_pct < -threshold_pct
        } else {
            delta_pct > threshold_pct
        };
        let status = if regressed {
            all_ok = false;
            "REGRESS"
        } else if improved {
            "IMPROVED"
        } else {
            "OK"
        };
        println!(
            "{:<32} {:>10.2} {} {:>10.2} {} {:>+9.1}% {:>10}",
            cur.name, base.value, base.unit, cur.value, cur.unit, delta_pct, status
        );
    }

    if !filtered {
        for base in &baseline.entries {
            if !seen.contains(base.name.as_str()) {
                println!(
                    "{:<32} {:>10.2} {} {:>12} {:>10} {:>10}",
                    base.name, base.value, base.unit, "missing", "-", "MISSING"
                );
            }
        }
    }
    Ok(all_ok)
}
