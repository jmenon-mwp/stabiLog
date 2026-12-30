//! The stabiLog window: a chart of the stability index and each day's
//! problems and changes, the recurring problems, and for each problem what
//! changed just before it started.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};
use egui_phosphor::regular as ph;
use stabilog_core::analysis::{Day, Issue, ago, predates_history};
use stabilog_core::{Event, Group, Kind};

use crate::collect;
use crate::font::system_font;
use crate::icon;
use crate::model::{self, Model};
use crate::store::Store;

const PROBLEM: Color32 = Color32::from_rgb(0xd2, 0x3f, 0x3f);
const CHANGE: Color32 = Color32::from_rgb(0x3b, 0x82, 0xc4);
const RANGES: [u64; 4] = [14, 30, 60, 90];

pub fn run(
    db: PathBuf,
    demo: bool,
    issue: Option<usize>,
    day: Option<chrono::NaiveDate>,
) -> Result<(), String> {
    let font = system_font()?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("stabiLog")
            .with_app_id("stabilog")
            .with_inner_size([1100.0, 760.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    let theme = saved_theme(&db);
    let mut app = Window::new(db, demo)?;
    app.theme = theme;
    if let Some(n) = issue
        .and_then(|n| n.checked_sub(1))
        .filter(|&i| i < app.model.issues.len())
    {
        app.selection = Selection::Issue(n);
    }
    if let Some(day) = day {
        if !app.days.iter().any(|d| d.date == day) {
            app.range = 90;
            app.days = app.model.days(90);
        }
        if let Some(i) = app.days.iter().position(|d| d.date == day) {
            app.selection = Selection::Day(i);
        }
    }
    eframe::run_native(
        "stabiLog",
        options,
        Box::new(|cc| {
            let mut fonts = egui::FontDefinitions::empty();
            fonts
                .font_data
                .insert("system".into(), Arc::new(egui::FontData::from_owned(font)));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.insert(family, vec!["system".into()]);
            }
            // Icons (Phosphor, MIT): a fallback font, so they mix with text.
            egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
            cc.egui_ctx.set_fonts(fonts);
            cc.egui_ctx.set_theme(theme);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("could not open the window: {e}"))
}

#[derive(Clone, Copy, PartialEq)]
enum Selection {
    None,
    Day(usize),
    Issue(usize),
}

/// A scan running in the background, and its outcome.
type Pending = Arc<Mutex<Option<Result<(), String>>>>;

struct Window {
    db: PathBuf,
    model: Model,
    range: u64,
    days: Vec<Day>,
    selection: Selection,
    scanning: Option<Pending>,
    error: Option<String>,
    copied: Option<String>,
    theme: egui::ThemePreference,
}

/// The saved theme choice ("system", "light" or "dark").
fn saved_theme(db: &std::path::Path) -> egui::ThemePreference {
    match Store::open(db).ok().and_then(|s| s.get("theme")).as_deref() {
        Some("light") => egui::ThemePreference::Light,
        Some("dark") => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    }
}

impl Window {
    fn new(db: PathBuf, demo: bool) -> Result<Window, String> {
        let model = if demo {
            Model::demo()
        } else {
            Model::load(&Store::open(&db)?, collect::current_boot().as_deref())?
        };
        let mut w = Window {
            db,
            days: Vec::new(),
            model,
            range: 30,
            selection: Selection::None,
            scanning: None,
            error: None,
            copied: None,
            theme: egui::ThemePreference::System,
        };
        w.days = w.model.days(w.range);
        if !demo {
            w.start_scan(); // pick up whatever happened since the tray's last look
        }
        Ok(w)
    }

    fn start_scan(&mut self) {
        let pending: Pending = Arc::new(Mutex::new(None));
        let out = pending.clone();
        let db = self.db.clone();
        std::thread::spawn(move || {
            let result = Store::open(&db).and_then(|mut s| collect::scan(&mut s).map(|_| ()));
            *out.lock().unwrap() = Some(result);
        });
        self.scanning = Some(pending);
    }

    /// Picks up a finished scan.
    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.scanning else {
            return;
        };
        let done = pending.lock().unwrap().take();
        match done {
            None => ctx.request_repaint_after(Duration::from_millis(200)),
            Some(result) => {
                self.scanning = None;
                self.error = result.err();
                if let Ok(store) = Store::open(&self.db) {
                    // Keep what's selected: the same problem, or the same date.
                    let issue = self.selected_issue().map(|i| (i.kind, i.subject.clone()));
                    let day = match self.selection {
                        Selection::Day(d) => self.days.get(d).map(|d| d.date),
                        _ => None,
                    };
                    if let Ok(m) = Model::load(&store, collect::current_boot().as_deref()) {
                        self.model = m;
                        self.days = self.model.days(self.range);
                        self.selection = if let Some((kind, subject)) = issue {
                            self.model
                                .issues
                                .iter()
                                .position(|i| i.kind == kind && i.subject == subject)
                                .map_or(Selection::None, Selection::Issue)
                        } else if let Some(date) = day {
                            self.days
                                .iter()
                                .position(|d| d.date == date)
                                .map_or(Selection::None, Selection::Day)
                        } else {
                            Selection::None
                        };
                    }
                }
            }
        }
    }

    /// System, light or dark, saved for next time. (Drawn right to left.)
    fn theme_choice(&mut self, ui: &mut egui::Ui) {
        let choices = [
            (egui::ThemePreference::Dark, ph::MOON, "Dark", "dark"),
            (egui::ThemePreference::Light, ph::SUN, "Light", "light"),
            (
                egui::ThemePreference::System,
                ph::MONITOR,
                "Follow the system",
                "system",
            ),
        ];
        for (pref, icon, tip, name) in choices {
            let clicked = ui
                .selectable_label(self.theme == pref, RichText::new(icon).size(16.0))
                .on_hover_text(tip)
                .clicked();
            if clicked && self.theme != pref {
                self.theme = pref;
                ui.ctx().set_theme(pref);
                if let Ok(mut store) = Store::open(&self.db) {
                    let _ = store.set("theme", name);
                }
            }
        }
    }

    fn selected_issue(&self) -> Option<&Issue> {
        match self.selection {
            Selection::Issue(i) => self.model.issues.get(i),
            _ => None,
        }
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_scan(&ctx);
        egui::Panel::top("header").show(ui, |ui| self.header(ui));
        egui::Panel::top("chart")
            .resizable(false)
            .show(ui, |ui| self.chart(ui));
        egui::Panel::left("issues")
            .resizable(true)
            .default_size(340.0)
            .min_size(260.0)
            .show(ui, |ui| self.issue_list(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match self.selection {
                    Selection::Issue(i) => self.issue_detail(ui, i),
                    Selection::Day(d) => self.day_detail(ui, d),
                    Selection::None => self.overview(ui),
                });
        });
    }
}

impl Window {
    fn header(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let index = self.model.index_now();
            let [r, g, b] = icon::color_for(index);
            ui.label(
                RichText::new(ph::HEARTBEAT)
                    .size(24.0)
                    .color(Color32::from_rgb(r, g, b)),
            );
            ui.label(RichText::new("stabiLog").size(22.0).strong());
            ui.add_space(12.0);
            ui.label(
                RichText::new(format!("Stability {index:.1}"))
                    .size(18.0)
                    .color(Color32::from_rgb(r, g, b))
                    .strong(),
            );
            ui.label(RichText::new("of 10").weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.model.demo {
                    if self.scanning.is_some() {
                        ui.spinner();
                        ui.label("Reading the logs…");
                    } else if ui
                        .button(format!("{} Check now", ph::ARROWS_CLOCKWISE))
                        .on_hover_text("Read what's new in the logs")
                        .clicked()
                    {
                        self.start_scan();
                    }
                    if let Some(t) = self.model.last_scan {
                        ui.label(
                            RichText::new(format!(
                                "{} {}",
                                ph::CLOCK,
                                if model::date_of(t) == model::date_of(model::now()) {
                                    model::time_of_day(t)
                                } else {
                                    model::when(t)
                                }
                            ))
                            .weak(),
                        );
                    }
                }
                ui.add_space(12.0);
                self.theme_choice(ui);
                ui.add_space(12.0);
                for days in RANGES.into_iter().rev() {
                    if ui
                        .selectable_label(self.range == days, format!("{days}d"))
                        .on_hover_text(format!("Show the last {days} days"))
                        .clicked()
                    {
                        self.range = days;
                        self.days = self.model.days(days);
                        if let Selection::Day(_) = self.selection {
                            self.selection = Selection::None;
                        }
                    }
                }
            });
        });
        if self.model.demo {
            banner(
                ui,
                ph::INFO,
                "Demo: made-up history, not this computer's.",
                Color32::from_rgb(0x3b, 0x82, 0xc4),
            );
        }
        if let Some(note) = &self.model.note {
            banner(ui, ph::WARNING, note, Color32::from_rgb(0xe0, 0x9a, 0x1b));
        }
        if let Some(e) = &self.error {
            banner(
                ui,
                ph::WARNING_CIRCLE,
                &format!("Couldn't read the logs: {e}"),
                PROBLEM,
            );
        }
        ui.add_space(4.0);
    }

    /// The index line over the days, and a row of counts per kind of event.
    fn chart(&mut self, ui: &mut egui::Ui) {
        const GUTTER: f32 = 132.0;
        const LINE_H: f32 = 120.0;
        const ROW_H: f32 = 24.0;
        const AXIS_H: f32 = 22.0;
        let rows = Group::ROWS;
        let height = LINE_H + ROW_H * rows.len() as f32 + AXIS_H + 8.0;
        let (area, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let painter = ui.painter_at(area);
        let visuals = ui.visuals().clone();
        let text = visuals.text_color();
        let weak = visuals.weak_text_color();
        let grid = visuals.widgets.noninteractive.bg_stroke.color;
        let n = self.days.len().max(1);
        let plot = Rect::from_min_max(
            Pos2::new(area.left() + GUTTER, area.top() + 6.0),
            Pos2::new(area.right() - 8.0, area.bottom()),
        );
        let col_w = plot.width() / n as f32;
        let x_of = |i: usize| plot.left() + col_w * (i as f32 + 0.5);
        let line_top = plot.top();
        let line_bottom = plot.top() + LINE_H - 10.0;
        let y_of = |index: f64| line_bottom - (index as f32 / 10.0) * (line_bottom - line_top);

        // Selected and hovered columns.
        let hover = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| plot.contains(*p));
        let hovered = hover.map(|p| (((p.x - plot.left()) / col_w) as usize).min(n - 1));
        let column = |i: usize| {
            Rect::from_min_max(
                Pos2::new(plot.left() + col_w * i as f32, plot.top()),
                Pos2::new(plot.left() + col_w * (i + 1) as f32, plot.bottom() - AXIS_H),
            )
        };
        if let Selection::Day(d) = self.selection {
            painter.rect_filled(
                column(d),
                CornerRadius::same(2),
                visuals.selection.bg_fill.gamma_multiply(0.5),
            );
        }
        if let Some(h) = hovered {
            painter.rect_filled(
                column(h),
                CornerRadius::same(2),
                visuals.widgets.hovered.bg_fill.gamma_multiply(0.4),
            );
        }

        // The index line.
        for v in [0.0, 5.0, 10.0] {
            let y = y_of(v);
            painter.line_segment(
                [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
                Stroke::new(1.0, grid),
            );
            painter.text(
                Pos2::new(plot.left() - 8.0, y),
                Align2::RIGHT_CENTER,
                format!("{v:.0}"),
                FontId::proportional(11.0),
                weak,
            );
        }
        painter.text(
            Pos2::new(area.left() + 4.0, y_of(5.0)),
            Align2::LEFT_CENTER,
            format!("{} Stability", ph::CHART_LINE),
            FontId::proportional(13.0),
            text,
        );
        let points: Vec<Pos2> = self
            .days
            .iter()
            .enumerate()
            .map(|(i, d)| Pos2::new(x_of(i), y_of(d.index)))
            .collect();
        for (i, pair) in points.windows(2).enumerate() {
            let [r, g, b] = icon::color_for(self.days[i + 1].index);
            painter.line_segment(
                [pair[0], pair[1]],
                Stroke::new(2.0, Color32::from_rgb(r, g, b)),
            );
        }
        for (p, d) in points.iter().zip(&self.days) {
            if d.problems() > 0 {
                let [r, g, b] = icon::color_for(d.index);
                painter.circle_filled(*p, 3.0, Color32::from_rgb(r, g, b));
            }
        }

        // A row of counts per group.
        for (r, group) in rows.iter().enumerate() {
            let top = plot.top() + LINE_H + ROW_H * r as f32;
            painter.line_segment(
                [Pos2::new(area.left(), top), Pos2::new(plot.right(), top)],
                Stroke::new(1.0, grid),
            );
            painter.text(
                Pos2::new(area.left() + 4.0, top + ROW_H / 2.0),
                Align2::LEFT_CENTER,
                format!("{} {}", group_icon(*group), group.label()),
                FontId::proportional(13.0),
                text,
            );
            let color = if *group == Group::Change {
                CHANGE
            } else {
                PROBLEM
            };
            for (i, d) in self.days.iter().enumerate() {
                let count = d.counts[group.index()];
                if count == 0 {
                    continue;
                }
                let size = (col_w - 3.0).clamp(4.0, 18.0);
                let cell = Rect::from_center_size(
                    Pos2::new(x_of(i), top + ROW_H / 2.0),
                    Vec2::splat(size),
                );
                painter.rect_filled(cell, CornerRadius::same(3), color);
                if size >= 14.0 {
                    let label = if count > 99 {
                        "99+".to_string()
                    } else {
                        count.to_string()
                    };
                    painter.text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(10.0),
                        Color32::WHITE,
                    );
                }
            }
        }

        // Dates.
        let axis_y = plot.bottom() - AXIS_H / 2.0;
        let step = ((60.0 / col_w).ceil() as usize).max(1);
        for (i, d) in self.days.iter().enumerate() {
            if (n - 1 - i).is_multiple_of(step) {
                painter.text(
                    Pos2::new(x_of(i), axis_y),
                    Align2::CENTER_CENTER,
                    d.date.format("%-d %b").to_string(),
                    FontId::proportional(11.0),
                    weak,
                );
            }
        }

        // Hover details and clicks.
        let response = ui.interact(plot, ui.scope_id().with("chart"), Sense::click());
        if let Some(h) = hovered {
            let d = &self.days[h];
            let tip = format!(
                "{}\nStability {:.1}\n{} app crash(es), {} service failure(s), {} system problem(s), {} change(s)",
                d.date.format("%A %-d %B %Y"),
                d.index,
                d.counts[Group::App.index()],
                d.counts[Group::Service.index()],
                d.counts[Group::System.index()],
                d.counts[Group::Change.index()]
            );
            let response = response.clone().on_hover_text_at_pointer(tip);
            if response.clicked() {
                self.selection = Selection::Day(h);
            }
        }
    }

    fn issue_list(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!("{} Problems", ph::WARNING))
                .size(16.0)
                .strong(),
        );
        ui.label(RichText::new("Each kind of problem, most recent first").weak());
        ui.add_space(6.0);
        if self.model.issues.is_empty() {
            ui.label("No problems recorded.");
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, issue) in self.model.issues.iter().enumerate() {
                    let selected = self.selection == Selection::Issue(i);
                    let (rect, response) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
                    let visuals = ui.visuals();
                    let fill = if selected {
                        visuals.selection.bg_fill
                    } else if response.hovered() {
                        visuals.widgets.hovered.weak_bg_fill
                    } else {
                        Color32::TRANSPARENT
                    };
                    let (strong, weak) = if selected {
                        (
                            visuals.selection.stroke.color,
                            visuals.selection.stroke.color.gamma_multiply(0.8),
                        )
                    } else {
                        (visuals.strong_text_color(), visuals.weak_text_color())
                    };
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, CornerRadius::same(4), fill);
                    painter.text(
                        Pos2::new(rect.left() + 12.0, rect.top() + 23.0),
                        Align2::CENTER_CENTER,
                        kind_icon(issue.kind),
                        FontId::proportional(18.0),
                        if selected { strong } else { PROBLEM },
                    );
                    painter.text(
                        Pos2::new(rect.left() + 28.0, rect.top() + 15.0),
                        Align2::LEFT_CENTER,
                        issue.title(),
                        FontId::proportional(14.0),
                        strong,
                    );
                    painter.text(
                        Pos2::new(rect.left() + 28.0, rect.top() + 33.0),
                        Align2::LEFT_CENTER,
                        format!(
                            "{} · last {}",
                            times(issue.count()),
                            model::when(issue.last)
                        ),
                        FontId::proportional(12.0),
                        weak,
                    );
                    let response = response.on_hover_text(issue.title());
                    if response.clicked() {
                        self.selection = Selection::Issue(i);
                        self.copied = None;
                    }
                }
            });
    }

    fn overview(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("{} Overview", ph::CHART_LINE))
                .size(18.0)
                .strong(),
        );
        ui.add_space(6.0);
        let counts = self.model.recent_counts(7);
        if counts.is_empty() {
            ui.label(format!(
                "{} No problems in the last 7 days.",
                ph::CHECK_CIRCLE
            ));
        } else {
            ui.label("In the last 7 days:");
            for (kind, n) in counts {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(kind_icon(kind)).color(PROBLEM).size(16.0));
                    ui.label(format!("{n} × {}", kind.label().to_lowercase()));
                });
            }
        }
        ui.add_space(10.0);
        ui.label(format!(
            "History since {} ({} events, {} boots).",
            model::when(self.model.history_start),
            self.model.events.len(),
            self.model.boots.len()
        ));
        ui.add_space(10.0);
        ui.label(RichText::new("Pick a problem on the left to see since when it happens and what changed just before it started, or a day on the chart to see what happened that day.").weak());
    }

    fn day_detail(&mut self, ui: &mut egui::Ui, d: usize) {
        let Some(day) = self.days.get(d).cloned() else {
            return;
        };
        ui.add_space(8.0);
        ui.label(
            RichText::new(day.date.format("%A %-d %B %Y").to_string())
                .size(18.0)
                .strong(),
        );
        ui.label(RichText::new(format!("Stability {:.1}", day.index)).weak());
        ui.add_space(8.0);
        let mut events: Vec<&Event> = self
            .model
            .events
            .iter()
            .filter(|e| model::date_of(e.at) == day.date && e.kind.group() != Group::Info)
            .collect();
        // Problems first: a day of updates can bury them.
        events.sort_by_key(|e| (!e.kind.is_problem(), e.at));
        if events.is_empty() {
            ui.label("Nothing happened this day.");
            return;
        }
        for (n, e) in events.into_iter().enumerate() {
            let detail = (e.kind.is_problem() && !e.detail.is_empty()).then_some(e.detail.as_str());
            event_row(
                ui,
                n,
                &model::time_of_day(e.at),
                48.0,
                Some(e),
                &e.headline(),
                detail,
            );
        }
    }

    fn issue_detail(&mut self, ui: &mut egui::Ui, i: usize) {
        let Some(issue) = self.model.issues.get(i).cloned() else {
            return;
        };
        let suspects = self.model.suspects(&issue);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(issue.title()).size(20.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(format!("{} Copy bug report", ph::COPY))
                    .on_hover_text("Copy a summary of this problem for a bug report or forum post")
                    .clicked()
                {
                    ui.ctx().copy_text(self.model.report(&issue));
                    self.copied = Some("Summary copied.".into());
                }
                if let Some(c) = &self.copied {
                    ui.label(RichText::new(c).weak());
                }
            });
        });
        if issue.subject != issue.name() {
            ui.label(RichText::new(&issue.subject).weak());
        }
        ui.add_space(8.0);

        let since = if predates_history(&issue, self.model.history_start) {
            format!(
                "{} (when the logs start: it may be older)",
                model::when(issue.first)
            )
        } else {
            model::when(issue.first)
        };
        egui::Grid::new(ui.scope_id().with("facts"))
            .spacing([16.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new(format!("{} Since", ph::CALENDAR_BLANK)).strong());
                ui.label(since);
                ui.end_row();
                ui.label(RichText::new(format!("{} Last", ph::CLOCK)).strong());
                ui.label(format!(
                    "{} ({} ago)",
                    model::when(issue.last),
                    ago(model::now() - issue.last)
                ));
                ui.end_row();
                ui.label(RichText::new(format!("{} How often", ph::REPEAT)).strong());
                ui.label(format!("{} on {} day(s)", times(issue.count()), issue.days));
                ui.end_row();
                if let Some(p) = &issue.package {
                    ui.label(RichText::new(format!("{} Package", ph::PACKAGE)).strong());
                    ui.label(p);
                    ui.end_row();
                }
            });

        ui.add_space(14.0);
        let related = suspects.iter().any(|s| s.related);
        ui.label(
            RichText::new(format!(
                "{} What changed just before it started",
                ph::MAGNIFYING_GLASS
            ))
            .size(16.0)
            .strong(),
        );
        ui.label(
            RichText::new(if suspects.is_empty() {
                "Nothing changed in the week before it first happened."
            } else if related {
                "Changes in the week before, most likely first. Check them in this order."
            } else {
                "Nothing related changed in the week before. These are the closest changes."
            })
            .weak(),
        );
        ui.add_space(6.0);
        for s in &suspects {
            let e = &self.model.events[s.event];
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    kind_chip(ui, e);
                    ui.label(RichText::new(e.headline()).strong());
                });
                ui.label(
                    RichText::new(format!("{} · {}", model::when(e.at), s.reasons.join(" · ")))
                        .weak(),
                );
                if let Some(hint) = &s.hint {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("{} {hint}", ph::LIGHTBULB)).size(12.0));
                        if ui.small_button(ph::COPY).on_hover_text("Copy").clicked() {
                            ui.ctx().copy_text(hint.clone());
                        }
                    });
                }
            });
            ui.add_space(4.0);
        }

        ui.add_space(14.0);
        ui.label(
            RichText::new(format!("{} Each time it happened", ph::LIST_BULLETS))
                .size(16.0)
                .strong(),
        );
        ui.add_space(4.0);
        for (n, &k) in issue.events.iter().rev().take(50).enumerate() {
            let e = &self.model.events[k];
            let text = if e.detail.is_empty() {
                e.headline()
            } else {
                e.detail.clone()
            };
            event_row(ui, n, &model::when(e.at), 170.0, None, &text, None);
        }
        if issue.count() > 50 {
            ui.label(RichText::new(format!("…and {} earlier.", issue.count() - 50)).weak());
        }
    }
}

