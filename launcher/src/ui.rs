//! The launcher's window: a quiet sidebar of pages, flat sections, and a
//! bar at the bottom with the Play button that every page shares.

use std::time::Duration;

use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, vec2};

use crate::diagnostics::{self, Mode};
use crate::engine::Engine;
use crate::hw::GB;
use crate::jobs::Task;
use crate::tune::{Level, Tuning, WindowLimit, size_text};
use crate::{App, Updater, forks, game, input, prompts, saves, sys, update};

use crate::paint::{self, ACCENT, BG, BORDER, CARD, DEEP, FAINT, HOVER, MUTED, PANEL, PRESS, RAISED, TEXT};
mod advanced;
const GOOD: Color32 = Color32::from_rgb(92, 214, 150);
const INFO: Color32 = Color32::from_rgb(132, 170, 255);
const WARN: Color32 = Color32::from_rgb(240, 182, 92);
const STOP: Color32 = Color32::from_rgb(255, 102, 112);
/// The launcher's source code.
pub const REPO_URL: &str = "https://github.com/makita-vi/makita-launcher";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Play,
    Forks,
    Settings,
    Controls,
    Saves,
    Tweaks,
    WarmUp,
    Benchmarks,
    System,
    Updates,
    Log,
    Donate,
}

impl Page {
    const ALL: [Page; 12] = [Page::Play, Page::Forks, Page::Settings, Page::Controls, Page::Saves, Page::Tweaks, Page::WarmUp, Page::Benchmarks, Page::System, Page::Log, Page::Updates, Page::Donate];
    /// `--page NAME` (screenshots, shortcuts).
    pub fn named(name: &str) -> Page {
        if name.eq_ignore_ascii_case("performance") || name.eq_ignore_ascii_case("advanced") {
            return Page::Settings;
        }
        Page::ALL.into_iter().find(|p| p.label().replace('-', "").eq_ignore_ascii_case(&name.replace('-', ""))).unwrap_or_default()
    }
    fn label(self) -> &'static str {
        match self {
            Page::Play => "Play",
            Page::Forks => "Forks",
            Page::Settings => "Settings",
            Page::Controls => "Controls",
            Page::Saves => "Saves",
            Page::Tweaks => "Tweaks",
            Page::WarmUp => "Warm-up",
            Page::Benchmarks => "Benchmarks",
            Page::System => "System",
            Page::Updates => "Updates",
            Page::Log => "Log",
            Page::Donate => "Donate",
        }
    }

    /// One line under the page title.
    fn blurb(self) -> &'static str {
        match self {
            Page::Play => "",
            Page::Forks => "Build Victory forks from GitHub or GitLab and choose which one to play.",
            Page::Settings => "Window, resolution, upscaling and engine presets.",
            Page::Controls => "Mouse feel, key bindings and hotkeys.",
            Page::Saves => "Your progress, its backups, and saves from other Victory forks.",
            Page::Tweaks => "Optional extras for the game.",
            Page::WarmUp => "Prepare shaders and pipelines so the game does not stutter.",
            Page::Benchmarks => "Measure start-up and frame times on this PC.",
            Page::System => "What the launcher found on this PC.",
            Page::Updates => "Launcher version and updates.",
            Page::Log => "Output from the launcher and the last game run.",
            Page::Donate => "Support development and the projects it builds on.",
        }
    }

    /// The sidebar, in groups: playing, extras, the launcher itself.
    const NAV: [&'static [Page]; 3] = [
        &[Page::Play, Page::Forks, Page::Settings, Page::Controls, Page::Saves, Page::WarmUp],
        &[Page::Tweaks, Page::Benchmarks, Page::System],
        &[Page::Log, Page::Updates, Page::Donate],
    ];
}

pub fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        use egui::{FontId, TextStyle};
        s.text_styles = [
            (TextStyle::Heading, FontId::proportional(24.0)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Monospace, FontId::monospace(12.5)),
        ]
        .into();
        s.spacing.item_spacing = vec2(10.0, 8.0);
        s.spacing.button_padding = vec2(14.0, 7.0);
        s.spacing.interact_size.y = 32.0;
        s.spacing.combo_height = 320.0;
        s.spacing.slider_width = 160.0;
        s.visuals.window_corner_radius = CornerRadius::same(12);
        s.visuals.menu_corner_radius = CornerRadius::same(8);
        s.visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
        s.visuals.window_shadow = egui::Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(120) };
        s.visuals.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) };
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = DEEP;
        v.faint_bg_color = RAISED;
        v.hyperlink_color = TEXT;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        v.text_cursor.stroke = Stroke::new(1.5_f32, ACCENT);
        let r = CornerRadius::same(8);
        for (w, fill, stroke) in [
            (&mut v.widgets.noninteractive, CARD, Color32::TRANSPARENT),
            (&mut v.widgets.inactive, RAISED, Color32::TRANSPARENT),
            (&mut v.widgets.hovered, HOVER, Color32::TRANSPARENT),
            (&mut v.widgets.active, PRESS, Color32::TRANSPARENT),
            (&mut v.widgets.open, HOVER, Color32::TRANSPARENT),
        ] {
            w.corner_radius = r;
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0_f32, stroke);
            w.expansion = 0.0;
        }
        // Text fields keep a hairline so they read as inputs.
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    });
}

pub fn color(level: Level) -> Color32 {
    match level {
        Level::Good => GOOD,
        Level::Info => INFO,
        Level::Warn => WARN,
        Level::Stop => STOP,
    }
}

fn mark(level: Level) -> &'static str {
    match level {
        Level::Good => "✔",
        Level::Info => "ℹ",
        Level::Warn => "⚠",
        Level::Stop => "✖",
    }
}

fn gb(bytes: u64) -> String {
    format!("{:.0} GB", bytes as f64 / GB as f64)
}

/// A section: a small title above a flat surface. Empty titles skip the header.
fn card(ui: &mut egui::Ui, title: &str, subtitle: &str, body: impl FnOnce(&mut egui::Ui)) {
    if !title.is_empty() {
        ui.label(RichText::new(title).size(14.0).strong().color(TEXT));
    }
    if !subtitle.is_empty() {
        ui.label(RichText::new(subtitle).color(MUTED).size(12.5));
    }
    if !title.is_empty() || !subtitle.is_empty() {
        ui.add_space(4.0);
    }
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(12)
        .inner_margin(Margin::symmetric(18, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
    ui.add_space(26.0);
}

/// A setting: name and explanation on the left, its control on the right,
/// with a hairline under it to separate it from the next.
fn row(ui: &mut egui::Ui, name: &str, help: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(34.0);
        if help.is_empty() {
            // A lone label centres on the control beside it.
            ui.label(RichText::new(name).color(TEXT));
        } else {
            ui.vertical(|ui| {
                ui.set_max_width((ui.available_width() - 280.0).max(200.0));
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(name).color(TEXT));
                ui.label(RichText::new(help).color(MUTED).size(12.0));
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    ui.add_space(2.0);
}

/// Thin line between groups inside a section.
fn divider(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, BORDER));
    ui.add_space(4.0);
}

fn binding_edit(ui: &mut egui::Ui, binding: &mut String) -> egui::Response {
    ui.add(egui::TextEdit::singleline(binding).desired_width(170.0).hint_text("Unbound").margin(Margin::symmetric(8, 5)))
}

/// A line of facts joined by dots; tinted parts carry their own colour.
fn facts(ui: &mut egui::Ui, parts: &[(String, Color32)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, (text, tint)) in parts.iter().enumerate() {
            if i > 0 {
                ui.label(RichText::new("  ·  ").color(FAINT));
            }
            ui.label(RichText::new(text).color(*tint));
        }
    });
}

fn status_line(ui: &mut egui::Ui, level: Level, text: impl Into<String>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new(mark(level)).color(color(level)));
        ui.label(RichText::new(text.into()).color(if level == Level::Good { TEXT } else { color(level) }));
    });
}

fn check_row(ui: &mut egui::Ui, done: bool, name: &str, detail: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        let (dot, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
        let c = dot.center();
        if done {
            ui.painter().circle_filled(c, 7.0, GOOD.gamma_multiply(0.18));
            ui.painter().text(c, egui::Align2::CENTER_CENTER, "✔", egui::FontId::proportional(10.0), GOOD);
        } else {
            ui.painter().circle_stroke(c, 6.5, Stroke::new(1.2_f32, FAINT));
        }
        ui.label(RichText::new(name).color(if done { TEXT } else { MUTED }));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(detail).color(MUTED).size(12.5));
        });
    });
}

fn toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let size = vec2(36.0, 20.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, ""));
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(response.id, *on);
        let enabled = ui.is_enabled();
        let off = if response.hovered() && enabled { PRESS } else { HOVER };
        let fill = if *on { ACCENT } else { off };
        let fill = if enabled { fill } else { fill.gamma_multiply(0.45) };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(10), fill);
        let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), t);
        painter.circle_filled(egui::pos2(x, rect.center().y), 7.0, if enabled { Color32::WHITE } else { MUTED });
        if response.has_focus() {
            painter.rect_stroke(rect.expand(2.0), CornerRadius::same(12), Stroke::new(1.0_f32, TEXT), egui::StrokeKind::Outside);
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The one main action of a section.
fn primary(text: &str, _size: f32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).strong().color(Color32::WHITE))
        .fill(ACCENT)
        .stroke(Stroke::NONE)
        .corner_radius(8)
        .min_size(vec2(0.0, 34.0))
}

/// A quiet action: text only until hovered.
fn subtle(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).color(MUTED)).fill(Color32::TRANSPARENT).min_size(vec2(0.0, 34.0))
}

/// Side-by-side choices in one track; returns the clicked index.
fn segmented(ui: &mut egui::Ui, options: &[&str], selected: usize) -> Option<usize> {
    let mut clicked = None;
    // Each segment fits its label (at least 96 px); the track is sized to them,
    // left to right whatever the surrounding layout.
    let widths: Vec<f32> = options
        .iter()
        .map(|label| {
            let galley = ui.painter().layout_no_wrap((*label).to_owned(), egui::FontId::proportional(13.0), TEXT);
            (galley.size().x + 32.0).max(96.0)
        })
        .collect();
    let total = widths.iter().sum::<f32>() + 2.0 * (options.len().saturating_sub(1)) as f32;
    egui::Frame::new().fill(DEEP).corner_radius(9).inner_margin(Margin::same(3)).show(ui, |ui| {
        ui.allocate_ui_with_layout(vec2(total, 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, label) in options.iter().enumerate() {
                let on = i == selected;
                let text = RichText::new(*label).color(if on { TEXT } else { MUTED });
                let text = if on { text.strong() } else { text };
                let button = egui::Button::new(text)
                    .fill(if on { HOVER } else { Color32::TRANSPARENT })
                    .corner_radius(7)
                    .min_size(vec2(widths[i], 28.0));
                if ui.add(button).clicked() && !on {
                    clicked = Some(i);
                }
            }
        });
    });
    clicked
}

/// An uppercase label over a group of items.
fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(10.5).strong().extra_letter_spacing(1.2).color(FAINT));
}

const RESOLUTIONS: [(u32, u32); 5] = [(3840, 2160), (2560, 1440), (1920, 1080), (1600, 900), (1280, 720)];

