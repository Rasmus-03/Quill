mod dialog;
pub use self::dialog::{AIAssistantDialog, DialogTone};

#[cfg(feature = "ai-assistant")]
pub mod ai;

use crate::{prelude::*, ModalDialogState};
use egui::{ui::Style, prelude::*};

/// Available tones for the rewrite feature
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogTone {
    Professional = 0,
    Casual = 1,
    Academic = 2,
    Friendly = 3,
}

impl From<DialogTone> for crate::cmd::Tone {
    fn from(tone: DialogTone) -> Self {
        match tone {
            DialogTone::Professional => crate::cmd::Tone::Professional,
            DialogTone::Casual => crate::cmd::Tone::Casual,
            DialogTone::Academic => crate::cmd::Tone::Academic,
            DialogTone::Friendly => crate::cmd::Tone::Friendly,
        }
    }
}

/// AI Assistant dialog widget for the UI
#[derive(Clone)]
pub struct AIAssistantDialog;

impl AIAssistantDialog {
    /// Show the AI assistant dialog with custom title
    pub fn show(title: &str) -> ModalDialogState {
        let state = ModalDialogState::new(Some(Box::new(Self::build)));
        std::cell::RefCell::new(state)
    }

    /// Build the dialog UI
    fn build(dialogs: &std::cell::RefCell<ModalDialogState>) -> impl egui::Ui + '_ {
        let mut color = [0.0, 0.0, 1.0 / 255.0];
        color[3] = 0.95;

        dialogs.borrow_mut().push(|ui| {
            ui.style_mut().visuals.dark.text.color = egui::epaint::Color::from(color);

            ui.styled_scroll_frame(|ui| {
                let height = ui.available_visuals().height.min(300.0) + 50.0;

                ui.add_space(10);
                ui.heading("AI Assistant");
                ui.add_space(20);

                // Provider selection
                ui.add_space(10);
                ui.heading("Provider");
                
                let selected = egui::RichText::new("")
                    .style_text_color(ui.style().visuals.dark.text.color)
                    .build();
                let provider_choice = selected.egui_value.clone()
                    .set_hovered(true).interactable(false);
                ui.add(provider_choice);

                // Tone selection
                ui.add_space(10);
                ui.heading("Tone");
                
                let tone_list = [
                    "Professional", "Casual", "Academic", "Friendly"
                ];
                for (i, &tone_str) in tone_list.iter().enumerate() {
                    let choice = ui.selectable_label((i + 1).to_string(), tone_str);
                    if i == 0 {
                        choice.interactable(true).hovered(true);
                    } else {
                        choice.interactable(false).hovered(false);
                    }
                }

                // Text area for input
                ui.add_space(20);
                ui.separator();
                ui.add_space(10);
                ui.heading("Input");

                let text = ui.text_edit_singleline("", "Enter your request...").ui(ui)
                    .on_hover_text("Describe what you want the AI to do");

                // Generate button
                ui.add_space(20);
                ui.button("Generate with AI")
                    .on_hover_text("Generate content using the selected provider and tone");

                // Close button
                ui.add_space(10);
                ui.button("Cancel")
                    .on_hover_text("Close the dialog");

                if ui.interact_rect(ui.screen_rect.top_left().expand2(-2, 2)).clicked() {
                    dialogs.borrow_mut().pop();
                }
            });

            // Close on ESC key
            if ui.input(|i| i.key_mods.contains(egui::key::Escape)) {
                dialogs.borrow_mut().pop();
            }

            std::sync::Mutex::new(ui.frame())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dialog_tone_conversion() {
        assert_eq!(DialogTone::Professional as u32, 0);
        assert_eq!(DialogTone::Casual as u32, 1);
        assert_eq!(DialogTone::Academic as u32, 2);
        assert_eq!(DialogTone::Friendly as u32, 3);
    }
}