pub fn times(n: usize) -> String {
    if n == 1 {
        "Once".into()
    } else {
        format!("{n} times")
    }
}

fn banner(ui: &mut egui::Ui, icon: &str, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.18))
        .stroke(Stroke::new(1.0, color))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon).color(color).size(16.0));
                ui.label(text);
            });
        });
}

/// One line of an event list: its time in a column of `time_width`, an
/// optional kind badge in a fixed column, then its text wrapping in the
/// rest of the width. Every other row is shaded.
fn event_row(
    ui: &mut egui::Ui,
    n: usize,
    time: &str,
    time_width: f32,
    chip: Option<&Event>,
    text: &str,
    detail: Option<&str>,
) {
    let fill = if n % 2 == 1 {
        ui.visuals().faint_bg_color
    } else {
        Color32::TRANSPARENT
    };
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(time_width, 18.0),
                    egui::Layout::left_to_right(egui::Align::Min),
                    |ui| {
                        ui.set_width(time_width);
                        ui.label(time);
                    },
                );
                if let Some(e) = chip {
                    ui.allocate_ui_with_layout(
                        Vec2::new(120.0, 18.0),
                        egui::Layout::left_to_right(egui::Align::Min),
                        |ui| {
                            ui.set_width(120.0);
                            kind_chip(ui, e);
                        },
                    );
                }
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(text).wrap());
                    if let Some(d) = detail {
                        ui.add(egui::Label::new(RichText::new(d).weak().size(12.0)).wrap());
                    }
                });
            });
        });
}