fn output_picker(ui: &mut egui::Ui, id: &str, selected: &mut Option<(u32, u32)>, default: &str, fixed: Option<(u32, u32)>) {
    let label = fixed.or(*selected).map_or_else(|| default.to_owned(), size_text);
    ui.add_enabled_ui(fixed.is_none(), |ui| {
        egui::ComboBox::from_id_salt(id).width(190.0).selected_text(label).show_ui(ui, |ui| {
            ui.selectable_value(selected, None, default);
            for size in crate::quick::OUTPUTS {
                ui.selectable_value(selected, Some(size), size_text(size));
            }
        });
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(size) = ctx.input(|i| i.viewport().monitor_size) {
            let ppp = ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0);
            let size = ((size.x * ppp) as u32, (size.y * ppp) as u32);
            if size.0 > 0 && size.1 > 0 && self.hw.monitor != Some(size) {
                self.hw.monitor = Some(size);
                self.refresh_recommendation();
                self.refresh();
            }
        }
        match self.startup_action.take() {
            Some(crate::StartupAction::Play) => self.play(),
            Some(crate::StartupAction::WarmUp) => self.warm_up(false),
            None => {}
        }
        if let Some(rx) = &self.picker
            && let Ok(picked) = rx.try_recv()
        {
            self.picker = None;
            if let Some(p) = picked {
                self.dump_text = p.display().to_string();
                self.set_dump();
            }
        }
        self.poll_job(ctx);
        self.poll_fork();
        self.poll_prompts();
        self.poll_update();
        self.poll_saves();
        if self.in_game_shortcut() && ctx.input(|input| input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key: egui::Key::F6, pressed: true, repeat: false, modifiers, .. }
                if *modifiers == egui::Modifiers::NONE)
        })) {
            self.show_quick_settings();
        }
        let close_after_jobs = egui::Id::new("close-after-jobs");
        let stopping = self.job.is_some() || self.fork_job.is_some();
        if stopping && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.data_mut(|data| data.insert_temp(close_after_jobs, true));
            if let Some(job) = &self.job {
                job.cancel();
            }
            if let Some(job) = &self.fork_job {
                job.cancel();
            }
        }
        if !stopping && ctx.data_mut(|data| data.remove_temp::<bool>(close_after_jobs)) == Some(true) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let busy = self.job.is_some() || self.fork_job.is_some() || self.prompts_job.is_some() || self.picker.is_some() || self.saves.searching() || self.saves.picker.is_some()
            || matches!(self.updater, Updater::Checking(_) | Updater::Installing(_));
        ctx.request_repaint_after(if busy { Duration::from_millis(150) } else { Duration::from_secs(60) });

        if self.quick_menu_open {
            let modal = egui::Modal::new(egui::Id::new("quick-settings")).show(ctx, |ui| {
                ui.set_width(560.0);
                ui.label(RichText::new("Quick settings").size(18.0).strong());
                if self.in_game_shortcut() {
                    ui.label(RichText::new("Press F6 in the game to open its settings overlay.").color(MUTED));
                }
                ui.add_space(8.0);
                egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| self.picture_settings(ui));
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| ui.add(primary("Done", 14.0)).clicked()).inner
            });
            if modal.inner || modal.should_close() {
                self.quick_menu_open = false;
            }
        }
        shot(ctx);
        self.sidebar(ctx);
        self.bottom_bar(ctx);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 40, right: 24, top: 0, bottom: 0 })).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // A readable column: settings rows stay close to their labels on wide windows.
                ui.set_max_width(ui.available_width().min(820.0));
                ui.add_space(34.0);
                if self.page != Page::Play {
                    ui.label(RichText::new(self.page.label()).heading().color(TEXT));
                    ui.label(RichText::new(self.page.blurb()).size(13.0).color(MUTED));
                    ui.add_space(26.0);
                }
                match self.page {
                    Page::Play => self.play_page(ui),
                    Page::Forks => self.forks_page(ui),
                    Page::Settings => self.settings_page(ui),
                    Page::Controls => self.controls_page(ui),
                    Page::Saves => self.saves_page(ui),
                    Page::Tweaks => self.tweaks_page(ui),
                    Page::WarmUp => self.warm_page(ui),
                    Page::Benchmarks => self.benchmarks_page(ui),
                    Page::System => self.system_page(ui),
                    Page::Updates => self.updates_page(ui),
                    Page::Log => self.log_page(ui),
                    Page::Donate => self.donation_page(ui),
                }
                ui.add_space(12.0);
            });
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(job) = &self.job {
            job.cancel();
        }
        self.cfg.save(&self.dirs);
    }
}

impl App {
    fn show_quick_settings(&mut self) {
        if self.quick_overlay.picture {
            self.quick_menu_open = !self.quick_menu_open;
        } else {
            self.page = Page::Controls;
        }
    }

