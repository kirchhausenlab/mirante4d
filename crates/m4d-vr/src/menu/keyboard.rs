use egui::{Event, Id, Key, Modifiers, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyboardLayout {
    Numeric,
    #[default]
    Qwerty,
}

#[derive(Debug, Default)]
pub struct VirtualKeyboard {
    visible: bool,
    layout: KeyboardLayout,
    shift: bool,
    target_id: Option<Id>,
    close_after_delivery: bool,
    keep_focus_this_frame: bool,
    suppress_surrender_this_frame: bool,
    request_initial_focus: bool,
    queued_events: Vec<Event>,
}

impl VirtualKeyboard {
    pub fn begin_frame(&mut self) {
        self.suppress_surrender_this_frame = false;
    }

    pub fn suppress_surrender_this_frame(&self) -> bool {
        self.suppress_surrender_this_frame
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn layout(&self) -> KeyboardLayout {
        self.layout
    }

    pub fn target_id(&self) -> Option<Id> {
        self.target_id
    }

    pub fn open_for(&mut self, target_id: Id, layout: KeyboardLayout) {
        self.visible = true;
        self.layout = layout;
        self.target_id = Some(target_id);
        self.shift = false;
        self.close_after_delivery = false;
        self.request_initial_focus = true;
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.target_id = None;
        self.shift = false;
        self.close_after_delivery = false;
        self.keep_focus_this_frame = false;
        self.suppress_surrender_this_frame = false;
        self.request_initial_focus = false;
        self.queued_events.clear();
    }

    fn queue_key_and_close(&mut self, key: Key) {
        self.queue_key(key);
        self.visible = false;
        self.shift = false;
        self.close_after_delivery = true;
        self.keep_focus_this_frame = false;
        self.request_initial_focus = false;
    }

    pub fn sync_with_context(&mut self, ctx: &egui::Context) {
        if self.close_after_delivery {
            self.keep_focus_this_frame = false;
            return;
        }
        if self.keep_focus_this_frame {
            self.keep_focus_this_frame = false;
            return;
        }
        if let Some(focused) = ctx.memory(|m| m.focused()) {
            let wants_kb = ctx.egui_wants_keyboard_input();
            if wants_kb {
                self.target_id = Some(focused);
                self.visible = true;
                return;
            }
        }
        if self.visible && !ctx.egui_wants_keyboard_input() {
            self.close();
        }
    }

    pub fn take_events(&mut self, ctx: &egui::Context) -> Vec<Event> {
        if (!self.queued_events.is_empty() || self.request_initial_focus)
            && let Some(id) = self.target_id
        {
            ctx.memory_mut(|m| m.request_focus(id));
            if self.request_initial_focus {
                self.request_initial_focus = false;
                self.keep_focus_this_frame = true;
            }
        }
        let events = std::mem::take(&mut self.queued_events);
        if self.close_after_delivery {
            self.target_id = None;
            self.close_after_delivery = false;
        }
        events
    }

    pub fn queue_text(&mut self, text: &str) {
        self.queued_events.push(Event::Text(text.to_string()));
    }

    pub fn queue_key(&mut self, key: Key) {
        self.queued_events.push(Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        self.queued_events.push(Event::Key {
            key,
            physical_key: Some(key),
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if !self.visible {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut interacted = false;
        let kb_resp = ui
            .vertical(|ui| {
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(self.layout == KeyboardLayout::Numeric, "123")
                        .clicked()
                    {
                        self.layout = KeyboardLayout::Numeric;
                        interacted = true;
                    }
                    if ui
                        .selectable_label(self.layout == KeyboardLayout::Qwerty, "ABC")
                        .clicked()
                    {
                        self.layout = KeyboardLayout::Qwerty;
                        interacted = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Cancel").clicked() {
                            self.queue_key_and_close(Key::Escape);
                        }
                        if ui.button("Apply").clicked() {
                            self.queue_key_and_close(Key::Enter);
                        }
                    });
                });

                interacted |= match self.layout {
                    KeyboardLayout::Numeric => self.draw_numeric(ui),
                    KeyboardLayout::Qwerty => self.draw_qwerty(ui),
                };
            })
            .response;

        let pointer_active_in_kb = ui.input(|i| {
            (i.pointer.any_down() || i.pointer.any_pressed() || i.pointer.any_released())
                && i.pointer
                    .interact_pos()
                    .or(i.pointer.hover_pos())
                    .is_some_and(|p| kb_resp.rect.contains(p))
        });
        if interacted || pointer_active_in_kb || self.close_after_delivery {
            self.suppress_surrender_this_frame = true;
        }
        if (interacted || pointer_active_in_kb)
            && !self.close_after_delivery
            && let Some(id) = self.target_id
        {
            ctx.memory_mut(|m| m.request_focus(id));
            self.keep_focus_this_frame = true;
        }
    }

    fn draw_numeric(&mut self, ui: &mut egui::Ui) -> bool {
        const ROWS: &[&[&str]] = &[
            &["7", "8", "9", "Bksp"],
            &["4", "5", "6", "-"],
            &["1", "2", "3", "."],
            &["0", "00", "Clear", "Apply"],
        ];
        let mut interacted = false;
        for row in ROWS {
            ui.horizontal(|ui| {
                for &key in *row {
                    let btn = egui::Button::new(key).min_size(Vec2::new(68.0, 38.0));
                    if ui.add(btn).clicked() {
                        match key {
                            "Bksp" => {
                                self.queue_key(Key::Backspace);
                                interacted = true;
                            }
                            "Clear" => {
                                self.queued_events.push(Event::Key {
                                    key: Key::A,
                                    physical_key: Some(Key::A),
                                    pressed: true,
                                    repeat: false,
                                    modifiers: Modifiers::COMMAND,
                                });
                                self.queued_events.push(Event::Key {
                                    key: Key::A,
                                    physical_key: Some(Key::A),
                                    pressed: false,
                                    repeat: false,
                                    modifiers: Modifiers::COMMAND,
                                });
                                self.queue_key(Key::Backspace);
                                interacted = true;
                            }
                            "Apply" => {
                                self.queue_key_and_close(Key::Enter);
                            }
                            text => {
                                self.queue_text(text);
                                interacted = true;
                            }
                        }
                    }
                }
            });
        }
        interacted
    }

    fn draw_qwerty(&mut self, ui: &mut egui::Ui) -> bool {
        const ROWS: &[&[&str]] = &[
            &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
            &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
            &["a", "s", "d", "f", "g", "h", "j", "k", "l", "-"],
            &["z", "x", "c", "v", "b", "n", "m", ".", "_", "/"],
        ];
        let mut interacted = false;
        for row in ROWS {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &k in *row {
                    let shown = if self.shift {
                        k.to_ascii_uppercase()
                    } else {
                        k.to_string()
                    };
                    let btn = egui::Button::new(shown.as_str()).min_size(Vec2::new(36.0, 34.0));
                    if ui.add(btn).clicked() {
                        self.queue_text(&shown);
                        self.shift = false;
                        interacted = true;
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            let shift_btn = egui::Button::new(if self.shift { "SHIFT" } else { "Shift" })
                .min_size(Vec2::new(72.0, 34.0));
            if ui.add(shift_btn).clicked() {
                self.shift = !self.shift;
                interacted = true;
            }
            if ui
                .add(egui::Button::new("Space").min_size(Vec2::new(150.0, 34.0)))
                .clicked()
            {
                self.queue_text(" ");
                interacted = true;
            }
            if ui
                .add(egui::Button::new("Bksp").min_size(Vec2::new(72.0, 34.0)))
                .clicked()
            {
                self.queue_key(Key::Backspace);
                interacted = true;
            }
        });
        interacted
    }
}
