use crate::DisplayString;
use egui::Ui;

fn group_clicked<'a>(
    ui: &mut Ui,
    options: impl Iterator<Item = &'a DisplayString>,
    selection: &mut String,
) -> bool {
    let mut clicked = false;
    for id in options {
        let res = ui.selectable_value(selection, (**id).clone(), &id.display);
        if res.clicked() {
            clicked = true;
        }

        if cfg!(debug_assertions) {
            res.on_hover_text((**id).clone());
        }
    }

    clicked
}

// todo: use a custom widget
pub fn button_group_clicked(
    ui: &mut Ui,
    options: &[DisplayString],
    selection: &mut String,
) -> bool {
    group_clicked(ui, options.iter(), selection)
}

// Same as [`button_group_clicked`], for a row laid out from the right edge (`Layout::right_to_left`,
// where the first added widget is the rightmost). The options are added in reverse so that the group
// as a whole still ends at the right edge while reading left to right.
pub fn button_group_clicked_right_to_left(
    ui: &mut Ui,
    options: &[DisplayString],
    selection: &mut String,
) -> bool {
    group_clicked(ui, options.iter().rev(), selection)
}