    fn warm_due(&self) -> bool {
        self.dirs.has(self.cfg.engine) && self.dump.is_ok() && crate::jobs::due(&self.status).len() > 1
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("nav")
            .exact_width(200.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin { left: 14, right: 14, top: 26, bottom: 18 }))
            .show(ctx, |ui| {
                let full = ui.max_rect().expand2(vec2(14.0, 26.0));
                ui.painter().with_clip_rect(full).vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0_f32, BORDER));
                ui.spacing_mut().item_spacing.y = 2.0;
                paint::wordmark(ui);
                ui.add_space(22.0);
                for (i, group) in Page::NAV.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(18.0);
                    }
                    for &page in *group {
                        let badge = match page {
                            Page::Forks => self.fork_job.is_some(),
                            Page::WarmUp => self.warm_due() && self.dump.is_ok(),
                            Page::Updates => matches!(self.updater, Updater::Available(_)),
                            Page::Log => self.results.iter().any(|(_, r)| r.is_err()),
                            _ => false,
                        };
                        if nav_item(ui, page.label(), self.page == page, badge).clicked() {
                            self.page = page;
                        }
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let note = match &self.updater {
                        Updater::Available(m) => format!("Update {} ready", m.version),
                        Updater::Installing(_) => "Installing update…".into(),
                        Updater::Checking(_) => "Checking for updates…".into(),
                        Updater::Off => "Updates off".into(),
                        Updater::Idle => "Up to date".into(),
                    };
                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("v{}  ·  {note}", self.dirs.version())).size(11.0).color(FAINT));
                    });
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        let link = ui.add(egui::Label::new(RichText::new("Source on GitHub ↗").size(12.0).color(MUTED)).sense(Sense::click()));
                        if link.hovered() {
                            ui.painter().hline(link.rect.x_range(), link.rect.bottom(), Stroke::new(1.0_f32, MUTED));
                        }
                        if link.on_hover_text(REPO_URL).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(REPO_URL));
                        }
                    });
                });
            });
    }

    fn bottom_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("bar")
            .exact_height(76.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 40, right: 24, top: 14, bottom: 14 }))
            .show(ctx, |ui| {
                let full = ui.max_rect().expand2(vec2(0.0, 14.0));
                ui.painter().with_clip_rect(full.expand2(vec2(40.0, 0.0))).hline((full.left() - 40.0)..=(full.right() + 24.0), full.top() + 0.5, Stroke::new(1.0_f32, BORDER));
                ui.horizontal_centered(|ui| {
                    let busy = self.job.is_some() || self.fork_job.is_some() || matches!(self.updater, Updater::Installing(_));
                    let blocked = self.rec.notes.iter().any(|n| n.level == Level::Stop);
                    let can = !busy && !blocked && self.launch().is_some();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(job) = &self.job {
                            let label = if self.current == Some(Task::Play) { "Stop game" } else { "Stop" };
                            let stop = egui::Button::new(RichText::new(label).size(14.0).strong())
                                .corner_radius(10)
                                .min_size(vec2(160.0, 46.0));
                            if ui.add(stop).clicked() {
                                job.cancel();
                            }
                        } else if paint::play_button(ui, "Play", vec2(160.0, 46.0), can).clicked() {
                            self.play();
                        }
                        ui.add_space(20.0);
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            self.status_text(ui, can, blocked);
                        });
                    });
                });
            });
    }

    fn status_text(&self, ui: &mut egui::Ui, can: bool, blocked: bool) {
        if let Some(task) = self.current {
            let (text, fraction) = match (&self.progress, task) {
                (_, Task::Play) => ("Game running".to_owned(), None),
                (Some((label, done, total)), _) if *total > 0 => {
                    (format!("{} — {label} {done}/{total}", task.name()), Some(*done as f32 / *total as f32))
                }
                _ => (format!("{}…", task.name()), None),
            };
            ui.label(RichText::new(text).color(TEXT));
            if let Some(fraction) = fraction {
                ui.add(egui::ProgressBar::new(fraction).fill(ACCENT).desired_height(4.0).corner_radius(2));
            }
            return;
        }
        if self.fork_job.is_some() {
            status_line(ui, Level::Info, "Building a Victory fork");
            return;
        }
        if let Some((level, text)) = &self.message {
            status_line(ui, *level, text);
            return;
        }
        if !self.dirs.has(self.cfg.engine) {
            status_line(ui, Level::Info, "Build a Victory fork to get started.");
        } else if blocked {
            status_line(ui, Level::Stop, "This PC cannot run the game: see System.");
        } else if self.dump.is_err() {
            status_line(ui, Level::Info, "Choose your game dump folder on the Play page.");
        } else if !can {
            status_line(ui, Level::Info, "Check the selected engine and any work in progress.");
        } else if self.cfg.warm_before_play && self.warm_due() {
            status_line(ui, Level::Info, "Ready — warm-up runs first (shaders and pipelines that are due).");
        } else {
            status_line(ui, Level::Good, "Ready to play.");
        }
    }

    /// The Play page's header: the selected engine, or first-run setup when
    /// there is none (other pages show it too until an engine is installed).
    fn engine_overview(&mut self, ui: &mut egui::Ui) {
        let current = self.cfg.engine;
        let installed = self.dirs.has(current);
        let name = short_text(self.selected_fork().map(|fork| fork.source.name()).unwrap_or_else(|| current.name()), 38);
        let revision = self.selected_fork().map(fork_revision);
        let mut chosen = current;
        let title = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).size(30.0).strong().color(TEXT));
        };
        if installed {
            eyebrow(ui, "ENGINE");
            ui.horizontal(|ui| {
                title(ui, &name);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(subtle("Manage")).clicked() {
                        self.page = Page::Forks;
                    }
                    ui.add_enabled_ui(self.job.is_none() && self.fork_job.is_none(), |ui| {
                        egui::ComboBox::from_id_salt("play-engine")
                            .selected_text("Switch engine")
                            .width(170.0)
                            .show_ui(ui, |ui| {
                                for engine in Engine::ALL.into_iter().filter(|&e| self.dirs.has(e)) {
                                    ui.selectable_value(&mut chosen, engine, engine.name());
                                }
                                for fork in &self.forks {
                                    ui.selectable_value(&mut chosen, fork.engine, format!("{} · {}", fork.source.name(), fork.source.branch));
                                }
                            });
                    });
                });
            });
            if let Some(revision) = &revision {
                ui.label(RichText::new(revision).monospace().color(MUTED));
                if let Some(subject) = self.selected_fork().and_then(|fork| fork.commit_subject.as_deref()) {
                    ui.label(RichText::new(short_text(subject, 72)).color(MUTED)).on_hover_text(subject);
                }
            } else if current == Engine::Razda4a {
                if let Some(preset) = self.razda4a_preset() {
                    ui.label(RichText::new(format!("Preset · {}", preset.title)).color(MUTED));
                }
            }
            ui.add_space(6.0);
            self.pc_facts(ui);
            if current == Engine::Razda4a && self.cfg.last_failed(current) {
                status_line(ui, Level::Warn, "The last session ended with an error. Safe Mode is available in Settings.");
            }
        } else if self.fork_job.is_some() {
            eyebrow(ui, "SETTING UP");
            title(ui, &format!("Building {}", forks::DEFAULT_NAME));
            let phase = self.fork_notice.as_ref().map_or("Starting…", |(_, text)| text.as_str());
            ui.label(RichText::new(format!("{phase}  ·  compiled on this PC, the first build takes a while.")).color(MUTED));
            ui.add_space(12.0);
            build_log(ui, &forks::log_path(&self.dirs), 150.0);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel build").clicked() && let Some(job) = &self.fork_job {
                    job.cancel();
                }
                if ui.add(subtle("Open Forks")).clicked() {
                    self.page = Page::Forks;
                }
            });
        } else {
            let failed = self.cfg.default_fork_started && matches!(self.fork_notice, Some((Level::Warn, _)));
            eyebrow(ui, if failed { "SETUP STOPPED" } else { "GET STARTED" });
            title(ui, &format!("Install {}", forks::DEFAULT_NAME));
            match &self.fork_notice {
                Some((Level::Warn, error)) if failed => status_line(ui, Level::Warn, error.clone()),
                _ => {
                    ui.label(RichText::new("Downloads the Victory fork's source and compiles it on this PC.").color(MUTED));
                }
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let idle = self.job.is_none() && !matches!(self.updater, Updater::Installing(_));
                if paint::play_button(ui, if failed { "Try again" } else { "Install" }, vec2(130.0, 38.0), idle).clicked() {
                    self.cfg.default_fork_started = true;
                    self.cfg.save(&self.dirs);
                    self.build_fork(forks::default_source());
                }
                ui.add_space(4.0);
                if ui.add(subtle("Other forks")).clicked() {
                    self.page = Page::Forks;
                }
            });
            let log = forks::log_path(&self.dirs);
            if failed && log.is_file() {
                ui.add_space(14.0);
                build_log(ui, &log, 150.0);
            }
        }
        ui.add_space(30.0);
        if current != chosen {
            self.set_engine(chosen);
        }
    }

    /// One line about this PC and how the selected engine is set up, then
    /// anything that needs attention.
    fn pc_facts(&self, ui: &mut egui::Ui) {
        let t = self.tuning();
        let mut parts: Vec<(String, Color32)> = Vec::new();
        if let Some(g) = self.hw.gpu() {
            parts.push((format!("{} · {}", g.name.split(" (").next().unwrap_or(&g.name), gb(g.vram)), MUTED));
        }
        if self.cfg.engine == Engine::Razda4a {
            if let Some(p) = self.razda4a_preset() {
                // The title up to its explanation: "Balanced", "Safe Mode / 8-12 GB VRAM".
                let short = p.title.split(" (").next().unwrap_or(&p.title);
                parts.push((short.to_owned(), if p.is_safe() { WARN } else { MUTED }));
                if self.cfg.razda4a.pc_fsr(p) {
                    parts.push((self.cfg.razda4a.active_fsr_4k(p).map_or("FSR", crate::engine::Fsr4k::label).to_owned(), MUTED));
                    if self.cfg.razda4a.framegen.unwrap_or(p.on("VICTORY_FIDELITYFX_FRAMEGEN")) {
                        parts.push(("Frame gen".into(), MUTED));
                    }
                }
            }
        } else if self.cfg.engine == Engine::Makita {
            parts.push((format!("{} class", self.rec.tier.name()), MUTED));
            parts.push((if self.cfg.auto { "Auto settings" } else { "Custom settings" }.into(), MUTED));
            let limit = match self.cfg.makita_window_limit {
                WindowLimit::Default => t.window_max,
                WindowLimit::Display => None,
                WindowLimit::Size(size) => Some(size),
            };
            if let Some((w, h)) = limit {
                parts.push((format!("up to {w}x{h}"), MUTED));
            }
            parts.push((if t.safe { "Safe mode" } else { "Fast mode" }.into(), if t.safe { WARN } else { MUTED }));
            if t.ray_tracing {
                parts.push(("Ray tracing".into(), MUTED));
            }
        }
        if !parts.is_empty() {
            facts(ui, &parts);
        }
        for n in self.rec.notes.iter().filter(|n| n.level >= Level::Warn) {
            status_line(ui, n.level, &n.text);
        }
    }

    fn forks_page(&mut self, ui: &mut egui::Ui) {
        let idle = self.fork_job.is_none() && self.job.is_none() && !matches!(self.updater, Updater::Installing(_));
        let mut request = None;
        let log = forks::log_path(&self.dirs);

        card(ui, "Installed", "", |ui| {
            let mut selected = None;
            let mut first = true;
            let mut sep = |ui: &mut egui::Ui| {
                if !std::mem::take(&mut first) {
                    divider(ui);
                }
            };
            for fork in &self.forks {
                sep(ui);
                ui.push_id(fork.engine.id(), |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(fork.source.name()).strong().color(TEXT));
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(fork_revision(fork)).monospace().color(MUTED));
                                let url = fork.source.url.trim_end_matches(".git");
                                ui.hyperlink_to(RichText::new("repository ↗").size(12.0).color(FAINT), url).on_hover_text(url);
                            });
                            if let Some(subject) = &fork.commit_subject {
                                ui.label(RichText::new(short_text(subject, 60)).color(MUTED)).on_hover_text(subject);
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.cfg.engine == fork.engine {
                                ui.label(RichText::new("✔  In use").color(GOOD));
                            } else if ui.add_enabled(idle, egui::Button::new("Use")).clicked() {
                                selected = Some(fork.engine);
                            }
                            if ui.add_enabled(idle, subtle("Rebuild")).on_hover_text("Fetch the branch again and rebuild").clicked() {
                                request = Some(fork.source.clone());
                            }
                        });
                    });
                });
            }
            for engine in Engine::ALL.into_iter().filter(|&e| self.dirs.has(e)) {
                sep(ui);
                ui.push_id(engine.id(), |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(engine.name()).strong().color(TEXT));
                            ui.label(RichText::new(engine.about()).size(12.5).color(MUTED));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.cfg.engine == engine {
                                ui.label(RichText::new("✔  In use").color(GOOD));
                            } else if ui.add_enabled(idle, egui::Button::new("Use")).clicked() {
                                selected = Some(engine);
                            }
                        });
                    });
                });
            }
            if first {
                ui.label(RichText::new("Nothing installed yet. Your first build will appear here.").color(MUTED));
            }
            if let Some(engine) = selected {
                self.set_engine(engine);
            }
        });

        card(ui, "Build from source", "Paste a GitHub or GitLab clone URL. Build scripts run on this PC, so use repositories you trust.", |ui| {
            ui.add_enabled_ui(idle, |ui| {
                ui.horizontal(|ui| {
                    let branch_w = 200.0;
                    ui.add(egui::TextEdit::singleline(&mut self.fork_url)
                        .hint_text("https://github.com/owner/project.git")
                        .margin(Margin::symmetric(10, 7))
                        .desired_width(ui.available_width() - branch_w - 10.0));
                    ui.add(egui::TextEdit::singleline(&mut self.fork_branch)
                        .hint_text("Branch (default)")
                        .margin(Margin::symmetric(10, 7))
                        .desired_width(branch_w));
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(idle && !self.fork_url.trim().is_empty(), primary("Clone and build", 14.0)).clicked() {
                    match forks::Source::parse(&self.fork_url, &self.fork_branch) {
                        Ok(source) => request = Some(source),
                        Err(error) => self.fork_notice = Some((Level::Warn, error)),
                    }
                }
                if let Some(job) = &self.fork_job {
                    if ui.button("Cancel build").clicked() {
                        job.cancel();
                    }
                }
            });
            if let Some((level, text)) = &self.fork_notice {
                status_line(ui, *level, text);
            }
            let tools = if cfg!(windows) { "Needs Git, Rust via rustup, and Visual Studio C++ Build Tools with a Windows SDK." }
                else { "Needs Git, Rust via rustup, cargo-xwin, and LLVM with clang-cl, lld-link and llvm-lib." };
            ui.label(RichText::new(tools).size(12.0).color(FAINT));
        });

        if self.fork_job.is_some() || log.is_file() {
            let building = self.fork_job.is_some();
            let failed = matches!(self.fork_notice, Some((Level::Warn, _)));
            card(ui, "Build log", if building { "Live output from Git and Cargo." } else { "Output of the last build." }, |ui| {
                egui::CollapsingHeader::new(RichText::new(if building { "Building…" } else if failed { "Last build failed" } else { "Last build" }).color(MUTED))
                    .id_salt("fork-build-log")
                    .default_open(building || failed)
                    .open(building.then_some(true))
                    .show_unindented(ui, |ui| build_log(ui, &log, 320.0));
            });
        }
        if let Some(source) = request {
            self.build_fork(source);
        }
    }

    fn donation_page(&self, ui: &mut egui::Ui) {
        const ADDRESS: &str = "bc1qk85c3n42p3a7d540zqn54dz3spaa5ccd5rf0pm";
        card(ui, "Bitcoin", "Send BTC on Bitcoin mainnet to the project’s public wallet.", |ui| {
            ui.horizontal(|ui| {
                egui::Frame::new().fill(DEEP).corner_radius(8).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(ADDRESS).monospace().size(13.0).color(TEXT)).selectable(true));
                });
                let copied = ui.data(|data| data.get_temp::<bool>(egui::Id::new("wallet-copied"))) == Some(true);
                if ui.add(primary(if copied { "Copied" } else { "Copy address" }, 14.0)).clicked() {
                    ui.ctx().copy_text(ADDRESS.to_owned());
                    ui.data_mut(|data| data.insert_temp(egui::Id::new("wallet-copied"), true));
                }
            });
        });
        card(ui, "Credits", "", |ui| {
            let credit = |ui: &mut egui::Ui, link: &str, url: &str, text: &str| {
                ui.horizontal_wrapped(|ui| {
                    ui.hyperlink_to(RichText::new(link).strong(), url);
                    ui.label(RichText::new(text).color(MUTED));
                });
            };
            credit(ui, "makita-vi/makita-launcher", REPO_URL, "this launcher’s source code (GPL-3.0).");
            credit(ui, "RAZDA4A XEN by crossducking", crate::engine::RAZDA4A_URL, "the Victory fork behind the RAZDA4A engine and its presets.");
            credit(ui, "iconicpink-blue by neverresetbr", prompts::PACK_URL, "the keyboard and mouse prompt icons used by PC button prompts.");
        });
    }

    fn play_page(&mut self, ui: &mut egui::Ui) {
        self.engine_overview(ui);
        card(ui, "Game", "Your own dump of the Xbox Series game, version 1.0.2.1. It is only read.", |ui| {
            let mut changed = false;
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut self.dump_text)
                    .hint_text("Folder that holds game_scarlett_master.exe")
                    .margin(Margin::symmetric(10, 7))
                    .desired_width(ui.available_width() - 100.0);
                changed |= ui.add(edit).lost_focus();
                if ui.add_enabled(self.picker.is_none(), egui::Button::new("Browse…").min_size(vec2(90.0, 32.0))).clicked() {
                    self.browse();
                }
            });
            if changed {
                self.set_dump();
            }
            match (&self.dump, self.dump_version.as_deref()) {
                (Ok(_), Some(game::TESTED_VERSION)) => status_line(ui, Level::Good, format!("Found, version {}", game::TESTED_VERSION)),
                (Ok(_), v) => status_line(
                    ui,
                    Level::Warn,
                    format!("Version {}; this build is made for {}. It may not start.", v.unwrap_or("unknown"), game::TESTED_VERSION),
                ),
                (Err(e), _) if !e.is_empty() => status_line(ui, Level::Info, e.clone()),
                _ => {}
            }
            if cfg!(target_os = "linux") {
                divider(ui);
                let current = self.proton();
                if self.hw.protons.is_empty() {
                    status_line(ui, Level::Warn, "No usable Proton runtime found.");
                } else {
                    let before = self.cfg.proton.clone();
                    row(ui, "Proton", "The compatibility layer the game runs in.", |ui| {
                        egui::ComboBox::from_id_salt("proton")
                            .width(240.0)
                            .selected_text(current.as_ref().map_or_else(String::new, crate::hw::Proton::label))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.cfg.proton, None, "Automatic");
                                for p in &self.hw.protons {
                                    ui.selectable_value(&mut self.cfg.proton, Some(p.dir.clone()), p.label());
                                }
                            });
                    });
                    if self.cfg.proton != before {
                        self.cfg.save(&self.dirs);
                        self.refresh();
                    }
                }
            }
            if self.quick_overlay.available {
                divider(ui);
                let help = if self.in_game_shortcut() {
                    "F6 while playing. Arrow keys change, Tab switches pages, Esc closes."
                } else {
                    "Edit the shared settings before playing."
                };
                row(ui, "In-game settings", help, |ui| {
                    let edit = if self.quick_overlay.picture { "Open" } else { "Edit controls" };
                    if ui.button(edit).clicked() {
                        self.show_quick_settings();
                    }
                });
                if self.quick_overlay.configurable_shortcut {
                    row(ui, "In-game shortcut", "F6 / Win+R opens the settings overlay. Applies on the next launch.", |ui| {
                        if toggle(ui, &mut self.cfg.quick_shortcut).changed() {
                            self.cfg.save(&self.dirs);
                        }
                    });
                } else {
                    ui.label(RichText::new("A compatible engine rebuild is needed to change the in-game shortcut.").size(12.0).color(FAINT));
                }
            }
        });

        if !self.dirs.has(self.cfg.engine) {
            return;
        }
        let s = self.status.clone();
        let mut steps: Vec<(bool, &str, String)> = vec![(self.dump.is_ok(), "Game files", if self.dump.is_ok() { "found" } else { "choose the folder above" }.into())];
        if let Some(fast) = s.fast_wine {
            steps.push((fast, "Faster wineserver", if fast { "in use" } else { "optional, set up by the warm-up" }.into()));
            steps.push((s.prefix_ready, "Wine prefix", if s.prefix_ready { "ready" } else { "created by the warm-up" }.into()));
        }
        if s.shaders_supported {
            steps.push((s.shaders_ready, "Shaders", if s.shaders_ready { "translated for this version" } else { "a few minutes, once per version" }.into()));
        }
        if s.pipelines_supported {
            let (ready, detail) = pipeline_step(&s);
            steps.push((ready, "Pipelines", detail));
        }
        let all_ready = steps.iter().all(|(done, _, _)| *done);
        let subtitle = if self.cfg.warm_before_play { "Missing steps run automatically when you press Play." } else { "Run the warm-up so the game does not stutter while it compiles." };
        card(ui, "Before you play", if all_ready { "" } else { subtitle }, |ui| {
            if all_ready {
                status_line(ui, Level::Good, "Everything is prepared.");
            } else {
                for (done, name, detail) in &steps {
                    check_row(ui, *done, name, detail);
                }
                ui.add_space(6.0);
                let idle = self.job.is_none() && self.fork_job.is_none() && self.launch().is_some();
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle, egui::Button::new("Prepare now")).clicked() {
                        self.warm_up(false);
                    }
                    if ui.add(subtle("Warm-up options")).clicked() {
                        self.page = Page::WarmUp;
                    }
                });
            }
        });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        if let Some(tab) = segmented(ui, &["General", "Advanced"], usize::from(self.advanced.open)) {
            self.advanced.open = tab == 1;
        }
        ui.add_space(18.0);
        if self.advanced.open {
            self.advanced_page(ui);
            return;
        }
        if !self.dirs.has(self.cfg.engine) {
            self.engine_overview(ui);
            return;
        }
        if let Engine::Fork(id) = self.cfg.engine {
            self.fork_settings(ui, id);
            return;
        }
        if self.cfg.engine == Engine::Razda4a {
            self.fork_auto_card(ui, self.cfg.razda4a.preset.is_empty());
        }
        self.game_window_card(ui, true);
        if self.cfg.engine == Engine::Razda4a {
            if self.quick_overlay.picture {
                self.picture_card(ui);
            }
            self.razda4a_picture_card(ui);
            self.razda4a_card(ui);
            return;
        }
        if self.quick_overlay.picture {
            self.picture_card(ui);
        }
        let rec_tuning = self.rec.tuning.clone();
        let gpu_rt = self.hw.gpu().is_some_and(|g| g.ray_tracing);
        card(ui, "Engine settings", "", |ui| {
            let auto = self.cfg.auto;
            row(
                ui,
                if auto { "Auto" } else { "Custom" },
                &if auto {
                    format!("Best for this PC ({} class); follows the hardware. Choose Custom to change the settings below.", self.rec.tier.name())
                } else {
                    "Started from Auto. Change what you like below.".to_owned()
                },
                |ui| match segmented(ui, &["Auto", "Custom"], if auto { 0 } else { 1 }) {
                    Some(0) => {
                        self.cfg.auto = true;
                        self.cfg.save(&self.dirs);
                    }
                    Some(_) => {
                        self.cfg.auto = false;
                        self.cfg.tuning = rec_tuning.clone();
                        self.cfg.save(&self.dirs);
                    }
                    None => {}
                },
            );
        });
        let auto = self.cfg.auto;
        let mut t: Tuning = if auto { rec_tuning } else { self.cfg.tuning.clone() };
        let before = t.clone();
        ui.add_enabled_ui(!auto, |ui| {
            card(ui, "Frame rate", "", |ui| {
                row(ui, "Frame counter", "Shown in the game; F3 toggles it.", |ui| {
                    toggle(ui, &mut t.show_fps);
                });
                row(ui, "60 FPS menus", "Experimental: what the game ties to its frame rate may run faster.", |ui| {
                    toggle(ui, &mut t.menus_60);
                });
            });
            card(ui, "Rendering", "", |ui| {
                row(ui, "Safe mode", "Without the newer, faster ways. Try it after a crash or a broken picture.", |ui| {
                    toggle(ui, &mut t.safe);
                });
                row(ui, "Ray tracing", if gpu_rt { "The game's ray-traced indirect light: lit interiors, about a third slower." } else { "This card has no ray tracing." }, |ui| {
                    ui.add_enabled_ui(gpu_rt, |ui| toggle(ui, &mut t.ray_tracing));
                });
            });
            card(ui, "Start-up", "Fewer missing draws and textures in the first minutes.", |ui| {
                row(ui, "Load warmed pipelines first", "Pipelines built by the warm-up are made before the first frame.", |ui| {
                    toggle(ui, &mut t.preload_pipelines);
                });
                row(ui, "Extra texture upload time", "Given to early texture queues in the first three minutes.", |ui| {
                    ui.add(egui::Slider::new(&mut t.texture_preload_ms, 0..=30000).step_by(1000.0).suffix(" ms"));
                });
            });
            card(ui, "Graphics memory", "Measured on Linux with Resizable BAR; off by default on Windows.", |ui| {
                row(ui, "Title windows in mapped VRAM", "Buffers the processor writes go straight to the card.", |ui| {
                    ui.add(egui::Slider::new(&mut t.bar_mb, 0..=6144).step_by(512.0).suffix(" MB"));
                });
                let mut all = t.card_buffers_min_kb > 0;
                row(ui, "Every title buffer on the card", "Small buffers too, so shaders do not read them over the bus.", |ui| {
                    if toggle(ui, &mut all).changed() {
                        t.card_buffers_min_kb = if all { 64 } else { 0 };
                    }
                });
            });
            if cfg!(not(windows)) {
                card(ui, "Network", "", |ui| {
                    row(ui, "Run without network", "The game is started in a network namespace of its own.", |ui| {
                        toggle(ui, &mut t.offline);
                    });
                });
            }
        });
        if !auto && t != before {
            self.cfg.tuning = t;
            self.cfg.save(&self.dirs);
        }
    }

    fn fork_settings(&mut self, ui: &mut egui::Ui, id: u64) {
        let Some(fork) = self.selected_fork() else { return };
        let features = fork.features.clone();
        let mut choice = self.cfg.forks.get(&id).cloned().unwrap_or_default();
        self.fork_auto_card(ui, choice.preset.is_empty());
        if features.window || cfg!(not(windows)) {
            self.game_window_card(ui, features.window);
        }
        let original = choice.clone();
        if !self.fork_presets.is_empty() {
            let name = self.pick_preset(&self.fork_presets, &choice.preset).map_or("Branch default", |preset| preset.title.as_str());
            let label = if choice.preset.is_empty() { format!("Auto ({name})") } else { name.to_owned() };
            card(ui, "Branch presets", "Settings are read from the repository’s RAZDA4A launch profiles.", |ui| {
                egui::ComboBox::from_id_salt("fork-preset").selected_text(label).show_ui(ui, |ui| {
                    ui.selectable_value(&mut choice.preset, String::new(), "Auto");
                    for preset in &self.fork_presets {
                        ui.selectable_value(&mut choice.preset, preset.file.clone(), &preset.title);
                    }
                });
            });
        }
        if features.output {
            let help = if self.quick_overlay.picture { "Used when Quick settings leaves the output at Game default." } else { "Applies at the next launch." };
            let default = if self.auto_fork_tuning(&choice.preset).is_some() { "Auto" } else { "Branch default" };
            card(ui, "Render resolution", help, |ui| {
                output_picker(ui, "fork-output", &mut choice.output, default, None);
            });
        }
        if self.quick_overlay.picture {
            self.picture_card(ui);
        }
        if choice != original {
            self.cfg.forks.insert(id, choice);
            self.cfg.save(&self.dirs);
        }
    }

    fn fork_auto_card(&mut self, ui: &mut egui::Ui, preset_is_auto: bool) {
        let help = if preset_is_auto {
            "Uses your CPU, memory, GPU and display to set supported launch defaults."
        } else {
            "Select the Auto preset to apply hardware-based settings."
        };
        card(ui, "Hardware tuning", "", |ui| {
            row(ui, "Tune automatically", help, |ui| {
                if toggle(ui, &mut self.cfg.auto_fork_tuning).changed() {
                    self.cfg.save(&self.dirs);
                    self.refresh();
                }
            });
        });
    }

    fn game_window_card(&mut self, ui: &mut egui::Ui, window_limit_available: bool) {
        let (limit, default) = match self.cfg.engine {
            Engine::Makita => {
                let label = if self.cfg.auto { "Auto" } else { "Custom default" };
                let default = self.tuning().window_max.map_or_else(|| label.to_owned(), |size| format!("{label} ({})", size_text(size)));
                (&mut self.cfg.makita_window_limit, default)
            }
            Engine::Razda4a => {
                let default = if self.auto_fork_tuning(&self.cfg.razda4a.preset).is_some() {
                    "Auto".into()
                } else { self.razda4a_preset().and_then(|p| p.get("VICTORY_WINDOW_MAX"))
                    .and_then(crate::tune::parse_size)
                    .map_or_else(|| "Preset default".to_owned(), |size| format!("Preset ({})", size_text(size))) };
                (&mut self.cfg.razda4a.window_limit, default)
            }
            Engine::Fork(id) => {
                let choice = self.cfg.forks.entry(id).or_default();
                let default = if self.cfg.auto_fork_tuning && choice.preset.is_empty() { "Auto" } else { "Branch default" };
                (&mut choice.window, default.into())
            }
        };
        let old_limit = *limit;
        let old_gamescope = self.cfg.gamescope;
        card(ui, "Game window", "Applies at the next launch.", |ui| {
            if window_limit_available {
                row(ui, "Window size limit", "Caps the window or Gamescope session.", |ui| {
                    let label = match *limit {
                        WindowLimit::Default => default.clone(),
                        WindowLimit::Display => "Fit to display".into(),
                        WindowLimit::Size(size) => size_text(size),
                    };
                    egui::ComboBox::from_id_salt("window-size").width(190.0).selected_text(label).show_ui(ui, |ui| {
                        ui.selectable_value(limit, WindowLimit::Default, &default);
                        ui.selectable_value(limit, WindowLimit::Display, "Fit to display");
                        for size in RESOLUTIONS {
                            ui.selectable_value(limit, WindowLimit::Size(size), size_text(size));
                        }
                    });
                });
            }
            if cfg!(not(windows)) {
                row(ui, "Use Gamescope", "Requires Gamescope. Runs fullscreen with relative mouse capture.", |ui| {
                    toggle(ui, &mut self.cfg.gamescope);
                });
            }
        });
        if *limit != old_limit || self.cfg.gamescope != old_gamescope {
            self.cfg.save(&self.dirs);
        }
    }

    /// RAZDA4A's bundled presets.
    fn razda4a_card(&mut self, ui: &mut egui::Ui) {
        let auto_pick = self.pick_preset(&self.presets, "").map(|p| p.title.clone()).unwrap_or_default();
        let mut c = self.cfg.razda4a.clone();
        card(ui, "RAZDA4A XEN preset", "", |ui| {
            let presets = self.presets.clone();
            let width = ui.available_width();
            if preset(ui, width, c.preset.is_empty(), "Auto", &format!("Now: {auto_pick}")) {
                c.preset.clear();
            }
            for p in &presets {
                ui.add_space(6.0);
                let text = if cfg!(target_os = "linux") && p.file.contains("low_commit") {
                    "This preset uses RAM-backed game memory under Proton."
                } else {
                    &p.text
                };
                if preset(ui, width, c.preset == p.file, &p.title, text) {
                    c.preset = p.file.clone();
                }
            }
            if cfg!(target_os = "linux") {
                ui.label(RichText::new("RAZDA4A uses RAM-backed game memory under Proton.").color(MUTED));
            }
        });
        if c.preset != self.cfg.razda4a.preset {
            self.cfg.razda4a.preset = c.preset;
            self.cfg.save(&self.dirs);
        }
    }

    fn razda4a_picture_card(&mut self, ui: &mut egui::Ui) {
        let chosen = self.razda4a_preset().cloned();
        let mut c = self.cfg.razda4a.clone();
        let auto = self.auto_fork_tuning(&c.preset).is_some();
        card(ui, "Render resolution and FSR", "Applies at the next launch.", |ui| {
            let Some(p) = &chosen else {
                status_line(ui, Level::Stop, "No preset found in razda4a/: reinstall.");
                return;
            };
            let linux = cfg!(not(windows));
            let fsr_help = if linux {
                "AMD FSR upscaling of the game's picture. Under Proton the driver offers FSR 3.1.6 in place of FSR 4.1.2 ML."
            } else {
                "AMD FSR 4.1.2 ML upscaling of the game's picture (FSR 3.1 on cards without FSR 4)."
            };
            let mut fsr = c.pc_fsr(p);
            row(ui, "FSR upscaling", fsr_help, |ui| {
                if toggle(ui, &mut fsr).changed() {
                    c.fsr = Some(fsr);
                }
            });
            row(ui, "FSR quality", "The 4K modes use the experimental Series X FSR profile and require a supported game build.", |ui| {
                ui.add_enabled_ui(fsr, |ui| {
                    use crate::engine::Fsr4k;
                    let label = c.fsr_4k.map_or("Game default", Fsr4k::label);
                    egui::ComboBox::from_id_salt("razda-fsr-quality").width(190.0).selected_text(label).show_ui(ui, |ui| {
                        ui.selectable_value(&mut c.fsr_4k, None, "Game default");
                        for mode in Fsr4k::ALL {
                            ui.selectable_value(&mut c.fsr_4k, Some(mode), mode.label());
                        }
                    });
                });
            });
            let fixed = c.active_fsr_4k(p).map(|_| (3840, 2160));
            let default = match (auto, p.get("VICTORY_OUTPUT").and_then(crate::quick::parse_output)) {
                (true, _) => "Auto".to_owned(),
                (_, Some(size)) => format!("Preset ({})", size_text(size)),
                _ if p.console.as_deref() == Some("series-s") => "Preset (1080p)".to_owned(),
                _ => "Preset default".to_owned(),
            };
            row(ui, "Game output resolution", if fixed.is_some() { "Fixed at 3840x2160 by the selected FSR mode." } else { "The resolution the game outputs after upscaling." }, |ui| {
                output_picker(ui, "razda-output", &mut c.output, &default, fixed);
            });
            let mut fg = fsr && c.framegen.unwrap_or(!auto && p.on("VICTORY_FIDELITYFX_FRAMEGEN"));
            row(ui, "Frame generation", "Requires PC FSR. Generates frames between rendered frames.", |ui| {
                ui.add_enabled_ui(fsr, |ui| {
                    if toggle(ui, &mut fg).changed() {
                        c.framegen = Some(fg);
                    }
                });
            });
            if c.fsr.is_some() || c.fsr_4k.is_some() || c.framegen.is_some() {
                if ui.button("Reset FSR settings").clicked() {
                    c.fsr = None;
                    c.fsr_4k = None;
                    c.framegen = None;
                }
            }
        });
        if c != self.cfg.razda4a {
            self.cfg.razda4a = c;
            self.cfg.save(&self.dirs);
        }
    }

    /// The game's quick settings (`quick.ini`), the ones its F6 menu
    /// changes too: saved at once, read again each time this is drawn.
    fn picture_card(&mut self, ui: &mut egui::Ui) {
        let help = if self.in_game_shortcut() { "Press F6 in the game to open these settings while playing." } else { "Shared with the in-game overlay." };
        card(ui, "Quick settings", help, |ui| {
            self.picture_settings(ui);
        });
    }

    fn picture_settings(&mut self, ui: &mut egui::Ui) {
        use crate::quick::{FSR4_OUTPUT, Quick, SCALES};
        if self.job.is_some() {
            ui.label(if self.in_game_shortcut() { "Use the in-game menu during play." } else { "Edit these settings after the game closes." });
            return;
        }
        let mut q = Quick::load(&crate::quick::path(&self.dirs));
        let before = q.clone();
        ui.label(RichText::new("Live in the game").strong());
        ui.push_id("picture-settings", |ui| {
            row(ui, "FSR 1 scaling (experimental)", "Scales the game picture to the window.", |ui| {
                toggle(ui, &mut q.fsr);
            });
            row(ui, "FSR 1 sharpening (RCAS)", "0% turns sharpening off.", |ui| {
                ui.add_enabled(q.fsr, egui::Slider::new(&mut q.sharpness, 0..=100).step_by(10.0).suffix(" %"));
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Applies on next launch").strong());
            row(ui, "Frame generation (AMD FSR 3.1, experimental)", "Generates frames between rendered frames. Uses the game's AMD FSR 4 upscaler.", |ui| {
                toggle(ui, &mut q.framegen);
            });
            row(ui, "Game upscaler", if q.framegen { "Frame generation uses AMD FSR 4." } else { "Choose the game's temporal upscaler or experimental AMD FSR 4." }, |ui| {
                let name = |k: Option<u32>| match k {
                    None => "Game default",
                    Some(6) => "Game TAA",
                    Some(_) => "AMD FSR 4 (1080p)",
                };
                ui.add_enabled_ui(!q.framegen, |ui| {
                    let effective = if q.framegen { Some(7) } else { q.upscaler };
                    egui::ComboBox::from_id_salt("quick-upscaler").width(190.0).selected_text(name(effective)).show_ui(ui, |ui| {
                        for k in [None, Some(6), Some(7)] {
                            ui.selectable_value(&mut q.upscaler, k, name(k));
                        }
                    });
                });
            });
            let ffx = q.uses_game_fsr();
            row(ui, "Game output resolution", if ffx { "Fixed at 1920x1080 by the game's AMD FSR 4." } else { "The resolution the game outputs after upscaling." }, |ui| {
                output_picker(ui, "quick-output", &mut q.output, "Game default", ffx.then_some(FSR4_OUTPUT));
            });
            row(ui, "Game render scale", if ffx { "AMD FSR 4 in the game renders 1280x720 (its Quality mode), set by the game itself." } else { "The share of the output the game renders before its upscaler." }, |ui| {
                ui.add_enabled_ui(!ffx, |ui| {
                    let name = |s: Option<f32>| {
                        s.map_or("Game default (67%)".to_string(), |s| {
                            SCALES.iter().find(|(v, _)| (v - s).abs() < 0.005).map_or(format!("{:.0}%", s * 100.0), |(_, n)| (*n).to_string())
                        })
                    };
                    egui::ComboBox::from_id_salt("quick-scale").width(190.0).selected_text(name(q.render_scale)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut q.render_scale, None, name(None));
                        for (s, _) in SCALES {
                            ui.selectable_value(&mut q.render_scale, Some(s), name(Some(s)));
                        }
                    });
                });
            });
            if q != before {
                self.quick_notice = Some(match q.save(&self.dirs) {
                    Ok(()) => (Level::Good, "Saved.".into()),
                    Err(e) => (Level::Stop, e),
                });
            }
            if let Some((level, text)) = &self.quick_notice {
                status_line(ui, *level, text.as_str());
            }
        });
    }

    fn controls_page(&mut self, ui: &mut egui::Ui) {
        if !self.dirs.has(self.cfg.engine) {
            self.engine_overview(ui);
            return;
        }
        if self.selected_fork().is_some_and(|fork| !fork.features.controls) {
            card(ui, "Keyboard and mouse", "Makita did not find support for input.ini in this branch.", |_| {});
            return;
        }
        if self.quick_overlay.configurable_controls {
            row(ui, "Use saved controls", "Off starts with the engine's default bindings and mouse settings. Applies at the next launch.", |ui| {
                if toggle(ui, &mut self.cfg.custom_controls).changed() {
                    self.cfg.save(&self.dirs);
                }
            });
        } else if self.selected_fork().is_some() {
            ui.label(RichText::new("Rebuild this fork to check for support for switching to default controls.").color(MUTED));
        }
        let in_game = self.in_game_shortcut();
        let result = self.controls.get_or_insert_with(|| input::Editor::load(&self.dirs));
        let editor = match result {
            Ok(editor) => editor,
            Err(error) => {
                ui.colored_label(STOP, error.as_str());
                if ui.button("Retry").clicked() {
                    self.controls = None;
                }
                return;
            }
        };

        let mut save = false;
        let mut reload = false;
        // One bar for the whole page: it saves the mouse, bindings and hotkeys together.
        ui.horizontal(|ui| {
            ui.set_min_height(36.0);
            let dirty = editor.dirty();
            let help = if self.quick_overlay.configurable_controls && !self.cfg.custom_controls {
                "Your saved controls will apply when Use saved controls is on."
            } else if in_game {
                "Saved changes apply at launch. Press F6 in the game to edit controls live."
            } else {
                "Saved changes apply at the next launch."
            };
            match &self.controls_notice {
                Some((Level::Stop, notice)) => status_line(ui, Level::Stop, notice.as_str()),
                _ if dirty => status_line(ui, Level::Warn, "Unsaved changes"),
                Some((level, notice)) => status_line(ui, *level, format!("{notice} {help}")),
                None => {
                    ui.label(RichText::new(help).color(MUTED));
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                save = ui.add_enabled(dirty, primary("Save", 14.0)).on_hover_text("Ctrl+S").clicked();
                reload = ui.add(subtle(if dirty { "Discard" } else { "Reload from disk" })).clicked();
            });
        });
        ui.add_space(18.0);
        card(ui, "Mouse", "", |ui| {
            let m = &mut editor.mouse;
            row(ui, "Mouse sensitivity", "1.0 is the default. Higher values turn faster.", |ui| {
                ui.add(
                    egui::Slider::new(&mut m.sensitivity, 0.01..=5.0)
                        .logarithmic(true)
                        .clamping(egui::SliderClamping::Edits)
                        .max_decimals(3),
                );
            });
            row(ui, "Invert look up/down", "", |ui| {
                toggle(ui, &mut m.invert_y);
            });
            row(ui, "Smoothing", "Higher is smoother and slower to stop.", |ui| {
                ui.add(egui::Slider::new(&mut m.smoothing_ms, 0.0..=200.0).step_by(5.0).suffix(" ms"));
            });
            row(ui, "Dead zone start", "Where the smallest movement starts, past the game's own stick dead zone. Lower it if you lowered the game's.", |ui| {
                ui.add(egui::Slider::new(&mut m.deadzone, 0.0..=0.6).step_by(0.05));
            });
            row(ui, "Response curve", "1 is linear; above 1 small movements are finer.", |ui| {
                ui.add(egui::Slider::new(&mut m.curve, 0.3..=3.0).step_by(0.1));
            });
            row(ui, "Hold the cursor in the window", "Hidden and held while the game is in front; the release key frees it.", |ui| {
                toggle(ui, &mut m.capture);
            });
            row(ui, "Classic control scheme", "Match the game's Settings > Control Scheme: run on A, jump on X.", |ui| {
                toggle(ui, &mut m.classic);
            });
        });

        card(ui, "Keyboard and mouse bindings", "Separate keys with commas. Clear the field to unbind it.", |ui| {
            const SECTIONS: [(&str, &str); 3] = [("foot", "On foot"), ("vehicle", "Vehicle"), ("classic", "Classic on foot")];
            let at = SECTIONS.iter().position(|(s, _)| *s == editor.section).unwrap_or(0);
            if let Some(i) = segmented(ui, &SECTIONS.map(|(_, label)| label), at) {
                editor.section = SECTIONS[i].0;
            }
            ui.label(RichText::new("Examples for key names are W, LShift, Space, Mouse1, and WheelUp.").color(MUTED));
            if editor.section == "classic" {
                ui.label(RichText::new("Classic bindings apply when scheme = classic in input.ini.").color(MUTED));
            }
            ui.add_space(6.0);
            let section = editor.section;
            for &(key, label) in input::BINDINGS {
                let inherited = if section == "foot" {
                    String::new()
                } else {
                    editor.values[&("foot", key)].clone().unwrap_or_default()
                };
                let field = editor.values.get_mut(&(section, key)).unwrap();
                ui.push_id((section, key), |ui| {
                    row(ui, label, "", |ui| {
                        if section == "foot" {
                            let mut binding = field.as_deref().unwrap_or_default().to_owned();
                            if binding_edit(ui, &mut binding).changed() {
                                *field = Some(binding);
                            }
                        } else if let Some(binding) = field {
                            let inherit = ui.button("Inherit").on_hover_text("Use the on-foot binding").clicked();
                            binding_edit(ui, binding);
                            if inherit {
                                *field = None;
                            }
                        } else {
                            if ui.button("Override").clicked() {
                                *field = Some(inherited.clone());
                            }
                            let preview = if inherited.is_empty() { "unbound" } else { &inherited };
                            ui.label(RichText::new(format!("On foot · {preview}")).color(MUTED));
                        }
                    });
                });
            }
        });
        card(ui, "Hotkeys", "Use one keyboard key per hotkey. Leave blank to disable it.", |ui| {
            for &(key, label) in input::HOTKEYS {
                let field = editor.values.get_mut(&("options", key)).unwrap();
                ui.push_id(key, |ui| {
                    row(ui, label, "", |ui| {
                        let mut binding = field.as_deref().unwrap_or_default().to_owned();
                        if binding_edit(ui, &mut binding).changed() {
                            *field = Some(binding);
                        }
                    });
                });
            }
        });
        save |= ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
        if reload {
            self.controls = None;
            self.controls_notice = None;
        } else if save && editor.dirty() {
            let result = input::input_path(&self.dirs).and_then(|path| {
                if path != editor.path {
                    return Err("The game’s input file changed. Reload before saving.".into());
                }
                editor.save()
            });
            self.controls_notice = Some(match result {
                Ok(()) => (Level::Good, "Controls saved.".into()),
                Err(error) => (Level::Stop, error),
            });
        }
    }

    fn tweaks_page(&mut self, ui: &mut egui::Ui) {
        let working = self.prompts_job.is_some();
        let plan = self.prompts_plan();
        let cached = plan.as_ref().is_ok_and(|plan| plan.ready().is_some());
        let active = self.cfg.pc_prompts && cached;
        card(ui, "PC button prompts", "Show your primary on-foot keyboard and mouse bindings in the game's button prompts.", |ui| {
            ui.label("The same artwork appears while driving or using a controller. Apply again after changing the on-foot keys you want shown.");
            ui.add_space(4.0);
            ui.label("Building a new patch downloads the verified icon pack tools and needs Python 3.9+ and about 459 MiB of disk space.");
            ui.hyperlink_to("iconicpink-blue by neverresetbr", prompts::PACK_URL);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let available = !working && !matches!(self.updater, Updater::Installing(_));
                if ui.add_enabled(available && plan.is_ok() && !active, primary("Apply PC prompts", 14.0)).clicked() {
                    self.apply_prompts();
                }
                if ui.add_enabled(available && self.cfg.pc_prompts, subtle("Revert to Xbox prompts")).clicked() {
                    self.revert_prompts();
                }
            });
            if !working {
                if let Err(error) = &plan {
                    status_line(ui, Level::Warn, error);
                } else if active {
                    status_line(ui, Level::Good, "PC prompts selected for the next launch.");
                } else if self.cfg.pc_prompts {
                    status_line(ui, Level::Warn, "Apply again for this dump and binding set. The next launch will use Xbox prompts until then.");
                } else {
                    status_line(ui, Level::Info, "Xbox prompts selected for the next launch.");
                }
            }
            if let Some((level, text)) = &self.prompts_notice {
                if working || *level == Level::Warn {
                    status_line(ui, *level, text);
                }
            }
        });
    }

    fn saves_page(&mut self, ui: &mut egui::Ui) {
        if !self.saves.loaded {
            self.saves.refresh(&self.dirs.data, &self.dirs.state);
            // Looked for once per launcher start, in the background.
            if self.saves.places.is_none() && !self.saves.searching() {
                self.saves.search(&self.dirs.data, &self.dirs.state, &self.dirs.prefix);
            }
        }
        // Saves change only while no game runs; everything here backs up before it writes.
        let running = self.job.is_some();
        let why = "Close the game first";
        let mut act = None;
        let confirm_id = egui::Id::new("saves-confirm");
        let confirm: Option<String> = ui.data(|d| d.get_temp(confirm_id));
        let mut confirm_next = confirm.clone();

        card(ui, "Your saves", "One folder shared by every engine and fork you play from this launcher.", |ui| {
            if self.saves.saves.is_empty() {
                ui.label(RichText::new("No saves yet. Play once, or bring in saves from another fork below.").color(MUTED));
            }
            for (i, save) in self.saves.saves.iter().enumerate() {
                if i > 0 {
                    divider(ui);
                }
                let key = format!("save:{}", save.rel.display());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(&save.label).color(if save.is_progress() { TEXT } else { MUTED }));
                        let mut parts = vec![save.kind().to_owned(), engine_ago(save.time), size(save.bytes)];
                        if save.label != save.name {
                            parts.push(save.name.clone());
                        }
                        ui.label(RichText::new(parts.join("  ·  ")).size(12.0).color(FAINT));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if confirm.as_deref() == Some(&key) {
                            if ui.add_enabled(!running, subtle("Confirm delete")).on_disabled_hover_text(why).clicked() {
                                act = Some(SaveAction::Delete(i));
                                confirm_next = None;
                            }
                        } else if ui.add_enabled(!running, subtle("Delete")).on_hover_text("Backed up first, so a backup can bring it back.").on_disabled_hover_text(why).clicked() {
                            confirm_next = Some(key);
                        }
                    });
                });
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.saves.saves.is_empty(), primary("Back up now", 14.0)).clicked() {
                    act = Some(SaveAction::BackUp);
                }
                if ui.add(subtle("Open folder")).clicked() {
                    sys::open(&self.dirs.data);
                }
            });
            divider(ui);
            row(ui, "Back up before each play", "Keeps the last 10 of these. Skipped when nothing changed since the last backup.", |ui| {
                if toggle(ui, &mut self.cfg.backup_before_play).changed() {
                    self.cfg.save(&self.dirs);
                }
            });
        });

        card(ui, "Saves from other forks", "Every Victory fork stores saves the same way. Forks run on their own keep them in a data folder next to their exe, in Victory's default folder, or where victory.toml points. Bringing saves in keeps the newer copy of each save, and backs up yours first.", |ui| {
            ui.horizontal(|ui| {
                let searching = self.saves.searching();
                let label = if self.saves.places.is_some() { "Search again" } else { "Find saves on this PC" };
                if ui.add_enabled(!searching, primary(label, 14.0)).clicked() {
                    act = Some(SaveAction::Search);
                }
                if ui.add_enabled(self.saves.picker.is_none(), subtle("Add a folder…")).on_hover_text("A fork's folder, or the data folder it keeps saves in").clicked() {
                    act = Some(SaveAction::AddFolder);
                }
                if searching {
                    ui.label(RichText::new("Looking through your folders…").color(MUTED));
                }
            });
            let Some(places) = &self.saves.places else { return };
            ui.add_space(6.0);
            if places.is_empty() {
                ui.label(RichText::new("No other saves found. If a fork keeps them somewhere else, use Add a folder.").color(MUTED));
            }
            for (i, place) in places.iter().enumerate() {
                divider(ui);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.set_max_width((ui.available_width() - 260.0).max(220.0));
                        ui.label(RichText::new(&place.label).color(TEXT));
                        let summary = match place.saves.iter().filter(|s| s.is_progress()).count() {
                            _ if place.saves.is_empty() => "No saves yet".to_owned(),
                            0 => format!("Profile only  ·  {}", engine_ago(place.newest())),
                            n => {
                                let latest = place.saves.iter().find(|s| s.is_progress()).map(|s| s.label.clone()).unwrap_or_default();
                                format!("{n} save{}  ·  latest {}  ·  {latest}", if n == 1 { "" } else { "s" }, engine_ago(place.newest()))
                            }
                        };
                        ui.label(RichText::new(summary).size(12.5).color(MUTED));
                        ui.add(egui::Label::new(RichText::new(place.data.display().to_string()).size(11.0).color(FAINT)).truncate());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if place.custom && ui.add(subtle("Remove")).on_hover_text("Forget this folder. Its files stay.").clicked() {
                            act = Some(SaveAction::Forget(i));
                        }
                        if ui.add(subtle("Open")).clicked() {
                            sys::open(if place.data.is_dir() { &place.data } else { place.data.parent().unwrap_or(&place.data) });
                        }
                        if ui.add_enabled(!running && !self.saves.saves.is_empty(), subtle("Send mine"))
                            .on_hover_text("Copy your saves there, newer copies win. That folder's saves are backed up here first.")
                            .on_disabled_hover_text(if running { why } else { "You have no saves to send" }).clicked()
                        {
                            act = Some(SaveAction::Send(i));
                        }
                        if ui.add_enabled(!running && !place.saves.is_empty(), primary("Bring in", 13.0)).on_disabled_hover_text(why).clicked() {
                            act = Some(SaveAction::BringIn(i));
                        }
                    });
                });
            }
        });

        card(ui, "Backups", "Taken before each play and before the launcher changes any saves. Restoring backs up the current saves first.", |ui| {
            if self.saves.backups.is_empty() {
                ui.label(RichText::new("No backups yet.").color(MUTED));
            }
            const SHOWN: usize = 12;
            for (i, backup) in self.saves.backups.iter().enumerate().take(SHOWN) {
                if i > 0 {
                    divider(ui);
                }
                let key = format!("backup:{}", backup.dir.display());
                let elsewhere = !backup.origin.as_os_str().is_empty() && backup.origin != self.dirs.data;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(if backup.reason.is_empty() { "Backup" } else { &backup.reason }).color(TEXT));
                        let mut parts = vec![engine_ago(backup.time), format!("{} save{}", backup.saves, if backup.saves == 1 { "" } else { "s" })];
                        if elsewhere {
                            parts.push(format!("from {}", backup.origin.display()));
                        }
                        ui.label(RichText::new(parts.join("  ·  ")).size(12.0).color(FAINT));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if confirm.as_deref() == Some(&key) {
                            if ui.add(subtle("Confirm delete")).clicked() {
                                act = Some(SaveAction::DeleteBackup(i));
                                confirm_next = None;
                            }
                        } else if ui.add(subtle("Delete")).clicked() {
                            confirm_next = Some(key);
                        }
                        let to = if elsewhere { "Put these saves back in the folder they came from." } else { "Replace your saves with these." };
                        if ui.add_enabled(!running, subtle("Restore")).on_hover_text(to).on_disabled_hover_text(why).clicked() {
                            act = Some(SaveAction::Restore(i));
                        }
                    });
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if self.saves.backups.len() > SHOWN {
                    ui.label(RichText::new(format!("{} older backups in the folder.", self.saves.backups.len() - SHOWN)).color(MUTED));
                }
                if ui.add(subtle("Open backups folder")).clicked() {
                    let root = saves::Manager::root(&self.dirs.state);
                    let _ = std::fs::create_dir_all(&root);
                    sys::open(&root);
                }
            });
        });
        if let Some((level, text)) = &self.save_notice {
            status_line(ui, *level, text);
        }
        if confirm_next != confirm {
            ui.data_mut(|d| match &confirm_next {
                Some(key) => d.insert_temp(confirm_id, key.clone()),
                None => drop(d.remove_temp::<String>(confirm_id)),
            });
        }
        if let Some(action) = act {
            self.save_action(action);
        }
    }

    fn poll_saves(&mut self) {
        if let Some(picked) = self.saves.poll() {
            let data = saves::data_for(&picked);
            saves::Manager::add_custom(&self.dirs.state, &data);
            self.save_notice = Some((Level::Info, format!("Added {}.", data.display())));
            self.saves.search(&self.dirs.data, &self.dirs.state, &self.dirs.prefix);
        }
    }

    fn save_action(&mut self, action: SaveAction) {
        let own = self.dirs.data.clone();
        let root = saves::Manager::root(&self.dirs.state);
        let place = |i: usize| self.saves.places.as_ref().and_then(|p| p.get(i)).cloned();
        let backup = |data: &std::path::Path, reason: String| saves::back_up(data, &root, &reason, false).map_err(|e| format!("Could not back up first, so nothing changed: {e}"));
        let result: Result<String, String> = match action {
            SaveAction::BackUp => match saves::back_up(&own, &root, "Backed up by you", false) {
                Ok(Some(b)) => Ok(format!("Backed up {} saves.", b.saves)),
                Ok(None) => Ok("Nothing to back up.".into()),
                Err(e) => Err(format!("Could not back up: {e}")),
            },
            SaveAction::Search => {
                self.saves.search(&own, &self.dirs.state, &self.dirs.prefix);
                return;
            }
            SaveAction::AddFolder => {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(sys::pick_folder("Choose a Victory fork's folder, or the data folder it keeps saves in"));
                });
                self.saves.picker = Some(rx);
                return;
            }
            SaveAction::Forget(i) => {
                if let Some(p) = place(i) {
                    saves::Manager::remove_custom(&self.dirs.state, &p.data);
                    if let Some(places) = &mut self.saves.places {
                        places.remove(i);
                    }
                }
                return;
            }
            SaveAction::BringIn(i) => match place(i) {
                Some(p) => backup(&own, format!("Before bringing in saves from {}", p.label))
                    .and_then(|_| saves::merge(&p.data, &own).map_err(|e| format!("Could not copy saves from {}: {e}", p.label)))
                    .map(|m| format!("From {}: {}", p.label, m.text())),
                None => return,
            },
            SaveAction::Send(i) => match place(i) {
                Some(p) => backup(&p.data, format!("{} saves before sending yours", p.label))
                    .and_then(|_| saves::merge(&own, &p.data).map_err(|e| format!("Could not copy saves to {}: {e}", p.label)))
                    .map(|m| format!("To {}: {}", p.label, m.text())),
                None => return,
            },
            SaveAction::Delete(i) => match self.saves.saves.get(i).cloned() {
                Some(s) => backup(&own, format!("Before deleting {}", s.label))
                    .and_then(|_| saves::delete(&s, &own).map_err(|e| format!("Could not delete {}: {e}", s.label)))
                    .map(|()| format!("Deleted {}. The newest backup still has it.", s.label)),
                None => return,
            },
            SaveAction::Restore(i) => match self.saves.backups.get(i).cloned() {
                Some(b) => {
                    let target = if b.origin.as_os_str().is_empty() { own.clone() } else { b.origin.clone() };
                    backup(&target, format!("Before restoring the backup from {}", engine_ago(b.time)))
                        .and_then(|_| saves::restore(&b, &target).map_err(|e| format!("Could not restore: {e}")))
                        .map(|()| format!("Restored the backup from {} to {}.", engine_ago(b.time), if target == own { "your saves".to_owned() } else { target.display().to_string() }))
                }
                None => return,
            },
            SaveAction::DeleteBackup(i) => match self.saves.backups.get(i) {
                Some(b) => std::fs::remove_dir_all(&b.dir).map(|()| "Backup deleted.".to_owned()).map_err(|e| format!("Could not delete the backup: {e}")),
                None => return,
            },
        };
        self.save_notice = Some(match result {
            Ok(text) => (Level::Good, text),
            Err(text) => (Level::Stop, text),
        });
        self.saves.refresh(&own, &self.dirs.state);
    }

    fn warm_page(&mut self, ui: &mut egui::Ui) {
        if !self.dirs.has(self.cfg.engine) {
            self.engine_overview(ui);
            return;
        }
        let s = self.status.clone();
        card(ui, "Steps", "Caches prepared before the game needs them, so it does not skip draws or stutter while compiling.", |ui| {
            if let Some(fast) = s.fast_wine {
                let detail = if fast {
                    "in use: pages map ~20x faster, less pop-in"
                } else if s.fast_wine_possible {
                    "a one-time copy of Proton 11.0-3 with the patched wineserver"
                } else {
                    "needs Proton 11.0-3 (optional)"
                };
                check_row(ui, fast, "Faster wineserver", detail);
                check_row(ui, s.prefix_ready, "Wine prefix", if s.prefix_ready { "ready" } else { "made before the first start" });
            }
            if s.shaders_supported {
                check_row(ui, s.shaders_ready, "Translate shaders", if s.shaders_ready { "done for this version" } else { "a few minutes, once per version" });
            }
            if s.pipelines_supported {
                let (ready, detail) = pipeline_step(&s);
                check_row(ui, ready, "Build pipelines", &detail);
            }
            if !s.shaders_supported && !s.pipelines_supported && self.dump.is_ok() {
                ui.label(RichText::new("This branch has no detected shader or pipeline warm-up commands.").color(MUTED));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let idle = self.job.is_none() && self.fork_job.is_none() && self.launch().is_some();
                if ui.add_enabled(idle, primary("Warm up now", 15.0)).clicked() {
                    self.warm_up(false);
                }
                if ui.add_enabled(idle, subtle("Redo everything")).on_hover_text("After a graphics driver update").clicked() {
                    let _ = std::fs::remove_file(self.dirs.cache.join("prepared-shaders.txt"));
                    let _ = std::fs::remove_file(self.dirs.cache.join("prepared-pipelines.txt"));
                    self.warm_up(true);
                }
                if ui.add(subtle("Open cache folder")).clicked() {
                    sys::open(&self.dirs.cache);
                }
            });
        });
        card(ui, "Options", "", |ui| {
            let mut changed = false;
            row(ui, "Warm up before playing", "Runs only the steps that are due when you press Play.", |ui| {
                changed |= toggle(ui, &mut self.cfg.warm_before_play).changed();
            });
            if s.pipelines_supported {
                row(ui, "Every known pipeline", "Can take hours.", |ui| {
                    ui.add_enabled_ui(s.known, |ui| changed |= toggle(ui, &mut self.cfg.full_warm).changed());
                });
            }
            row(ui, "Minimize while playing", "The launcher stays open to keep the game's log.", |ui| {
                changed |= toggle(ui, &mut self.cfg.close_when_started).changed();
            });
            if changed {
                self.cfg.save(&self.dirs);
                self.refresh();
            }
        });
    }

    fn benchmarks_page(&mut self, ui: &mut egui::Ui) {
        let supported = self.dirs.has(self.cfg.engine)
            && !self.dirs.build_id().lines().any(|line| line == "diagnostics off");
        let busy = self.job.is_some() || self.fork_job.is_some() || matches!(self.updater, Updater::Installing(_));
        if !supported {
            card(ui, "Frame diagnostics", "Select a build with frame diagnostics to run a benchmark.", |_| {});
        }
        let active = self.reports.active_mode();
        card(ui, "Quick benchmark", "Checks this system, times any warm-up due, and closes the game after the first presented frame.", |ui| {
            if ui.add_enabled(!busy && supported, primary("Run quick benchmark", 14.0)).clicked() {
                self.benchmark(Mode::Quick);
            }
            let report = if active == Some(Mode::Quick) { &self.reports.active } else { &self.reports.quick };
            if let Some(report) = report {
                if let Some(outcome) = report.outcome {
                    ui.label(outcome);
                }
                for (task, elapsed, ok) in &report.steps {
                    let state = if *ok { "passed" } else { "failed or interrupted" };
                    ui.label(format!("{} · {state} · {:.2} s", task.name(), elapsed.as_secs_f64()));
                }
                if let Some(elapsed) = report.first_frame {
                    ui.label(format!("First frame in {:.2} s after startup", elapsed.as_secs_f64()));
                }
            }
        });

        card(ui, "Gameplay recording", "Play to the scene you want to measure, then return here to start a 60-second recording.", |ui| {
            if ui.add_enabled(!busy && supported, primary("Play with recording", 14.0)).clicked() {
                self.benchmark(Mode::Gameplay);
            }
            if active == Some(Mode::Gameplay) {
                let ready = self.current == Some(Task::Play) && self.reports.active.as_ref().is_some_and(|r| r.first_frame.is_some());
                if ui.add_enabled(ready && self.recording.is_none(), egui::Button::new("Record 60 seconds")).clicked() {
                    self.recording = self.job.as_ref().and_then(|job| job.record());
                }
                if let Some(start) = self.recording {
                    let now = std::time::Instant::now();
                    if now < start {
                        ui.label(format!("Return to the game. Recording starts in {:.0} s.", (start - now).as_secs_f64().ceil()));
                    } else {
                        let left = (start + diagnostics::RECORD_DURATION).saturating_duration_since(now);
                        ui.label(format!("Recording · {:.0} s remaining", left.as_secs_f64().ceil()));
                    }
                } else if ready {
                    ui.label("You have 5 seconds to switch back to the game after pressing Record.");
                } else {
                    ui.label("Waiting for the first presented frame.");
                }
            }
            let report = if active == Some(Mode::Gameplay) { &self.reports.active } else { &self.reports.gameplay };
            if let Some(report) = report {
                if let Some(capture) = &report.capture {
                    ui.label(capture.summary());
                }
                if let Some(outcome) = report.outcome {
                    ui.label(outcome);
                }
            }
        });

        card(ui, "Share results", "Save a local .log with benchmark results, system details, and recognized errors. You can review it before sending it.", |ui| {
            ui.horizontal(|ui| {
                if ui.button("Export report").clicked() {
                    self.export_report();
                }
                if let Some(path) = &self.exported_report {
                    if ui.add(subtle("Open report")).clicked() {
                        sys::open(path);
                    }
                    if ui.add(subtle("Open logs folder")).clicked() {
                        sys::open(&self.dirs.logs);
                    }
                }
            });
            if let Some(error) = &self.export_error {
                status_line(ui, Level::Warn, error);
            } else if let Some(name) = self.exported_report.as_deref().and_then(std::path::Path::file_name) {
                status_line(ui, Level::Good, format!("Saved {}", name.to_string_lossy()));
            }
        });
    }

    fn system_page(&mut self, ui: &mut egui::Ui) {
        let hw = &self.hw;
        card(ui, "Hardware", "", |ui| {
            egui::Grid::new("system").num_columns(2).spacing([24.0, 10.0]).show(ui, |ui| {
                let key = |ui: &mut egui::Ui, k: &str| ui.label(RichText::new(k).color(MUTED));
                key(ui, "Processor");
                ui.label(format!("{}  ·  {} threads{}", hw.cpu.name, hw.cpu.threads, if hw.cpu.avx2 { "  ·  AVX2" } else { "  ·  no AVX2" }));
                ui.end_row();
                key(ui, "Memory");
                ui.label(format!(
                    "{} + {} {}  ·  {} free",
                    gb(hw.memory.ram),
                    gb(hw.memory.swap),
                    if cfg!(windows) { "page file" } else { "swap" },
                    gb(hw.memory.available)
                ));
                ui.end_row();
                key(ui, "Graphics");
                match hw.gpu() {
                    Some(g) => ui.label(format!(
                        "{}\n{} VRAM  ·  BAR {}{}{}",
                        g.name,
                        gb(g.vram),
                        if g.resizable_bar() { gb(g.bar) } else { "256 MB".into() },
                        if g.mesh_shaders { "  ·  mesh shaders" } else { "  ·  no mesh shaders" },
                        if g.ray_tracing { "  ·  ray tracing" } else { "" },
                    )),
                    None => ui.label(hw.gpu_problem.as_deref().unwrap_or("not found")),
                };
                ui.end_row();
                if let Some(g) = hw.gpu().filter(|g| !g.driver.is_empty()) {
                    key(ui, "Driver");
                    ui.label(&g.driver);
                    ui.end_row();
                }
                if let Some(l) = hw.link {
                    key(ui, "Card link");
                    ui.label(format!("PCIe {}.0 x{}  ·  {:.1} GB/s", l.generation(), l.width, l.gbps()));
                    ui.end_row();
                }
                if let Some((w, h)) = hw.monitor {
                    key(ui, "Monitor");
                    ui.label(format!("{w}x{h}"));
                    ui.end_row();
                }
                key(ui, "Class");
                ui.label(RichText::new(self.rec.tier.name()).strong().color(ACCENT));
                ui.end_row();
            });
        });
        card(ui, "Findings", "", |ui| {
            for n in &self.rec.notes {
                status_line(ui, n.level, &n.text);
            }
        });
    }

    fn razda4a_updates_card(&self, ui: &mut egui::Ui) {
        let b = &self.razda_build;
        card(ui, "Legacy RAZDA4A XEN", "This build came with an earlier launcher. To follow a branch, add it on the Forks page.", |ui| {
            let commit = |ui: &mut egui::Ui, name: &str, c: &Option<crate::engine::Commit>| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(name).color(MUTED));
                    match c {
                        Some(c) => {
                            ui.hyperlink_to(c.short(), c.url());
                            ui.label(RichText::new(crate::engine::ago(c.time)).color(MUTED));
                        }
                        None => {
                            ui.label(RichText::new("unknown (an older build)").color(MUTED));
                        }
                    }
                });
                if let Some(c) = c {
                    ui.label(&c.subject);
                }
            };
            commit(ui, "Engine (dev branch)", &b.fork);
            ui.add_space(4.0);
            commit(ui, "Presets (main branch)", &b.presets);
            if b.no_diagnostics {
                ui.add_space(4.0);
                status_line(ui, Level::Warn, "Built without the fork's diagnostics (they did not compile): benchmarks are off for it.");
            }
        });
    }

    fn updates_page(&mut self, ui: &mut egui::Ui) {
        let channel = update::channel();
        let mut install = false;
        card(ui, "Version", "", |ui| {
            ui.label(RichText::new(format!("Makita Launcher {}", self.dirs.version())).size(18.0).strong());
            match &self.updater {
                Updater::Available(m) => {
                    ui.add_space(4.0);
                    status_line(ui, Level::Info, format!("Version {} is available.", m.version));
                    for n in &m.notes {
                        ui.label(RichText::new(format!("•  {n}")).color(MUTED));
                    }
                    if self.job.is_some() || self.prompts_job.is_some() || self.fork_job.is_some() {
                        ui.label(RichText::new("The update can install after the current work finishes.").color(MUTED));
                    } else if ui.add(primary("Install and restart", 15.0)).clicked() {
                        install = true;
                    }
                }
                Updater::Installing(_) => {
                    ui.label(&self.update_note);
                }
                Updater::Checking(_) => {
                    ui.label("Checking…");
                }
                _ if !self.update_note.is_empty() => {
                    ui.label(RichText::new(&self.update_note).color(MUTED));
                }
                _ => {}
            }
        });
        if install {
            self.install_update();
        }
        if self.dirs.has(Engine::Razda4a) {
            self.razda4a_updates_card(ui);
        }
        card(ui, "Automatic updates", "Checked at start and every 6 hours. Only releases signed with the key built into this launcher are installed.", |ui| {
            match &channel {
                None => {
                    ui.label(RichText::new("No update channel is built into this copy.").color(MUTED));
                }
                Some((url, _)) => {
                    row(ui, "Install updates automatically", "When neither the game nor a warm-up is running.", |ui| {
                        if toggle(ui, &mut self.cfg.auto_update).changed() {
                            self.cfg.save(&self.dirs);
                        }
                    });
                    if let Some((releases, _)) = url.split_once("/latest/download/") {
                        ui.hyperlink_to("GitHub Releases", releases);
                    } else {
                        ui.label(RichText::new(*url).monospace().color(MUTED));
                    }
                    let idle = matches!(self.updater, Updater::Idle | Updater::Off);
                    if ui.add_enabled(idle, egui::Button::new("Check now")).clicked() {
                        self.last_check = None;
                        self.updater = Updater::Idle;
                    }
                }
            }
        });
    }

    fn log_page(&mut self, ui: &mut egui::Ui) {
        let build_log_path = forks::log_path(&self.dirs);
        let has_build = self.fork_job.is_some() || build_log_path.is_file();
        let tab_id = egui::Id::new("log-tab");
        // Opens on the build while one runs; otherwise on what was chosen last.
        let mut tab: usize = ui.data(|d| d.get_temp(tab_id)).unwrap_or(usize::from(self.fork_job.is_some()));
        if !has_build {
            tab = 0;
        }
        ui.horizontal(|ui| {
            if has_build && let Some(t) = segmented(ui, &["Launcher", "Build"], tab) {
                tab = t;
                ui.data_mut(|d| d.insert_temp(tab_id, t));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(subtle("Open logs folder")).clicked() {
                    sys::open(&self.dirs.logs);
                }
                if tab == 0 && ui.add(subtle("Copy")).clicked() {
                    ui.ctx().copy_text(self.log.iter().map(|l| format!("{l}\n")).collect());
                }
            });
        });
        ui.add_space(8.0);
        let height = (ui.available_height() - 40.0).max(320.0);
        if tab == 1 {
            build_log(ui, &build_log_path, height);
            return;
        }
        egui::Frame::new().fill(DEEP).corner_radius(10).inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().max_height(height).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
                if self.log.is_empty() {
                    ui.label(RichText::new("Nothing yet.").monospace().color(FAINT));
                }
                let text: String = self.log.iter().map(|l| format!("{l}\n")).collect();
                ui.add(egui::Label::new(RichText::new(text.trim_end()).monospace().size(12.0).color(MUTED)).wrap().selectable(true));
            });
        });
        ui.label(RichText::new(format!("{} lines · the game's full output is in logs/last-run.log", self.log.len())).size(12.0).color(FAINT));
    }
}