/// The icon for each kind of event.
fn kind_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Installed => ph::DOWNLOAD_SIMPLE,
        Kind::Upgraded => ph::ARROW_CIRCLE_UP,
        Kind::Downgraded => ph::ARROW_CIRCLE_DOWN,
        Kind::Removed => ph::TRASH,
        Kind::KernelChanged => ph::CPU,
        Kind::AppCrash => ph::BUG,
        Kind::ServiceFailed => ph::GEAR_SIX,
        Kind::OutOfMemory => ph::MEMORY,
        Kind::KernelOops | Kind::KernelWarning => ph::CPU,
        Kind::GpuFault => ph::GRAPHICS_CARD,
        Kind::SuspendFailed => ph::MOON_STARS,
        Kind::UncleanShutdown => ph::POWER,
        Kind::Slept => ph::MOON,
    }
}

fn group_icon(group: Group) -> &'static str {
    match group {
        Group::App => ph::BUG,
        Group::Service => ph::GEAR_SIX,
        Group::System => ph::CPU,
        Group::Change => ph::PACKAGE,
        Group::Info => ph::INFO,
    }
}

fn kind_chip(ui: &mut egui::Ui, e: &Event) {
    let color = if e.kind.is_problem() { PROBLEM } else { CHANGE };
    egui::Frame::new()
        .fill(color.gamma_multiply(0.2))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("{} {}", kind_icon(e.kind), e.kind.label()))
                    .size(11.0)
                    .color(color),
            );
        });
}
