use std::collections::BTreeMap;
use std::sync::mpsc;

use super::{MUTED, TEXT, card, primary, segmented, status_line, subtle, toggle};
use crate::advanced::{self, Draft, Kind, Mode, Override};
use crate::engine::Engine;
use crate::tune::{Level, size_text};
use crate::{App, game, quick, sys};
use eframe::egui::{self, RichText};

impl App {
    pub(super) fn advanced_page(&mut self, ui: &mut egui::Ui) {
        let path = self.dirs.settings_ini();
        let overrides = match advanced::overrides(&path) {
            Ok(overrides) => overrides,
            Err(error) => {
                status_line(
                    ui,
                    Level::Warn,
                    &format!("Could not read {}. {error}", path.display()),
                );
                return;
            }
        };
        let engine = self.cfg.engine;
        let fidelityfx = engine == Engine::Razda4a
            || self
                .selected_fork()
                .is_some_and(|fork| fork.features.fidelityfx);
        let mut values: BTreeMap<String, String> = self
            .dirs
            .launch_paths(
                self.dump.as_ref().ok().map(|path| path.as_path()),
                fidelityfx,
            )
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_string_lossy().into_owned()))
            .collect();
        if let Some(plan) = self.launch_settings() {
            values.extend(plan.vars);
        }

        if self.advanced.names.is_none() {
            let presets = if engine == Engine::Razda4a {
                &self.presets
            } else {
                &self.fork_presets
            };
            self.advanced.names = Some(advanced::catalog(&self.dirs.engine_dir(), presets));
        }
        let names = self.advanced.names.as_mut().unwrap();
        names.extend(
            values
                .keys()
                .chain(overrides.keys())
                .filter(|name| advanced::valid_name(name))
                .cloned(),
        );
        if self.advanced.draft.is_none() {
            let name = overrides
                .keys()
                .find(|name| advanced::valid_name(name))
                .map_or("VICTORY_OUTPUT", String::as_str);
            self.select_advanced(name.to_owned(), &overrides, &values);
        }

        card(
            ui,
            "Victory launch variables",
            "Overrides are saved for this engine and apply at the next launch.",
            |ui| {
                let enter = ui
                    .horizontal_wrapped(|ui| {
                        let search = ui.add(
                            egui::TextEdit::singleline(&mut self.advanced.search)
                                .hint_text("Search VICTORY_ variables")
                                .desired_width(290.0),
                        );
                        ui.checkbox(&mut self.advanced.only_overrides, "Overrides only");
                        if ui.add(subtle("Open settings file")).clicked() {
                            sys::open(&path);
                        }
                        search.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
                    })
                    .inner;
                ui.separator();
                if ui.available_width() >= 690.0 {
                    ui.columns(2, |columns| {
                        self.advanced_list(&mut columns[0], &overrides, &values, enter, 306.0);
                        self.advanced_editor(&mut columns[1], &path, &values);
                    });
                } else {
                    self.advanced_list(ui, &overrides, &values, enter, 150.0);
                    ui.separator();
                    self.advanced_editor(ui, &path, &values);
                }
            },
        );
    }

    fn advanced_list(
        &mut self,
        ui: &mut egui::Ui,
        overrides: &BTreeMap<String, Override>,
        values: &BTreeMap<String, String>,
        enter: bool,
        height: f32,
    ) {
        let query = self.advanced.search.trim().to_ascii_uppercase();
        let tokens: Vec<_> = query.split_whitespace().collect();
        let names = self.advanced.names.as_ref().unwrap();
        let mut matches: Vec<_> = names
            .iter()
            .filter(|name| tokens.iter().all(|term| name.contains(term)))
            .filter(|name| !self.advanced.only_overrides || overrides.contains_key(*name))
            .collect();
        matches.sort_by_key(|name| (!overrides.contains_key(*name), !values.contains_key(*name)));
        let mut selected = None;
        if advanced::valid_name(&query) && !names.contains(&query) {
            if ui.button("Add variable").clicked() || enter {
                selected = Some(query);
            }
        } else if enter {
            selected = matches.first().map(|name| (*name).clone());
        }
        if matches.is_empty() {
            ui.label(RichText::new("No matching variables.").color(MUTED));
        } else {
            let current = self
                .advanced
                .draft
                .as_ref()
                .map(|draft| draft.name.as_str());
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                egui::ScrollArea::vertical()
                    .id_salt("victory-variables")
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show_rows(ui, 24.0, matches.len(), |ui, rows| {
                        for index in rows {
                            let name = matches[index];
                            let active = current == Some(name.as_str());
                            let label = RichText::new(name.as_str()).monospace().size(11.5);
                            let status = match overrides.get(name) {
                                Some(Override::Unset) => "Unset",
                                Some(Override::Set(_)) => "Override",
                                _ => values
                                    .get(name)
                                    .filter(|value| value.len() <= 22)
                                    .map_or("", String::as_str),
                            };
                            let button = egui::Button::selectable(active, label)
                                .right_text(RichText::new(status).color(MUTED).size(11.5))
                                .truncate();
                            if ui
                                .add_sized([ui.available_width(), 24.0], button)
                                .on_hover_text(name)
                                .clicked()
                            {
                                selected = Some(name.clone());
                            }
                        }
                    });
            });
        }
        if let Some(name) = selected {
            self.advanced.names.as_mut().unwrap().insert(name.clone());
            self.select_advanced(name, overrides, values);
        }
    }

    fn select_advanced(
        &mut self,
        name: String,
        overrides: &BTreeMap<String, Override>,
        values: &BTreeMap<String, String>,
    ) {
        let original = overrides.get(&name).cloned().unwrap_or_default();
        let effective = values.get(&name).map(String::as_str);
        self.advanced.draft = Some(Draft::new(name, original, effective));
        self.advanced.notice = None;
        self.advanced.folder_picker = None;
    }

    fn advanced_editor(
        &mut self,
        ui: &mut egui::Ui,
        path: &std::path::Path,
        values: &BTreeMap<String, String>,
    ) {
        let Some(mut draft) = self.advanced.draft.take() else {
            return;
        };
        if let Some(result) = self
            .advanced
            .folder_picker
            .as_ref()
            .and_then(|picker| picker.try_recv().ok())
        {
            self.advanced.folder_picker = None;
            if let Some(path) = result {
                draft.value = game::launch_path(&path).to_string_lossy().into_owned();
            }
        }
        let field = advanced::field(&draft.name);
        let active = values.get(&draft.name);
        let help = match draft.name.as_str() {
            "VICTORY_FIDELITYFX_FRAMEGEN" | "VICTORY_BVH_BUILDER" => {
                "The engine also reads saved in-game graphics choices."
            }
            "VICTORY_OUTPUT"
                if values
                    .get("VICTORY_FSR_4K")
                    .and_then(|v| crate::engine::Fsr4k::parse(v))
                    .is_some() =>
            {
                "The selected FidelityFX 4K profile controls the current output resolution."
            }
            "VICTORY_GAME_DIR"
            | "VICTORY_CACHE_DIR"
            | "VICTORY_DATA_DIR"
            | "VICTORY_GRAPHICS_SETTINGS"
            | "VICTORY_FIDELITYFX_DIR" => "The launcher supplies a default path.",
            _ => "",
        };
        let id = egui::Id::new(&draft.name);
        ui.push_id(id, |ui| {
            ui.label(RichText::new(&draft.name).monospace().strong().color(TEXT));
            if !field.help.is_empty() {
                ui.label(RichText::new(field.help).color(MUTED));
            }
            if let Some(active) = active {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Launch value");
                    ui.add(egui::Label::new(RichText::new(active).monospace()).selectable(true));
                });
            } else {
                ui.label(RichText::new("Launch value is unset.").color(MUTED));
            }
            if !help.is_empty() {
                ui.label(RichText::new(help).color(MUTED));
            }
            ui.add_space(10.0);
            let managed_toggle = match draft.name.as_str() {
                quick::SHORTCUT_ENV if self.quick_overlay.configurable_shortcut => {
                    Some(&mut self.cfg.quick_shortcut)
                }
                quick::CONTROLS_ENV if self.quick_overlay.configurable_controls => {
                    Some(&mut self.cfg.custom_controls)
                }
                _ => None,
            };
            if let Some(checked) = managed_toggle {
                let changed = ui
                    .horizontal(|ui| {
                        ui.label(if draft.name == quick::SHORTCUT_ENV {
                            "In-game shortcut"
                        } else {
                            "Use saved controls"
                        });
                        toggle(ui, checked).changed()
                    })
                    .inner;
                if changed {
                    self.cfg.save(&self.dirs);
                    self.refresh();
                }
            } else if cfg!(not(windows))
                && draft.name == "VICTORY_FILE_PHYSICAL"
                && (self.cfg.engine == Engine::Razda4a || !self.fork_presets.is_empty())
            {
                ui.label(RichText::new("Razda uses RAM-backed memory under Proton.").color(MUTED));
            } else {
                let mode = match draft.mode {
                    Mode::Inherit => 0,
                    Mode::Set => 1,
                    Mode::Unset => 2,
                };
                if let Some(mode) = segmented(ui, &["Inherit", "Override", "Unset"], mode) {
                    draft.mode = [Mode::Inherit, Mode::Set, Mode::Unset][mode];
                }
                match draft.mode {
                    Mode::Inherit => {
                        ui.label(
                            RichText::new("Use the preset, hardware tuning, or engine default.")
                                .color(MUTED),
                        );
                    }
                    Mode::Unset => {
                        ui.label(
                            RichText::new("Clear the preset or tuning value for this launch.")
                                .color(MUTED),
                        );
                    }
                    Mode::Set => {
                        let kind = field.kind;
                        if !matches!(kind, Kind::Text | Kind::Folder | Kind::Path) {
                            if ui.checkbox(&mut draft.raw, "Edit as text").changed()
                                && !draft.raw
                                && !kind.accepts(&draft.value)
                            {
                                draft.value = kind.initial();
                            }
                        }
                        let input = if draft.raw { Kind::Text } else { kind };
                        if edit_value(ui, &mut draft, input, self.advanced.folder_picker.is_none())
                        {
                            let (send, receive) = mpsc::channel();
                            let ctx = ui.ctx().clone();
                            std::thread::spawn(move || {
                                let _ = send.send(sys::pick_folder("Choose a folder for Victory"));
                                ctx.request_repaint();
                            });
                            self.advanced.folder_picker = Some(receive);
                        }
                    }
                }
                let value = draft.value();
                if ui
                    .add_enabled(value != draft.original, primary("Save", 13.0))
                    .clicked()
                {
                    let save = if let Override::Set(value) = &value
                        && !draft.raw
                        && !field.kind.accepts(value)
                    {
                        Err("Enter a valid value for this variable.".into())
                    } else {
                        advanced::save(path, &draft.name, &draft.original, &value)
                    };
                    self.advanced.notice = Some(match save {
                        Ok(()) => {
                            draft.original = value;
                            self.refresh();
                            (Level::Good, "Saved for the next launch.".into())
                        }
                        Err(error) => (Level::Warn, error),
                    });
                }
            }
            if let Some((level, notice)) = &self.advanced.notice {
                status_line(ui, *level, notice);
            }
        });
        self.advanced.draft = Some(draft);
    }
}