#[derive(Clone, Copy)]
enum SaveAction {
    BackUp,
    Search,
    AddFolder,
    Forget(usize),
    BringIn(usize),
    Send(usize),
    Delete(usize),
    Restore(usize),
    DeleteBackup(usize),
}

fn engine_ago(time: u64) -> String {
    crate::engine::ago(time)
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// At most `n` characters, with "…" when cut.
fn short_text(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_owned() } else { s.chars().take(n - 1).collect::<String>() + "…" }
}

fn pipeline_step(status: &crate::jobs::Status) -> (bool, String) {
    let detail = match (status.full_pipelines, status.recorded, status.pipelines_ready) {
        (true, _, true) => "known pipelines prepared".into(),
        (true, _, false) => "all known pipelines to check and build".into(),
        (false, 0, _) => "recorded while you play".into(),
        (false, n, true) => format!("{n} from earlier sessions, prepared"),
        (false, n, false) => format!("{n} from earlier sessions, to build"),
    };
    (status.pipelines_ready || !status.has_pipelines(), detail)
}

fn fork_revision(fork: &forks::Installed) -> String {
    let hash = fork.commit.get(..8).unwrap_or(&fork.commit);
    let mut revision = format!("{} · {hash}", fork.source.branch);
    if let Some(time) = fork.commit_time {
        revision.push_str(" · ");
        revision.push_str(&crate::engine::ago(time));
    }
    revision
}

