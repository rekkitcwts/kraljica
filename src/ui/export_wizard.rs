use std::path::Path;

use eframe::egui;

use crate::export::{ExportMode, output_extension};

use super::colors;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardStep {
    SelectMode,
    Confirm,
}

pub enum WizardOutcome {
    StillOpen,
    Cancelled,
    Start(ExportMode),
}

pub struct ExportWizard {
    pub open: bool,
    pub step: WizardStep,
    pub mode: ExportMode,
}

impl Default for ExportWizard {
    fn default() -> Self {
        Self {
            open: false,
            step: WizardStep::SelectMode,
            mode: ExportMode::SeparateClips,
        }
    }
}

impl ExportWizard {
    pub fn open_wizard(&mut self) {
        self.open = true;
        self.step = WizardStep::SelectMode;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.step = WizardStep::SelectMode;
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        source_path: &Path,
        chapter_count: usize,
    ) -> WizardOutcome {
        if !self.open {
            return WizardOutcome::StillOpen;
        }

        let mut outcome = WizardOutcome::StillOpen;
        let frame = egui::Frame::new()
            .fill(colors::BG_PANEL)
            .stroke(egui::Stroke::new(1.0, colors::BORDER))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::same(18));

        egui::Modal::new(egui::Id::unique("export_wizard_modal"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_min_width(420.0);
                ui.set_max_width(480.0);

                match self.step {
                    WizardStep::SelectMode => {
                        ui.label(
                            egui::RichText::new("Export — Step 1 of 2")
                                .size(16.0)
                                .strong()
                                .color(colors::TEXT_PRIMARY),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new("Choose export mode:")
                                .size(13.0)
                                .color(colors::TEXT_MUTED),
                        );
                        ui.add_space(8.0);

                        ui.radio_value(
                            &mut self.mode,
                            ExportMode::SeparateClips,
                            ExportMode::SeparateClips.label(),
                        );
                        ui.indent("opt_a_desc", |ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Each chapter becomes its own lossless clip in the original format.",
                                )
                                .size(12.0)
                                .color(colors::TEXT_MUTED),
                            );
                        });

                        ui.add_space(8.0);

                        ui.radio_value(
                            &mut self.mode,
                            ExportMode::MergeWithChapters,
                            ExportMode::MergeWithChapters.label(),
                        );
                        ui.indent("opt_b_desc", |ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Concatenates all chapters into one file with embedded chapter markers starting at 00:00.",
                                )
                                .size(12.0)
                                .color(colors::TEXT_MUTED),
                            );
                        });

                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_sized([80.0, 28.0], egui::Button::new("Next"))
                                        .clicked()
                                    {
                                        self.step = WizardStep::Confirm;
                                    }
                                    if ui
                                        .add_sized([80.0, 28.0], egui::Button::new("Cancel"))
                                        .clicked()
                                    {
                                        outcome = WizardOutcome::Cancelled;
                                    }
                                },
                            );
                        });
                    }
                    WizardStep::Confirm => {
                        ui.label(
                            egui::RichText::new("Export — Step 2 of 2")
                                .size(16.0)
                                .strong()
                                .color(colors::TEXT_PRIMARY),
                        );
                        ui.add_space(10.0);

                        let (out_ext, fell_back) = output_extension(self.mode, source_path);
                        let folder_text = source_path
                            .parent()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Same folder as original".to_string());
                        let format_text = if fell_back {
                            format!(
                                "{} (original format cannot carry chapter markers)",
                                out_ext.to_ascii_uppercase()
                            )
                        } else {
                            format!("Original ({out_ext})")
                        };

                        egui::Grid::new("export_summary_grid")
                            .num_columns(2)
                            .spacing([12.0, 6.0])
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new("Mode:")
                                        .color(colors::TEXT_MUTED),
                                );
                                ui.label(
                                    egui::RichText::new(self.mode.label())
                                        .color(colors::TEXT_PRIMARY),
                                );
                                ui.end_row();

                                ui.label(
                                    egui::RichText::new("Chapters:")
                                        .color(colors::TEXT_MUTED),
                                );
                                ui.label(
                                    egui::RichText::new(format!("{chapter_count}"))
                                        .color(colors::TEXT_PRIMARY),
                                );
                                ui.end_row();

                                ui.label(
                                    egui::RichText::new("Format:")
                                        .color(colors::TEXT_MUTED),
                                );
                                ui.label(
                                    egui::RichText::new(format_text)
                                        .color(colors::TEXT_PRIMARY),
                                );
                                ui.end_row();

                                ui.label(
                                    egui::RichText::new("Output folder:")
                                        .color(colors::TEXT_MUTED),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(folder_text)
                                            .color(colors::TEXT_PRIMARY),
                                    )
                                    .wrap(),
                                );
                                ui.end_row();

                                ui.label(
                                    egui::RichText::new("Project file:")
                                        .color(colors::TEXT_MUTED),
                                );
                                ui.label(
                                    egui::RichText::new(".kraljica saved next to original")
                                        .color(colors::TEXT_PRIMARY),
                                );
                                ui.end_row();
                            });

                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add_sized([80.0, 28.0], egui::Button::new("Back"))
                                .clicked()
                            {
                                self.step = WizardStep::SelectMode;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_sized([104.0, 28.0], egui::Button::new("Start Export"))
                                        .clicked()
                                    {
                                        outcome = WizardOutcome::Start(self.mode);
                                    }
                                    if ui
                                        .add_sized([80.0, 28.0], egui::Button::new("Cancel"))
                                        .clicked()
                                    {
                                        outcome = WizardOutcome::Cancelled;
                                    }
                                },
                            );
                        });
                    }
                }
            });

        if matches!(outcome, WizardOutcome::Cancelled | WizardOutcome::Start(_)) {
            self.close();
        }
        outcome
    }
}
