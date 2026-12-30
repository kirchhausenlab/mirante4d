use egui::{
    CollapsingHeader, CollapsingResponse, ComboBox, DragValue, Id, InnerResponse, IntoAtoms, Rect,
    Response, Sense, TextEdit, Ui, Vec2, WidgetInfo, WidgetText,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractiveSense {
    Click,
    ClickAndDrag,
    Hover,
}

impl InteractiveSense {
    #[allow(clippy::disallowed_methods)]
    fn to_sense(self) -> Sense {
        match self {
            Self::Click => Sense::click(),
            Self::ClickAndDrag => Sense::click_and_drag(),
            Self::Hover => Sense::hover(),
        }
    }
}

pub fn with_tooltip(resp: Response, tooltip: &str) -> Response {
    debug_assert!(!tooltip.trim().is_empty());
    resp.on_hover_text(tooltip).on_disabled_hover_text(tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn allocate_hover_exact_size(ui: &mut Ui, size: Vec2) -> (Rect, Response) {
    ui.allocate_exact_size(size, Sense::hover())
}

#[allow(clippy::disallowed_methods)]
pub fn tip_allocate_interactive<R>(
    ui: &mut Ui,
    size: Vec2,
    kind: InteractiveSense,
    tooltip: &str,
    build: impl FnOnce(&mut Ui, Rect, &mut Response) -> (R, WidgetInfo),
) -> (R, Response) {
    let (rect, mut resp) = ui.allocate_exact_size(size, kind.to_sense());
    let (out, info) = build(ui, rect, &mut resp);
    resp.widget_info(|| info.clone());
    (out, with_tooltip(resp, tooltip))
}

#[allow(clippy::disallowed_methods)]
pub fn tip_interact<R>(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    kind: InteractiveSense,
    tooltip: &str,
    build: impl FnOnce(&mut Ui, &mut Response) -> (R, WidgetInfo),
) -> (R, Response) {
    let mut resp = ui.interact(rect, id, kind.to_sense());
    let (out, info) = build(ui, &mut resp);
    resp.widget_info(|| info.clone());
    (out, with_tooltip(resp, tooltip))
}

#[expect(clippy::disallowed_methods)]
pub fn tip_button<'a>(ui: &mut Ui, atoms: impl IntoAtoms<'a>, tooltip: &str) -> Response {
    with_tooltip(ui.button(atoms), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_small_button<'a>(ui: &mut Ui, atoms: impl IntoAtoms<'a>, tooltip: &str) -> Response {
    with_tooltip(ui.small_button(atoms), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_button_min_size<'a>(
    ui: &mut Ui,
    atoms: impl IntoAtoms<'a>,
    min_size: Vec2,
    tooltip: &str,
) -> Response {
    with_tooltip(ui.add(egui::Button::new(atoms).min_size(min_size)), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_button_sized<'a>(
    ui: &mut Ui,
    size: impl Into<Vec2>,
    atoms: impl IntoAtoms<'a>,
    tooltip: &str,
) -> Response {
    with_tooltip(ui.add_sized(size, egui::Button::new(atoms)), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_button_enabled<'a>(
    ui: &mut Ui,
    enabled: bool,
    atoms: impl IntoAtoms<'a>,
    tooltip: &str,
) -> Response {
    with_tooltip(ui.add_enabled(enabled, egui::Button::new(atoms)), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_button_enabled_min_size<'a>(
    ui: &mut Ui,
    enabled: bool,
    atoms: impl IntoAtoms<'a>,
    min_size: Vec2,
    tooltip: &str,
) -> Response {
    with_tooltip(
        ui.add_enabled(enabled, egui::Button::new(atoms).min_size(min_size)),
        tooltip,
    )
}

#[allow(clippy::disallowed_methods)]
pub fn tip_button_enabled_shortcut<'a>(
    ui: &mut Ui,
    enabled: bool,
    atoms: impl IntoAtoms<'a>,
    shortcut: impl Into<WidgetText>,
    tooltip: &str,
) -> Response {
    with_tooltip(
        ui.add_enabled(enabled, egui::Button::new(atoms).shortcut_text(shortcut)),
        tooltip,
    )
}

#[allow(clippy::disallowed_methods)]
pub fn tip_button_truncate<'a>(ui: &mut Ui, atoms: impl IntoAtoms<'a>, tooltip: &str) -> Response {
    with_tooltip(ui.add(egui::Button::new(atoms).truncate()), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_checkbox<'a>(
    ui: &mut Ui,
    checked: &'a mut bool,
    atoms: impl IntoAtoms<'a>,
    tooltip: &str,
) -> Response {
    with_tooltip(ui.checkbox(checked, atoms), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_checkbox_enabled<'a>(
    ui: &mut Ui,
    enabled: bool,
    checked: &'a mut bool,
    atoms: impl IntoAtoms<'a>,
    tooltip: &str,
) -> Response {
    with_tooltip(
        ui.add_enabled(enabled, egui::Checkbox::new(checked, atoms)),
        tooltip,
    )
}

#[allow(clippy::disallowed_methods)]
pub fn tip_menu_button<'a, R>(
    ui: &mut Ui,
    atoms: impl IntoAtoms<'a>,
    tooltip: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    let InnerResponse { inner, response } = ui.menu_button(atoms, add_contents);
    InnerResponse::new(inner, with_tooltip(response, tooltip))
}

#[allow(clippy::disallowed_methods)]
pub fn tip_hyperlink_to(
    ui: &mut Ui,
    label: impl Into<WidgetText>,
    url: impl ToString,
    tooltip: &str,
) -> Response {
    with_tooltip(ui.hyperlink_to(label, url), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_collapsing_header_id<R>(
    ui: &mut Ui,
    id_salt: impl egui::AsIdSalt,
    heading: impl Into<WidgetText>,
    default_open: bool,
    tooltip: &str,
    add_body: impl FnOnce(&mut Ui) -> R,
) -> CollapsingResponse<R> {
    let mut resp = CollapsingHeader::new(heading)
        .id_salt(id_salt)
        .default_open(default_open)
        .show(ui, add_body);
    resp.header_response = with_tooltip(resp.header_response, tooltip);
    resp
}

#[allow(clippy::disallowed_methods)]
pub fn tip_combo_box<R>(
    ui: &mut Ui,
    id_salt: impl egui::AsIdSalt,
    selected_text: impl Into<WidgetText>,
    width: Option<f32>,
    tooltip: &str,
    menu_contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    let mut combo = ComboBox::from_id_salt(id_salt).selected_text(selected_text);
    if let Some(w) = width {
        combo = combo.width(w);
    }
    let InnerResponse { inner, response } = combo.show_ui(ui, menu_contents);
    InnerResponse::new(inner, with_tooltip(response, tooltip))
}

#[allow(clippy::disallowed_methods)]
pub fn tip_drag_value<'a, Num: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &'a mut Num,
    configure: impl FnOnce(DragValue<'a>) -> DragValue<'a>,
    tooltip: &str,
) -> Response {
    with_tooltip(ui.add(configure(DragValue::new(value))), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_text_edit_singleline<'a>(
    ui: &mut Ui,
    text: &'a mut dyn egui::TextBuffer,
    configure: impl FnOnce(TextEdit<'a>) -> TextEdit<'a>,
    tooltip: &str,
) -> Response {
    with_tooltip(ui.add(configure(TextEdit::singleline(text))), tooltip)
}

#[allow(clippy::disallowed_methods)]
pub fn tip_text_edit_singleline_enabled<'a>(
    ui: &mut Ui,
    enabled: bool,
    text: &'a mut dyn egui::TextBuffer,
    configure: impl FnOnce(TextEdit<'a>) -> TextEdit<'a>,
    tooltip: &str,
) -> Response {
    with_tooltip(
        ui.add_enabled(enabled, configure(TextEdit::singleline(text))),
        tooltip,
    )
}

#[allow(clippy::disallowed_methods)]
pub fn tip_text_edit_multiline<'a>(
    ui: &mut Ui,
    text: &'a mut dyn egui::TextBuffer,
    configure: impl FnOnce(TextEdit<'a>) -> TextEdit<'a>,
    tooltip: &str,
) -> Response {
    with_tooltip(ui.add(configure(TextEdit::multiline(text))), tooltip)
}