fn nav_item(ui: &mut egui::Ui, label: &str, selected: bool, badge: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, ui.is_enabled(), selected, label));
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(8), RAISED);
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(8), CARD);
    }
    if response.has_focus() {
        painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0_f32, MUTED), egui::StrokeKind::Inside);
    }
    let tint = if selected { TEXT } else if response.hovered() { TEXT } else { MUTED };
    let font = egui::FontId::proportional(13.5);
    painter.text(rect.left_center() + vec2(12.0, 0.0), egui::Align2::LEFT_CENTER, label, font, tint);
    if badge {
        painter.circle_filled(egui::pos2(rect.right() - 14.0, rect.center().y), 3.0, ACCENT);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A choice in a list of options, with a radio mark; true when clicked.
fn preset(ui: &mut egui::Ui, width: f32, selected: bool, title: &str, text: &str) -> bool {
    let id = ui.next_auto_id();
    let hovered = ui.ctx().read_response(id).is_some_and(|r| r.hovered());
    let frame = egui::Frame::new()
        .fill(if selected { RAISED } else if hovered { CARD.linear_multiply(1.0) } else { Color32::TRANSPARENT })
        .stroke(Stroke::new(1.0_f32, if selected { ACCENT.gamma_multiply(0.7) } else { BORDER }))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(14, 11));
    let r = frame
        .show(ui, |ui| {
            ui.set_width(width - 28.0);
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                let c = dot.center();
                ui.painter().circle_stroke(c, 6.5, Stroke::new(1.2_f32, if selected { ACCENT } else { FAINT }));
                if selected {
                    ui.painter().circle_filled(c, 3.5, ACCENT);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(title).color(TEXT).strong());
                    if !text.is_empty() {
                        ui.label(RichText::new(text).color(MUTED).size(12.5));
                    }
                });
            });
        })
        .response;
    let r = ui.interact(r.rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    r.clicked()
}

