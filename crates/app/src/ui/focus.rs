//! Keep keyboard focus local to the page being rebuilt. GTK entries delegate
//! focus to an internal text widget, so walk up to the control we named.
use super::*;

pub(super) fn mark(widget: &impl IsA<gtk::Widget>, id: &str) {
    widget.set_widget_name(&format!("to-focus-{id}"));
}

/// A list of plain rows in its own scroller. Arrow keys move within the
/// list. Tab leaves it without stepping through hundreds of other results.
/// Lists with interactive controls in their rows keep normal GTK traversal.
pub(super) fn browse_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    // GtkListBox gained the equivalent of GtkListView's tab behavior in 4.18.
    if list.find_property("tab-behavior").is_some() {
        list.set_property("tab-behavior", gtk::ListTabBehavior::Item);
        return list;
    }
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(|controller, key, _, modifiers| {
        use gtk::gdk::{Key, ModifierType};
        let modifiers = modifiers & gtk::accelerator_get_default_mod_mask();
        let direction = match key {
            Key::Tab if modifiers.is_empty() => gtk::DirectionType::TabForward,
            Key::ISO_Left_Tab | Key::Tab if modifiers == ModifierType::SHIFT_MASK => {
                gtk::DirectionType::TabBackward
            }
            _ => return glib::Propagation::Proceed,
        };
        let Some(list) = controller.widget() else {
            return glib::Propagation::Proceed;
        };
        if list.focus_child().is_some_and(|row| row.has_focus()) {
            if let Some(scroll) = list
                .ancestor(gtk::ScrolledWindow::static_type())
                .and_downcast::<gtk::ScrolledWindow>()
            {
                scroll.emit_move_focus_out(direction);
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    list.add_controller(keys);
    list
}

fn primary(area: i32) -> &'static str {
    match area {
        0 => "to-focus-search",
        1 => "to-focus-subjects",
        2 => "saved-courses",
        3 => "to-focus-professors",
        4 => "to-focus-rooms",
        5 => "to-focus-new-schedule",
        6 => "to-focus-new-degree",
        7 => "to-focus-check-seats",
        _ => "",
    }
}

pub(super) fn enter(shell: &Shell) {
    shell.split.set_show_content(true);
    let name = primary(shell.state.borrow().area);
    if let Some(widget) = find_named(shell.content.upcast_ref(), name) {
        widget.grab_focus();
        if let Some(entry) = widget.downcast_ref::<gtk::SearchEntry>() {
            entry.select_region(0, -1);
        } else if let Some(view) = widget.downcast_ref::<gtk::ListView>() {
            // Ctrl+3 can land on the list itself before its rows are realized.
            // Give Enter and the row menu an actual course to act on.
            if let Some(selection) = view.model().and_downcast::<gtk::SingleSelection>() {
                if selection.selected() != gtk::INVALID_LIST_POSITION {
                    view.scroll_to(selection.selected(), gtk::ListScrollFlags::FOCUS, None);
                }
            }
        }
    }
}

#[derive(Debug, PartialEq)]
struct Selection {
    anchor: i32,
    caret: i32,
}

impl Selection {
    fn new(caret: i32, bounds: Option<(i32, i32)>) -> Self {
        let anchor = match bounds {
            Some((start, end)) if start == caret => end,
            Some((start, _)) => start,
            None => caret,
        };
        Self { anchor, caret }
    }
}

pub(super) fn selected_id(view: &gtk::ListView) -> Option<String> {
    let model = view.model()?.downcast::<gtk::SingleSelection>().ok()?;
    let id = model
        .selected_item()?
        .downcast::<gtk::StringObject>()
        .ok()?;
    Some(id.string().into())
}

fn restore_item(page: &gtk::Widget, name: &str, id: &str) -> Option<gtk::ListView> {
    let view = find_named(page, name)?.downcast::<gtk::ListView>().ok()?;
    let selection = view.model()?.downcast::<gtk::SingleSelection>().ok()?;
    let position = (0..selection.n_items()).find(|&index| {
        selection
            .item(index)
            .and_then(|item| item.downcast::<gtk::StringObject>().ok())
            .is_some_and(|item| item.string() == id)
    })?;
    selection.set_selected(position);
    Some(view)
}

pub(super) struct Focus {
    name: String,
    selection: Option<Selection>,
    course: Option<String>,
    section: Option<String>,
    item: Option<String>,
    // A deleted row should leave focus on a neighbor, never on another
    // Remove button. Plan lists already select their new current plan.
    row: Option<(String, i32)>,
}

impl Focus {
    pub(super) fn capture(shell: &Shell) -> Option<Self> {
        let widget = gtk::prelude::RootExt::focus(&shell.window)?;
        Self::capture_in(widget, shell.content.upcast_ref())
    }

    fn capture_in(mut widget: gtk::Widget, content: &gtk::Widget) -> Option<Self> {
        if !widget.is_ancestor(content) {
            return None;
        }
        let mut target = None;
        let mut row = None;
        let mut in_section_details = false;
        while &widget != content {
            let name = widget.widget_name();
            if name == "section-details" {
                in_section_details = true;
            }
            if target.is_none() && (name.starts_with("to-focus-") || widget.is::<gtk::ListView>()) {
                target = Some((name.to_string(), widget.clone()));
            }
            if let Some(item) = widget.downcast_ref::<gtk::ListBoxRow>() {
                let list = widget.parent()?;
                if list.widget_name().starts_with("to-list-") {
                    row = Some((list.widget_name().to_string(), item.index()));
                }
            }
            widget = widget.parent()?;
        }
        let (name, target) = target?;
        let selection = target
            .dynamic_cast_ref::<gtk::Editable>()
            .map(|entry| Selection::new(entry.position(), entry.selection_bounds()));
        let item = target.downcast_ref::<gtk::ListView>().and_then(selected_id);
        let selected = |name: &str| {
            let list = find_named(content, name).and_downcast::<gtk::ListView>()?;
            selected_id(&list)
        };
        let course = if in_section_details || name == "section-results" {
            selected("course-results")
        } else {
            None
        };
        let section = if in_section_details {
            selected("section-results")
        } else {
            None
        };
        Some(Self {
            name,
            course,
            section,
            item,
            selection,
            row,
        })
    }

    pub(super) fn restore(self, page: &gtk::Widget, area: i32) {
        self.restore_or(page, primary(area));
    }

    fn restore_or(self, page: &gtk::Widget, fallback: &str) {
        // Selecting the course builds its section list. Selecting the CRN
        // creates the Copy and Watch buttons we can then focus.
        if let Some(id) = self.course {
            restore_item(page, "course-results", &id);
        }
        if let Some(id) = self.section {
            restore_item(page, "section-results", &id);
        }
        if let Some(id) = self.item {
            if let Some(view) = restore_item(page, &self.name, &id) {
                view.grab_focus();
                return;
            }
        }
        let mut target = find_named(page, &self.name);
        if target.is_none() {
            if let Some((list, index)) = self.row {
                target = find_named(page, &list)
                    .and_then(|widget| widget.downcast::<gtk::ListBox>().ok())
                    .and_then(|list| {
                        list.selected_row()
                            .or_else(|| list.row_at_index(index))
                            .or_else(|| list.last_child()?.downcast().ok())
                    })
                    .map(|row| row.upcast());
            }
        }
        let Some(widget) = target.or_else(|| find_named(page, fallback)) else {
            return;
        };
        if widget.grab_focus() {
            if let (Some(selection), Some(entry)) =
                (self.selection, widget.dynamic_cast_ref::<gtk::Editable>())
            {
                entry.select_region(selection.anchor, selection.caret);
            }
        }
    }
}

// Banner can finish loading while the user is tabbing through the detail
// window. Preserve that window's action or section without presenting it.
pub(super) fn replace_detail_page(detail: &feedback::DetailWindow, page: &gtk::Widget) {
    let focus = gtk::prelude::RootExt::focus(&detail.window)
        .and_then(|widget| Focus::capture_in(widget, &detail.overlay.child()?));
    detail.overlay.set_child(Some(page));
    if let Some(focus) = focus {
        focus.restore_or(page, "to-focus-course-save");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_caret_and_direction_of_a_text_selection() {
        assert_eq!(
            Selection::new(2, None),
            Selection {
                anchor: 2,
                caret: 2
            }
        );
        assert_eq!(
            Selection::new(4, Some((1, 4))),
            Selection {
                anchor: 1,
                caret: 4
            }
        );
        assert_eq!(
            Selection::new(1, Some((1, 4))),
            Selection {
                anchor: 4,
                caret: 1
            }
        );
    }

    #[test]
    fn area_shortcuts_have_unique_destinations_and_leave_copy_to_gtk() {
        let mut names = HashSet::new();
        for (index, _) in AREAS.iter().enumerate() {
            let name = primary(index as i32);
            assert!(!name.is_empty() && names.insert(name));
            assert!(SHORTCUTS
                .iter()
                .any(|(action, keys)| *action == format!("area{index}")
                    && keys.contains(&format!("<primary>{}", index + 1).as_str())));
        }
        let mut keys = HashSet::new();
        for (_, accelerators) in SHORTCUTS {
            for key in *accelerators {
                assert!(keys.insert(*key), "duplicate shortcut {key}");
            }
        }
        assert!(!keys.contains("<primary>c"));
    }
}
