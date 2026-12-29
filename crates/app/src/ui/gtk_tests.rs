//! Widget regressions run in a separate Xvfb session in CI.
use super::*;

#[gtk::test]
#[ignore = "requires a display"]
fn sync_path_only_saves_on_enter_or_leaving_the_row() {
    adw::init().unwrap();
    let saved = Rc::new(RefCell::new(Vec::new()));
    let row = sync_folder_row(None, {
        let saved = saved.clone();
        move |path| saved.borrow_mut().push(path)
    });
    let next = gtk::Button::with_label("Next");
    let group = adw::PreferencesGroup::new();
    group.add(&row);
    group.add(&next);
    let window = adw::Window::builder().content(&group).build();
    activate(&window);
    assert!(row.grab_focus());
    let mut position = 0;
    for ch in "/qa40/abc".chars() {
        row.insert_text(&ch.to_string(), &mut position);
        assert!(saved.borrow().is_empty());
    }
    row.emit_by_name::<()>("entry-activated", &[]);
    assert_eq!(*saved.borrow(), [Some("/qa40/abc".into())]);
    assert!(next.grab_focus());
    assert_eq!(saved.borrow().len(), 1);

    assert!(row.grab_focus());
    row.set_text("  /tmp/another  ");
    assert_eq!(saved.borrow().len(), 1);
    assert!(next.grab_focus());
    assert_eq!(saved.borrow().last(), Some(&Some("/tmp/another".into())));
    assert!(row.grab_focus());
    row.set_text("  ");
    assert!(next.grab_focus());
    assert_eq!(saved.borrow().len(), 3);
    assert_eq!(saved.borrow().last(), Some(&None));
    window.destroy();
}