/// The last part of a build log, live while it grows: Git and Cargo output
/// in a scrolling box, with buttons to copy it or open the whole file.
fn build_log(ui: &mut egui::Ui, path: &std::path::Path, height: f32) {
    let text = log_tail(path, 96 * 1024);
    egui::Frame::new().fill(DEEP).corner_radius(8).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical()
            .id_salt(("build-log", height as u32))
            .max_height(height)
            .stick_to_bottom(true)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if text.is_empty() {
                    ui.label(RichText::new("Waiting for output…").monospace().color(FAINT));
                } else {
                    // Errors and warnings stand out from the rest of the output.
                    let mut job = egui::text::LayoutJob::default();
                    let font = egui::FontId::monospace(11.5);
                    for line in text.lines() {
                        let lower = line.trim_start().to_ascii_lowercase();
                        let tint = if lower.starts_with("error") || lower.starts_with("fatal") {
                            STOP
                        } else if lower.starts_with("warning") {
                            WARN
                        } else if !line.starts_with(' ') && !line.is_empty() && !line.contains(':') {
                            TEXT
                        } else {
                            MUTED
                        };
                        job.append(line, 0.0, egui::TextFormat::simple(font.clone(), tint));
                        job.append("\n", 0.0, egui::TextFormat::simple(font.clone(), tint));
                    }
                    job.wrap.max_width = ui.available_width();
                    ui.add(egui::Label::new(job).selectable(true));
                }
            });
    });
    ui.horizontal(|ui| {
        if ui.add(subtle("Copy log")).clicked() {
            ui.ctx().copy_text(std::fs::read_to_string(path).unwrap_or_default());
        }
        if path.is_file() && ui.add(subtle("Open file")).on_hover_text(path.display().to_string()).clicked() {
            sys::open(path);
        }
    });
}

