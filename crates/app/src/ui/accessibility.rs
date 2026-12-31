//! Text equivalents for controls whose visible name needs more context.
use super::*;

pub(super) fn label(widget: &impl IsA<gtk::Accessible>, text: &str) {
    // GTK's implicit label relation takes precedence over the explicit name.
    // It can expose just a day abbreviation or the drop-down's selected item.
    if widget.is::<gtk::Button>() || widget.is::<gtk::DropDown>() {
        widget.reset_relation(gtk::AccessibleRelation::LabelledBy);
    }
    widget.update_property(&[gtk::accessible::Property::Label(text)]);
    if let Some(menu) = widget.as_ref().dynamic_cast_ref::<gtk::DropDown>() {
        // The inner toggle receives keyboard focus. Keep the selected value
        // in its name, even when a new model replaces the current item.
        let name = text.to_owned();
        let update = move |menu: &gtk::DropDown| {
            if let Some(button) = menu.first_child().and_downcast::<gtk::ToggleButton>() {
                let title = match menu.selected_item().and_downcast::<gtk::StringObject>() {
                    Some(item) => format!("{name}, {}", item.string()),
                    None => name.clone(),
                };
                label(&button, &title);
            }
        };
        update(menu);
        menu.connect_selected_item_notify(update);
    }
}

// A focused entry may expose its internal GtkText separately over AT-SPI.
pub(super) fn entry_label(entry: &impl IsA<gtk::Editable>, text: &str) {
    label(entry.as_ref(), text);
    if let Some(delegate) = entry.delegate() {
        label(&delegate, text);
    }
    entry.as_ref().connect_changed(|field| {
        if field.has_css_class("error") {
            field.remove_css_class("error");
            for target in std::iter::once(field.clone()).chain(field.delegate()) {
                target.reset_state(gtk::AccessibleState::Invalid);
                target.reset_property(gtk::AccessibleProperty::Description);
            }
        }
    });
}

pub(super) fn heading(text: &str, level: i32) -> gtk::Label {
    let heading = gtk::Label::builder()
        .label(text)
        .accessible_role(gtk::AccessibleRole::Heading)
        .build();
    heading.update_property(&[gtk::accessible::Property::Level(level)]);
    heading
}

pub(super) fn day_label(context: &str, bit: DaySet) -> String {
    let names = bit
        .indices()
        .into_iter()
        .map(|i| DaySet::FULL[i as usize])
        .collect::<Vec<_>>();
    format!("{context}, {}", names.join(", "))
}

pub(super) fn course_label(code: &str, row: &CourseRowText) -> String {
    [
        code,
        &row.title,
        &row.credits,
        &row.seats,
        row.cps.as_deref().unwrap_or_default(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(", ")
}

pub(super) fn schedule_label(name: &str, count: usize) -> String {
    let unit = if count == 1 { "course" } else { "courses" };
    format!("{name}, {count} {unit}")
}

pub(super) fn week_label(blocks: &[WeekBlock]) -> String {
    if blocks.is_empty() {
        return "Week view. No timed classes to display.".into();
    }
    let mut ordered = blocks.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|block| (block.day, block.start));
    let mut text = String::from("Week view.");
    for block in ordered {
        let day = DaySet::FULL[block.day as usize];
        let start = label_minutes(block.start, true);
        let end = label_minutes(block.end, true);
        text.push_str(&format!(" {day}, {start} to {end}, {}.", block.label));
    }
    text
}

pub(super) fn watch_label(item: &WatchItem) -> String {
    format!(
        "{}, CRN {}, term {}",
        item.course_key, item.crn, item.term_code
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_labels_include_the_current_course_count() {
        assert_eq!(schedule_label("Fall", 0), "Fall, 0 courses");
        assert_eq!(schedule_label("Fall", 1), "Fall, 1 course");
        assert_eq!(schedule_label("Fall", 2), "Fall, 2 courses");
    }

    #[test]
    fn abbreviated_days_include_the_full_day_and_filter() {
        assert_eq!(
            day_label("Allowed days", DaySet::THURSDAY),
            "Allowed days, Thursday"
        );
        assert_eq!(day_label("Days off", DaySet::TUESDAY), "Days off, Tuesday");
        assert_eq!(day_label("Days off", DaySet::SUNDAY), "Days off, Sunday");
    }

    #[test]
    fn course_label_omits_empty_fields_and_includes_restrictions() {
        let mut row = CourseRowText {
            title: "Algorithms".into(),
            credits: "4 credits".into(),
            seats: String::new(),
            cps: None,
        };
        assert_eq!(
            course_label("CS 3000", &row),
            "CS 3000, Algorithms, 4 credits"
        );
        row.cps = Some(CPS_ONLY_NOTE.into());
        row.seats = "2 open".into();
        assert_eq!(
            course_label("CS 3000", &row),
            format!("CS 3000, Algorithms, 4 credits, 2 open, {CPS_ONLY_NOTE}")
        );
    }

    #[test]
    fn week_description_orders_meetings_and_handles_no_timed_classes() {
        let block = |day, start, label: &str| WeekBlock {
            day,
            start,
            end: start + 60,
            label: label.into(),
            color: 0,
        };
        let text = week_label(&[
            block(4, 720, "CS 3000 12345"),
            block(1, 540, "CS 2000 54321"),
        ]);
        assert_eq!(text, "Week view. Monday, 9:00 AM to 10:00 AM, CS 2000 54321. Thursday, 12:00 PM to 1:00 PM, CS 3000 12345.");
        assert!(week_label(&[]).contains("No timed classes"));
    }

    #[test]
    fn repeated_crns_have_distinct_labels_and_actions_across_terms() {
        let item = |term: &str| {
            serde_json::from_value::<WatchItem>(serde_json::json!({
                "termCode":term, "crn":"12345", "courseKey":{"subject":"CS","number":"3000"}
            }))
            .unwrap()
        };
        let mut watches = vec![item("202710"), item("202730")];
        let second = watches[1].id();
        assert_eq!(watch_label(&watches[1]), "CS 3000, CRN 12345, term 202730");
        assert_ne!(watch_label(&watches[0]), watch_label(&watches[1]));
        assert!(WatchChange::Waitlist(true).apply(&mut watches, &second));
        assert!(!watches[0].notify_on_waitlist);
        assert!(watches[1].notify_on_waitlist);
        assert!(WatchChange::Remove.apply(&mut watches, &second));
        assert!(!WatchChange::Remove.apply(&mut watches, &second));
        assert_eq!(watches, vec![item("202710")]);
    }
}