fn activate(window: &adw::Window) {
    window.present();
    // Xvfb runs without a window manager. Ask X11 for focus explicitly.
    window
        .surface()
        .unwrap()
        .dynamic_cast::<gtk::gdk::Toplevel>()
        .unwrap()
        .focus(gtk::gdk::CURRENT_TIME);
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let context = glib::MainContext::default();
    while !window.is_active() {
        assert!(
            std::time::Instant::now() < deadline,
            "window did not get focus"
        );
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn has_label(widget: &gtk::Widget, text: &str) -> bool {
    if widget
        .downcast_ref::<gtk::Label>()
        .is_some_and(|label| label.text() == text)
    {
        return true;
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if has_label(&current, text) {
            return true;
        }
        child = current.next_sibling();
    }
    false
}

#[gtk::test]
#[ignore = "requires X11"]
fn detail_notices_follow_focus_and_survive_page_replacement() {
    adw::init().unwrap();
    let detail = || {
        Rc::new(feedback::DetailWindow::new(
            adw::Window::new(),
            &gtk::Label::new(None),
        ))
    };
    let course = detail();
    let professor = detail();
    let windows = [course.clone(), professor.clone()];
    let duplicate = "That course is already in this schedule.";
    assert!(!feedback::notify_active_detail(&windows, duplicate, true));

    activate(&course.window);
    assert!(feedback::notify_active_detail(&windows, duplicate, true));
    course
        .overlay
        .set_child(Some(&gtk::Label::new(Some("Updated course"))));
    assert!(has_label(course.window.upcast_ref(), duplicate));
    assert!(has_label(course.window.upcast_ref(), "Updated course"));

    activate(&professor.window);
    assert!(feedback::notify_active_detail(
        &windows,
        "Name copied",
        false
    ));
    assert!(has_label(professor.window.upcast_ref(), "Name copied"));
    assert!(!has_label(course.window.upcast_ref(), "Name copied"));
    assert!(!has_label(professor.window.upcast_ref(), duplicate));
    assert!(has_label(course.window.upcast_ref(), duplicate));
    professor.window.destroy();
    course.window.destroy();
}

#[gtk::test]
#[ignore = "requires a display"]
fn course_refresh_keeps_the_current_action_in_the_detail_window() {
    adw::init().unwrap();
    let actions = || {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let save = gtk::Button::with_label("Save");
        let add = gtk::Button::with_label("Add to schedule");
        focus::mark(&save, "course-save");
        focus::mark(&add, "course-add");
        page.append(&save);
        page.append(&add);
        (page, save, add)
    };
    let (page, save, add) = actions();
    let detail = feedback::DetailWindow::new(adw::Window::new(), &page);
    activate(&detail.window);
    assert!(save.grab_focus());
    assert!(page.child_focus(gtk::DirectionType::TabForward));
    assert!(add.has_focus());

    let (updated, _, new_add) = actions();
    focus::replace_detail_page(&detail, updated.upcast_ref());
    assert!(new_add.has_focus());
    let (changed, fallback, removed) = actions();
    changed.remove(&removed);
    focus::replace_detail_page(&detail, changed.upcast_ref());
    assert!(fallback.has_focus());
    detail.window.destroy();
}

fn assert_label(widget: &impl IsA<gtk::Accessible>, expected: &std::ffi::CStr) {
    // SAFETY: GTK's variadic test helper takes a C string for Label and
    // returns either null on a match or an owned diagnostic string.
    let mismatch: Option<glib::GString> = unsafe {
        glib::translate::from_glib_full(gtk::ffi::gtk_test_accessible_check_property(
            widget.as_ref().as_ptr(),
            gtk::ffi::GTK_ACCESSIBLE_PROPERTY_LABEL,
            expected.as_ptr(),
        ))
    };
    assert!(
        mismatch.is_none(),
        "expected {expected:?}, got {mismatch:?}"
    );
}

#[gtk::test]
#[ignore = "requires a display with GTK_A11Y=test"]
fn free_rooms_names_the_day_menu_and_both_date_widgets() {
    let (days, date) = room_date_controls(3, "2026-09-16");
    assert_label(&days, c"Day");
    assert!(!gtk::test_accessible_has_relation(
        &days,
        gtk::AccessibleRelation::LabelledBy
    ));
    let button = days
        .first_child()
        .and_downcast::<gtk::ToggleButton>()
        .unwrap();
    assert_label(&button, c"Day, Wednesday");
    days.set_selected(5);
    assert_label(&days, c"Day");
    assert_label(&button, c"Day, Friday");
    assert_label(&date, c"Date, YYYY-MM-DD");
    assert_label(&date.delegate().unwrap(), c"Date, YYYY-MM-DD");
}

#[gtk::test]
#[ignore = "requires a display with GTK_A11Y=test"]
fn room_list_follows_search_and_names_unsplit_time_ranges() {
    adw::init().unwrap();
    let room = RoomBar {
        label: "Example 100".into(),
        status: "Free until 9:00 AM".into(),
        free: true,
        free_spans: vec![420..540, 630..1320],
        classes: vec![(540, 630, "CS 3000".into())],
    };
    let list = room_list::results(vec![room], Some(480), 3, "2026-09-16");
    let row = list.row_at_index(0).unwrap();
    assert_eq!(list.accessible_role(), gtk::AccessibleRole::List);
    assert_eq!(row.accessible_role(), gtk::AccessibleRole::ListItem);
    assert_label(&list, c"Room availability, Wednesday, 2026-09-16");
    assert_label(&row, c"Example 100 at 8:00 AM, Free until 9:00 AM. Free 7:00 AM to 9:00 AM. CS 3000 9:00 AM to 10:30 AM. Free 10:30 AM to 10:00 PM");
    assert!(has_label(
        row.upcast_ref(),
        "Free 7:00 AM to 9:00 AM. CS 3000 9:00 AM to 10:30 AM. Free 10:30 AM to 10:00 PM"
    ));

    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let search = gtk::SearchEntry::new();
    let next = gtk::Button::with_label("Next");
    page.append(&search);
    page.append(
        &gtk::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .build(),
    );
    page.append(&next);
    let window = adw::Window::builder()
        .content(&page)
        .default_width(380)
        .default_height(400)
        .build();
    activate(&window);
    assert!(search.grab_focus());
    assert!(page.child_focus(gtk::DirectionType::TabForward));
    assert!(row.has_focus());
    assert!(page.child_focus(gtk::DirectionType::TabForward));
    assert!(next.has_focus());
    window.destroy();
}

#[test]
fn week_blocks_contrast_with_white_text() {
    let linear = |c: f64| ((c + 0.055) / 1.055).powf(2.4);
    for (r, g, b) in WEEK_COLORS {
        let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
        assert!(
            1.05 / (luminance + 0.05) >= 4.5,
            "low contrast: {r} {g} {b}"
        );
    }
}

#[gtk::test]
#[ignore = "requires a display"]
fn week_chart_scales_with_text_and_makes_space_for_weekends() {
    adw::init().unwrap();
    gap::install_css();
    let provider = gtk::CssProvider::new();
    provider.load_from_string(".small-test { font-size: 12px; } .large-test { font-size: 24px; }");
    let display = gtk::gdk::Display::default().unwrap();
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_USER,
    );
    let size = |class: &str, show_weekends| {
        let chart = week_chart(
            Vec::new(),
            WeekView {
                show_weekends,
                start_hour: 8,
                end_hour: 21,
            },
            "Week",
        );
        chart.add_css_class(class);
        assert_eq!(chart.accessible_role(), gtk::AccessibleRole::Img);
        (
            chart.measure(gtk::Orientation::Horizontal, -1).0,
            chart.measure(gtk::Orientation::Vertical, -1).0,
        )
    };
    let small = size("small-test", false);
    let large = size("large-test", false);
    let weekend = size("large-test", true);
    gtk::style_context_remove_provider_for_display(&display, &provider);
    assert!(small.0 > 0 && small.1 > 0);
    assert!(large.0 > small.0 && large.1 > small.1);
    assert!(weekend.0 > large.0);
}

#[gtk::test]
#[ignore = "requires a display with GTK_A11Y=test"]
fn catalog_rows_have_names_independent_of_visual_line_breaks() {
    adw::init().unwrap();
    let subject = subject_row("TEST", "Example subject with a long multiword title");
    assert_eq!(subject.accessible_role(), gtk::AccessibleRole::ListItem);
    assert_label(
        &subject,
        c"TEST, Example subject with a long multiword title",
    );
    let professor = professor_row("Example instructor", 1);
    assert_eq!(professor.accessible_role(), gtk::AccessibleRole::ListItem);
    assert_label(&professor, c"Example instructor, 1 course");
    assert_label(
        &professor_row("Example instructor", 3),
        c"Example instructor, 3 courses",
    );
    let row = sidebar_row("starred-symbolic", "Saved");
    assert_eq!(
        row.child()
            .unwrap()
            .first_child()
            .unwrap()
            .accessible_role(),
        gtk::AccessibleRole::Presentation
    );
}

#[gtk::test]
#[ignore = "requires a display"]
fn empty_saved_has_a_keyboard_destination_after_last_deletion() {
    adw::init().unwrap();
    let status = empty_saved_page();
    let window = adw::Window::builder().content(&status).build();
    let search = gio::SimpleAction::new("focus-search", None);
    let actions = gio::SimpleActionGroup::new();
    actions.add_action(&search);
    window.insert_action_group("win", Some(&actions));
    activate(&window);
    let target = find_named(status.upcast_ref(), "saved-courses")
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    assert!(target.grab_focus());
    assert_eq!(target.action_name().as_deref(), Some("win.focus-search"));
    window.destroy();
}

#[gtk::test]
#[ignore = "requires a display"]
fn keyboard_focus_reveals_results_below_oversized_filters() {
    adw::init().unwrap();
    let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let search = gtk::SearchEntry::new();
    let filters = gtk::Box::new(gtk::Orientation::Vertical, 0);
    filters.set_height_request(1000);
    let last = gtk::Button::with_label("Result");
    page.append(&search);
    page.append(&filters);
    page.append(&last);
    let scroll = search_viewport(&page);
    let window = adw::Window::builder()
        .default_width(520)
        .default_height(400)
        .content(&scroll)
        .build();
    activate(&window);
    // X11 can give the toplevel focus before the viewport has allocated
    // its child. GTK only scrolls to mapped, allocated descendants.
    let adjustment = scroll.vadjustment();
    let wait_for = |ready: &dyn Fn() -> bool| {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !ready() {
            assert!(
                std::time::Instant::now() < deadline,
                "scroll offset {}, page size {}, upper {}",
                adjustment.value(),
                adjustment.page_size(),
                adjustment.upper()
            );
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    wait_for(&|| last.is_mapped() && last.height() > 0 && adjustment.page_size() > 0.0);
    window.set_focus_visible(true);
    assert!(search.grab_focus());
    assert_eq!(adjustment.value(), 0.0);
    assert!(page.child_focus(gtk::DirectionType::TabForward));
    assert!(last.has_focus());
    wait_for(&|| {
        last.compute_bounds(&scroll).is_some_and(|bounds| {
            bounds.y() >= 0.0 && bounds.y() + bounds.height() <= scroll.height() as f32 + 1.0
        })
    });
    assert!(adjustment.value() > 0.0);
    window.destroy();
}

#[gtk::test]
#[ignore = "requires a display with GTK_A11Y=test"]
fn plan_buttons_wrap_without_widening_the_plan_list() {
    adw::init().unwrap();
    let button = plan_button("New degree plan");
    assert_label(&button, c"New degree plan");
    assert_eq!(button.accessible_role(), gtk::AccessibleRole::Button);
    let label = button.child().and_downcast::<gtk::Label>().unwrap();
    let (minimum, natural, _, _) = label.measure(gtk::Orientation::Horizontal, -1);
    assert!(minimum < natural);
    let height = |width| label.measure(gtk::Orientation::Vertical, width).0;
    assert!(height(minimum) > height(natural));
    for title in ["New schedule", "New degree plan", "Import PDF"] {
        let (min, preferred, _, _) = plan_button(title).measure(gtk::Orientation::Horizontal, -1);
        assert!(min < preferred, "{title} cannot shrink");
    }
}

#[gtk::test]
#[ignore = "requires a display with GTK_A11Y=test"]
fn equivalence_choices_include_both_courses() {
    let (yes, no) = gap::equivalence_buttons(
        &CourseKey::parse("CS 2000").unwrap(),
        &CourseKey::parse("CS 3000").unwrap(),
    );
    assert_label(&yes, c"Yes, CS 2000 counts as CS 3000");
    assert_label(&no, c"No, CS 2000 does not count as CS 3000");
}

#[gtk::test]
#[ignore = "requires a display"]
fn browse_list_keeps_arrow_navigation_and_tabs_out_of_the_list() {
    adw::init().unwrap();
    let list = focus::browse_list();
    let first = subject_row("A", "Example");
    let second = subject_row("B", "Another example");
    list.append(&first);
    list.append(&second);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let next = gtk::Button::with_label("Sort");
    page.append(
        &gtk::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .build(),
    );
    page.append(&next);
    let window = adw::Window::builder()
        .content(&page)
        .default_width(380)
        .default_height(400)
        .build();
    activate(&window);
    assert!(second.grab_focus());
    assert!(list.child_focus(gtk::DirectionType::Up));
    assert!(first.has_focus());
    // GTK 4.14 handles actual key events in the controller. The desktop
    // audit sends Tab on that version. GTK 4.18 also handles child_focus.
    if list.find_property("tab-behavior").is_some() {
        assert!(page.child_focus(gtk::DirectionType::TabForward));
        assert!(next.has_focus());
    }
    window.destroy();
}
