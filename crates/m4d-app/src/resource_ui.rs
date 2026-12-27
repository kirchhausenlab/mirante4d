use crate::icons::{Icon, icon_button};
use crate::theme::{UiPalette, section_heading};
use egui::{Color32, CornerRadius, Rect, RichText, Vec2};
use m4d_format::telemetry::{GpuMemoryInfo, SystemTelemetry};
use m4d_viewer::MemoryBudgets;

#[derive(Debug, Clone, Copy)]
pub struct ResourceViewData {
    pub telemetry: SystemTelemetry,
    pub budgets: MemoryBudgets,
    pub app_ram_cache_bytes: u64,
    pub app_vram_atlas_bytes: u64,
    pub app_vram_allocator_bytes: Option<u64>,
    pub detected_vram: Option<GpuMemoryInfo>,
}

pub(crate) fn resources_popup_id() -> egui::Id {
    egui::Id::unique("app-resources-popover")
}

pub(crate) fn memory_popup_id() -> egui::Id {
    egui::Id::unique("app-memory-popover")
}

pub fn show_resource_popover_button(
    ui: &mut egui::Ui,
    popup_id: egui::Id,
    data: &ResourceViewData,
    size: f32,
) -> bool {
    let is_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let resp = icon_button(
        ui,
        Icon::Activity,
        size,
        is_open,
        true,
        "System & app resources",
    );
    egui::Popup::from_toggle_button_response(&resp)
        .id(popup_id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(276.0);
            section_heading(ui, "Resources");
            ui.add_space(4.0);
            show_resource_usage_block(ui, data);
        });
    egui::Popup::is_id_open(ui.ctx(), popup_id)
}

pub fn show_resource_usage_block(ui: &mut egui::Ui, data: &ResourceViewData) {
    let pal = UiPalette::from_visuals(ui.visuals());
    let t = data.telemetry;

    let app_vram = data
        .app_vram_allocator_bytes
        .map_or(data.app_vram_atlas_bytes, |alloc| {
            alloc.max(data.app_vram_atlas_bytes)
        });
    let vram_budget = data.budgets.vram_bytes.max(1);

    draw_metric_row(
        ui,
        &pal,
        "App VRAM",
        &format!(
            "{} / {}",
            format_bytes(app_vram),
            format_bytes(data.budgets.vram_bytes)
        ),
        (app_vram as f32 / vram_budget as f32).clamp(0.0, 1.0),
    );

    let gpu_total = t
        .gpu_vram_total_bytes
        .filter(|&v| v > 0)
        .or_else(|| data.detected_vram.map(|v| v.total_bytes).filter(|&v| v > 0));
    let gpu_used = t
        .gpu_vram_used_bytes
        .or_else(|| data.detected_vram.and_then(|v| v.used_bytes));
    if let Some(total_vram) = gpu_total {
        if let Some(used_vram) = gpu_used {
            let free_vram = total_vram.saturating_sub(used_vram);
            draw_metric_row(
                ui,
                &pal,
                "GPU VRAM",
                &format!(
                    "{} / {} ({} free)",
                    format_bytes(used_vram),
                    format_bytes(total_vram),
                    format_bytes(free_vram)
                ),
                (used_vram as f32 / total_vram as f32).clamp(0.0, 1.0),
            );
        } else {
            draw_value_row(ui, &pal, "GPU VRAM", &format_bytes(total_vram));
        }
    }

    if let Some(gpu_pct) = t.gpu_utilization_percent {
        draw_metric_row(
            ui,
            &pal,
            "GPU",
            &format!("{gpu_pct:.0}%"),
            (gpu_pct / 100.0).clamp(0.0, 1.0),
        );
    }

    ui.add_space(4.0);
    let ram_budget = data.budgets.ram_bytes.max(1);
    draw_metric_row(
        ui,
        &pal,
        "App RAM",
        &format!(
            "{} (cache {} / {})",
            format_bytes(t.app_ram_rss_bytes),
            format_bytes(data.app_ram_cache_bytes),
            format_bytes(data.budgets.ram_bytes)
        ),
        (data.app_ram_cache_bytes as f32 / ram_budget as f32).clamp(0.0, 1.0),
    );

    if t.system_ram_total_bytes > 0 {
        draw_metric_row(
            ui,
            &pal,
            "System RAM",
            &format!(
                "{} / {} ({} avail)",
                format_bytes(t.system_ram_used_bytes),
                format_bytes(t.system_ram_total_bytes),
                format_bytes(t.system_ram_available_bytes)
            ),
            (t.system_ram_used_bytes as f32 / t.system_ram_total_bytes as f32).clamp(0.0, 1.0),
        );
    }

    ui.add_space(4.0);
    draw_metric_row(
        ui,
        &pal,
        "App CPU",
        &format!("{:.1}%", t.app_cpu_percent),
        (t.app_cpu_percent / 100.0).clamp(0.0, 1.0),
    );
    draw_metric_row(
        ui,
        &pal,
        "System CPU",
        &format!("{:.1}%", t.system_cpu_percent),
        (t.system_cpu_percent / 100.0).clamp(0.0, 1.0),
    );
}

fn draw_value_row(ui: &mut egui::Ui, pal: &UiPalette, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.5).color(pal.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .monospace()
                    .size(11.0)
                    .color(pal.text_primary),
            );
        });
    });
}

fn draw_metric_row(ui: &mut egui::Ui, pal: &UiPalette, label: &str, value: &str, frac: f32) {
    draw_value_row(ui, pal, label, value);
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 4.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), pal.control);
    let fill_w = (rect.width() * frac.clamp(0.0, 1.0)).max(0.0);
    if fill_w > 0.5 {
        let fill_col = if frac >= 0.90 {
            pal.error
        } else if frac >= 0.75 {
            pal.warn
        } else {
            bar_accent(pal)
        };
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
        ui.painter()
            .rect_filled(fill_rect, CornerRadius::same(2), fill_col);
    }
    ui.add_space(3.0);
}

fn bar_accent(pal: &UiPalette) -> Color32 {
    pal.indicator
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
