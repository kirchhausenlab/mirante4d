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
    queued_events: Vec<Event>,
}

impl VirtualKeyboard {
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
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.target_id = None;
        self.shift = false;
        self.close_after_delivery = false;
    }

    fn queue_key_and_close(&mut self, key: Key) {
        self.queue_key(key);
        self.visible = false;
        self.shift = false;
        self.close_after_delivery = true;
    }

    pub fn sync_with_context(&mut self, ctx: &egui::Context) {
        if self.close_after_delivery {
            return;
        }
        if let Some(focused) = ctx.memory(|m| m.focused()) {
            let wants_kb = ctx.egui_wants_keyboard_input();
            if wants_kb {
                self.target_id = Some(focused);
                self.visible = true;
            }
        }
    }

    pub fn take_events(&mut self, ctx: &egui::Context) -> Vec<Event> {
        if !self.queued_events.is_empty()
            && let Some(id) = self.target_id
        {
            ctx.memory_mut(|m| m.request_focus(id));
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
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .selectable_label(self.layout == KeyboardLayout::Numeric, "123")
                .clicked()
            {
                self.layout = KeyboardLayout::Numeric;
            }
            if ui
                .selectable_label(self.layout == KeyboardLayout::Qwerty, "ABC")
                .clicked()
            {
                self.layout = KeyboardLayout::Qwerty;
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

        match self.layout {
            KeyboardLayout::Numeric => self.draw_numeric(ui),
            KeyboardLayout::Qwerty => self.draw_qwerty(ui),
        }

        if let Some(id) = self.target_id {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    fn draw_numeric(&mut self, ui: &mut egui::Ui) {
        const ROWS: &[&[&str]] = &[
            &["7", "8", "9", "Bksp"],
            &["4", "5", "6", "-"],
            &["1", "2", "3", "."],
            &["0", "00", "Clear", "Apply"],
        ];
        for row in ROWS {
            ui.horizontal(|ui| {
                for &key in *row {
                    let btn = egui::Button::new(key).min_size(Vec2::new(68.0, 38.0));
                    if ui.add(btn).clicked() {
                        match key {
                            "Bksp" => self.queue_key(Key::Backspace),
                            "Clear" => {
                                self.queued_events.push(Event::Key {
                                    key: Key::A,
                                    physical_key: Some(Key::A),
                                    pressed: true,
                                    repeat: false,
                                    modifiers: Modifiers::CTRL,
                                });
                                self.queue_key(Key::Backspace);
                            }
                            "Apply" => {
                                self.queue_key_and_close(Key::Enter);
                            }
                            text => self.queue_text(text),
                        }
                    }
                }
            });
        }
    }

    fn draw_qwerty(&mut self, ui: &mut egui::Ui) {
        const ROWS: &[&[&str]] = &[
            &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
            &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
            &["a", "s", "d", "f", "g", "h", "j", "k", "l", "-"],
            &["z", "x", "c", "v", "b", "n", "m", ".", "_", "/"],
        ];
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
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            let shift_btn = egui::Button::new(if self.shift { "SHIFT" } else { "Shift" })
                .min_size(Vec2::new(72.0, 34.0));
            if ui.add(shift_btn).clicked() {
                self.shift = !self.shift;
            }
            if ui
                .add(egui::Button::new("Space").min_size(Vec2::new(150.0, 34.0)))
                .clicked()
            {
                self.queue_text(" ");
            }
            if ui
                .add(egui::Button::new("Bksp").min_size(Vec2::new(72.0, 34.0)))
                .clicked()
            {
                self.queue_key(Key::Backspace);
            }
        });
    }
}
