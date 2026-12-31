//! Each room is a single keyboard stop in a list. The strip is decorative.
//! Its exact intervals are visible and available to assistive technology.
use super::*;

fn intervals(room: &RoomBar) -> String {
    let mut entries: Vec<_> = room
        .free_spans
        .iter()
        .map(|span| (span.start, span.end, "Free"))
        .chain(
            room.classes
                .iter()
                .map(|(from, to, name)| (*from, *to, name.as_str())),
        )
        .collect();
    entries.sort_by_key(|entry| entry.0);
    entries
        .into_iter()
        .map(|(from, to, name)| {
            format!(
                "{name} {} to {}",
                label_minutes(from, true),
                label_minutes(to, true)
            )
        })
        .collect::<Vec<_>>()
        .join(". ")
}

pub(super) fn results(
    bars: Vec<RoomBar>,
    marker: Option<i32>,
    day: i32,
    date: &str,
) -> gtk::ListBox {
    let list = focus::browse_list();
    list.set_widget_name("to-list-rooms");
    list.add_css_class("boxed-list");
    accessibility::label(
        &list,
        &format!("Room availability, {}, {date}", rooms::day_label(day)),
    );
    let at = label_minutes(marker.unwrap_or(rooms::Moment::FIRST_CLASS), true);
    for room in bars {
        let row = gtk::ListBoxRow::builder().activatable(false).build();
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(8)
            .margin_bottom(8)
            .margin_start(12)
            .margin_end(12)
            .build();
        let title = format!("{} at {at}, {}", room.label, room.status);
        let details = intervals(&room);
        focus::mark(&row, &format!("room-{}", room.label));
        accessibility::label(&row, &format!("{title}. {details}"));
        let text = |value: &str| {
            gtk::Label::builder()
                .label(value)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .build()
        };
        let heading = text(&title);
        heading.add_css_class("heading");
        body.append(&heading);
        let strip = gtk::DrawingArea::builder()
            .accessible_role(gtk::AccessibleRole::Presentation)
            .content_height(20)
            .build();
        strip.set_draw_func(move |area, cr, width, height| {
            draw_strip(area, cr, width, height, &room, marker)
        });
        body.append(&strip);
        body.append(&text(&details));
        row.set_child(Some(&body));
        list.append(&row);
    }
    list
}

fn draw_strip(
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    width: i32,
    height: i32,
    room: &RoomBar,
    marker: Option<i32>,
) {
    let start = rooms::Moment::FIRST_CLASS;
    let end = rooms::Moment::LAST_CLASS;
    let x = |time: i32| {
        f64::from(width) * f64::from(time.clamp(start, end) - start) / f64::from(end - start)
    };
    let h = f64::from(height);
    let contrast = adw::StyleManager::default().is_high_contrast();
    let fg = area.color();
    let ink = || cr.set_source_rgb(fg.red().into(), fg.green().into(), fg.blue().into());
    // Leave free intervals unfilled in high contrast. Only occupied blocks
    // use the solid foreground, even on a selected row or a dark background.
    if !contrast {
        for span in &room.free_spans {
            let now = marker.unwrap_or(start).clamp(span.start, span.end);
            for (from, to, opacity) in [(span.start, now, 0.3), (now, span.end, 0.8)] {
                cr.set_source_rgba(0.20, 0.62, 0.32, opacity);
                cr.rectangle(x(from), 0.0, x(to) - x(from), h);
                let _ = cr.fill();
            }
        }
    }
    ink();
    if !contrast {
        cr.set_source_rgb(0.45, 0.45, 0.48);
    }
    for (from, to, _) in &room.classes {
        cr.rectangle(x(*from), 0.0, x(*to) - x(*from), h);
        let _ = cr.fill();
    }
    ink();
    cr.set_line_width(1.0);
    cr.rectangle(0.5, 0.5, f64::from(width) - 1.0, h - 1.0);
    for hour in (start + 60..end).step_by(60) {
        cr.move_to(x(hour), 0.0);
        cr.line_to(x(hour), h / 3.0);
    }
    let _ = cr.stroke();
    if let Some(now) = marker {
        // A contrasting edge keeps the marker visible over either fill.
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.rectangle(x(now) - 3.0, 0.0, 6.0, h);
        let _ = cr.fill();
        cr.set_source_rgb(0.04, 0.22, 0.57);
        cr.rectangle(x(now) - 1.5, 0.0, 3.0, h);
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_intervals_include_classes_and_gaps_in_time_order() {
        let mut room = RoomBar {
            label: "Example 100".into(),
            status: "Free until 9:00 AM".into(),
            free: true,
            free_spans: vec![420..540, 630..1320],
            classes: vec![(540, 630, "CS 3000".into())],
        };
        assert_eq!(
            intervals(&room),
            "Free 7:00 AM to 9:00 AM. CS 3000 9:00 AM to 10:30 AM. Free 10:30 AM to 10:00 PM"
        );
        room.classes.clear();
        room.free_spans = std::iter::once(420..1320).collect();
        assert_eq!(intervals(&room), "Free 7:00 AM to 10:00 PM");
    }
}
