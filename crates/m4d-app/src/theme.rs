use crate::config::ThemeMode;
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke,
    TextStyle, Visuals,
};
use std::sync::Arc;

const IBM_PLEX_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexSans-Regular.ttf");
const IBM_PLEX_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexSans-SemiBold.ttf");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiSurface {
    Desktop,
    Vr,
}

#[derive(Debug, Clone, Copy)]
pub struct UiPalette {
    pub dark: bool,
    pub background: Color32,
    pub surface: Color32,
    pub control: Color32,
    pub control_hover: Color32,
    pub highlight: Color32,
    pub highlight_hover: Color32,
    pub indicator: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub error: Color32,
    pub warn: Color32,
    pub success: Color32,
    pub slider_track: Color32,
    pub slider_fill: Color32,
    pub canvas_bg: Color32,
}

impl UiPalette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                dark: true,
                background: Color32::from_rgb(23, 25, 26),
                surface: Color32::from_rgb(34, 37, 38),
                control: Color32::from_rgb(44, 48, 50),
                control_hover: Color32::from_rgb(60, 67, 71),
                highlight: Color32::from_rgb(62, 74, 80),
                highlight_hover: Color32::from_rgb(75, 90, 98),
                indicator: Color32::from_rgb(169, 186, 194),
                border: Color32::from_rgb(66, 73, 77),
                border_strong: Color32::from_rgb(112, 123, 129),
                text_primary: Color32::from_rgb(230, 234, 236),
                text_secondary: Color32::from_rgb(173, 182, 187),
                text_muted: Color32::from_rgb(126, 136, 142),
                error: Color32::from_rgb(255, 180, 172),
                warn: Color32::from_rgb(236, 196, 108),
                success: Color32::from_rgb(138, 214, 162),
                slider_track: Color32::from_rgb(54, 60, 64),
                slider_fill: Color32::from_rgb(142, 162, 172),
                canvas_bg: Color32::from_rgb(12, 13, 14),
            },
            ThemeMode::Light => Self {
                dark: false,
                background: Color32::from_rgb(229, 231, 232),
                surface: Color32::from_rgb(240, 241, 242),
                control: Color32::from_rgb(250, 251, 251),
                control_hover: Color32::from_rgb(222, 228, 232),
                highlight: Color32::from_rgb(210, 219, 225),
                highlight_hover: Color32::from_rgb(193, 205, 214),
                indicator: Color32::from_rgb(82, 104, 115),
                border: Color32::from_rgb(184, 192, 196),
                border_strong: Color32::from_rgb(138, 148, 154),
                text_primary: Color32::from_rgb(34, 40, 44),
                text_secondary: Color32::from_rgb(82, 92, 98),
                text_muted: Color32::from_rgb(118, 128, 134),
                error: Color32::from_rgb(176, 48, 42),
                warn: Color32::from_rgb(166, 112, 20),
                success: Color32::from_rgb(40, 128, 72),
                slider_track: Color32::from_rgb(198, 204, 208),
                slider_fill: Color32::from_rgb(92, 114, 126),
                canvas_bg: Color32::from_rgb(16, 18, 20),
            },
        }
    }

    pub fn from_visuals(visuals: &Visuals) -> Self {
        if visuals.dark_mode {
            Self::for_mode(ThemeMode::Dark)
        } else {
            Self::for_mode(ThemeMode::Light)
        }
    }
}

pub fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn semibold_text(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, semibold_family()))
}

pub fn section_heading(ui: &mut egui::Ui, title: &str) {
    let pal = UiPalette::from_visuals(ui.visuals());
    ui.label(semibold_text(title, 13.0).color(pal.text_primary));
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "ibm_plex_regular".to_owned(),
        Arc::new(FontData::from_static(IBM_PLEX_REGULAR)),
    );
    fonts.font_data.insert(
        "ibm_plex_semibold".to_owned(),
        Arc::new(FontData::from_static(IBM_PLEX_SEMIBOLD)),
    );
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "ibm_plex_regular".to_owned());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .insert(0, "ibm_plex_regular".to_owned());
    fonts
        .families
        .entry(semibold_family())
        .or_default()
        .push("ibm_plex_semibold".to_owned());
    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &egui::Context, mode: ThemeMode) {
    let pal = UiPalette::for_mode(mode);
    let mut visuals = match mode {
        ThemeMode::Dark => Visuals::dark(),
        ThemeMode::Light => Visuals::light(),
    };
    let cr = CornerRadius::same(3);

    visuals.panel_fill = pal.surface;
    visuals.window_fill = pal.surface;
    visuals.faint_bg_color = pal.background;
    visuals.extreme_bg_color = pal.background;
    visuals.override_text_color = Some(pal.text_primary);
    visuals.window_corner_radius = CornerRadius::same(4);
    visuals.menu_corner_radius = CornerRadius::same(4);
    visuals.window_stroke = Stroke::new(1.0, pal.border);

    visuals.selection.bg_fill = pal.highlight;
    visuals.selection.stroke = Stroke::new(1.0, pal.indicator);

    visuals.widgets.noninteractive.bg_fill = pal.surface;
    visuals.widgets.noninteractive.weak_bg_fill = pal.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.noninteractive.corner_radius = cr;

    visuals.widgets.inactive.bg_fill = pal.control;
    visuals.widgets.inactive.weak_bg_fill = pal.control;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.inactive.corner_radius = cr;

    visuals.widgets.hovered.bg_fill = pal.control_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.control_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.hovered.corner_radius = cr;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = pal.highlight_hover;
    visuals.widgets.active.weak_bg_fill = pal.highlight_hover;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, pal.indicator);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.active.corner_radius = cr;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = pal.highlight;
    visuals.widgets.open.weak_bg_fill = pal.highlight;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, pal.indicator);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.open.corner_radius = cr;

    visuals.slider_trailing_fill = true;

    let egui_theme = match mode {
        ThemeMode::Dark => egui::Theme::Dark,
        ThemeMode::Light => egui::Theme::Light,
    };
    ctx.set_theme(egui_theme);
    ctx.set_visuals_of(egui_theme, visuals);
    ctx.style_mut_of(egui_theme, |style| {
        style.spacing.item_spacing = egui::vec2(6.0, 5.0);
        style.spacing.button_padding = egui::vec2(7.0, 3.5);
        style.spacing.interact_size.y = 22.0;
        style.spacing.slider_rail_height = 4.0;
        style.spacing.window_margin = egui::Margin::same(10);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(13.0));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(12.5));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(11.5));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::new(16.0, semibold_family()));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(12.0));
    });
}