fn edit_value(ui: &mut egui::Ui, draft: &mut Draft, kind: Kind, picker_ready: bool) -> bool {
    let value = &mut draft.value;
    let width = ui.available_width().min(490.0);
    match kind {
        Kind::Bool => {
            let mut checked = value == "1";
            ui.horizontal(|ui| {
                ui.label(if checked { "On" } else { "Off" });
                if toggle(ui, &mut checked).changed() {
                    *value = usize::from(checked).to_string();
                }
            });
        }
        Kind::Integer => {
            let mut number: i128 = value.parse().unwrap_or_default();
            let suffix = [
                ("_MB", " MB"),
                ("_KB", " KB"),
                ("_MS", " ms"),
                ("_US", " µs"),
                ("_PERCENT", "%"),
            ]
            .into_iter()
            .find_map(|(end, unit)| draft.name.ends_with(end).then_some(unit))
            .unwrap_or("");
            // Keep the full value when a wide integer is already stored.
            if let Ok(mut bounded) = i64::try_from(number) {
                if ui
                    .add(egui::DragValue::new(&mut bounded).suffix(suffix))
                    .changed()
                {
                    number = bounded.into();
                    *value = number.to_string();
                }
            } else {
                ui.add(
                    egui::TextEdit::singleline(value)
                        .desired_width(width)
                        .hint_text("Integer"),
                );
            }
        }
        Kind::Decimal => {
            let mut number: f64 = value.parse().unwrap_or_default();
            if ui
                .add(
                    egui::DragValue::new(&mut number)
                        .speed(0.01)
                        .max_decimals(8),
                )
                .changed()
            {
                *value = number.to_string();
            }
        }
        Kind::Size => {
            let (mut w, mut h) = crate::tune::parse_size(value).unwrap_or((1920, 1080));
            ui.horizontal(|ui| {
                let a = ui
                    .add(
                        egui::DragValue::new(&mut w)
                            .range(1..=i32::MAX as u32)
                            .prefix("Width "),
                    )
                    .changed();
                let b = ui
                    .add(
                        egui::DragValue::new(&mut h)
                            .range(1..=i32::MAX as u32)
                            .prefix("Height "),
                    )
                    .changed();
                if a || b {
                    *value = size_text((w, h));
                }
            });
        }
        Kind::Output | Kind::Choices(_) => {
            let label = kind
                .choices()
                .find(|(candidate, _)| candidate == value)
                .map_or(value.as_str(), |(_, label)| label);
            egui::ComboBox::from_id_salt((&draft.name, "value"))
                .selected_text(label)
                .show_ui(ui, |ui| {
                    if matches!(kind, Kind::Output) {
                        for size in quick::OUTPUTS {
                            let label = size_text(size);
                            ui.selectable_value(value, label.clone(), label);
                        }
                    } else {
                        for (candidate, label) in kind.choices() {
                            ui.selectable_value(value, candidate.to_owned(), label);
                        }
                    }
                });
        }
        Kind::Folder | Kind::Path | Kind::Text => {
            return ui
                .horizontal_wrapped(|ui| {
                    let folder = matches!(kind, Kind::Folder);
                    let hint = if folder {
                        "Folder path"
                    } else if matches!(kind, Kind::Path) {
                        "File path"
                    } else {
                        "Value"
                    };
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .desired_width(if folder {
                                (width - 90.0).max(90.0)
                            } else {
                                width
                            })
                            .hint_text(hint),
                    );
                    folder
                        && ui
                            .add_enabled(picker_ready, egui::Button::new("Browse"))
                            .clicked()
                })
                .inner;
        }
    }
    false
}