/// Up to `max` bytes from the end of a log, starting at a whole line; Git's
/// carriage-return progress keeps only its latest state per line.
fn log_tail(path: &std::path::Path, max: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else { return String::new() };
    let len = file.metadata().map_or(0, |m| m.len());
    let start = len.saturating_sub(max);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    let text = if start > 0 { text.split_once('\n').map_or("", |(_, rest)| rest) } else { &text };
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        out.push_str(line.rsplit('\r').next().unwrap_or(line));
        out.push('\n');
    }
    out.trim_end().to_owned()
}

/// `VICTORY_LAUNCHER_SHOT=<file.ppm>`: the window's own picture, written
/// after it settled, then the launcher ends (screenshots for the docs and
/// checks; works when the window is covered).
fn shot(ctx: &egui::Context) {
    let Some(path) = std::env::var_os("VICTORY_LAUNCHER_SHOT") else { return };
    let frame = ctx.cumulative_frame_nr();
    let at = std::env::var("VICTORY_LAUNCHER_SHOT_FRAME").ok().and_then(|f| f.parse().ok()).unwrap_or(30);
    if frame == at {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
    }
    ctx.request_repaint();
    let image = ctx.input(|i| {
        i.raw.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        })
    });
    if let Some(image) = image {
        let [w, h] = image.size;
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for p in &image.pixels {
            out.extend_from_slice(&[p.r(), p.g(), p.b()]);
        }
        let _ = std::fs::write(&path, out);
        std::process::exit(0);
    }
}
