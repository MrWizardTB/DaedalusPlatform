//! Every message of this session.

use egui::{RichText, ScrollArea, Sense, Stroke, Ui, vec2};

use crate::ext::{Side, ToolWindow};
use crate::ide::Ide;
use crate::shell::tone;
use crate::widgets::{empty, icon_button, link};
use crate::{icons, theme};

pub struct Notes;

impl ToolWindow for Notes {
    fn id(&self) -> &'static str {
        "notifications"
    }
    fn title(&self) -> &'static str {
        "Notifications"
    }
    fn icon(&self) -> &'static str {
        "notifications"
    }
    fn side(&self) -> Side {
        Side::Right
    }

    fn header(&mut self, ui: &mut Ui, ide: &mut Ide) {
        if !ide.notes.is_empty() && icon_button(ui, "delete", "Clear all", false).clicked() {
            ide.notes.clear();
        }
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        if ide.notes.is_empty() {
            empty(ui, "No notifications", "");
            return;
        }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for n in ide.notes.clone().into_iter().rev() {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(13, 9))
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            let (icon, c) = tone(n.tone);
                            let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                            icons::color(ui.painter(), icon, r.center(), 16.0, c);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.add(
                                    egui::Label::new(RichText::new(&n.title).font(theme::semibold(13.0)))
                                        .wrap()
                                        .selectable(true),
                                );
                                if !n.text.is_empty() {
                                    ui.add(
                                        egui::Label::new(RichText::new(&n.text).color(p.dim))
                                            .wrap()
                                            .selectable(true),
                                    );
                                }
                                let min = n.at.elapsed().map_or(0, |d| d.as_secs() / 60);
                                ui.label(
                                    RichText::new(if min == 0 {
                                        "Now".into()
                                    } else {
                                        format!("{min} min ago")
                                    })
                                    .color(p.faint)
                                    .font(theme::ui(12.0)),
                                );
                                for (name, act) in &n.actions {
                                    if link(ui, name).clicked() {
                                        act(ide);
                                    }
                                }
                            });
                        });
                    });
                let r = ui.min_rect();
                ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, p.line));
            }
        });
    }
}
