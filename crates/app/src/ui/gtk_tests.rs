//! Widget regressions run in a separate Xvfb session in CI.
use super::*;

#[gtk::test]
#[ignore = "requires a display"]
fn sync_path_only_saves_on_enter_or_leaving_the_row() {
    adw::init().unwrap();
    let saved = Rc::new(RefCell::new(Vec::new()));
    let row = sync_folder_row(None, {
        let saved = saved.clone();
        move |path| {
            saved.borrow_mut().push(path);
            true
        }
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

fn activate(window: &impl IsA<gtk::Window>) {
    let window = window.as_ref();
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

fn list_selection(root: &gtk::Widget, name: &str) -> gtk::SingleSelection {
    find_named(root, name)
        .and_downcast::<gtk::ListView>()
        .unwrap()
        .model()
        .and_downcast::<gtk::SingleSelection>()
        .unwrap()
}

#[gtk::test]
#[ignore = "requires X11"]
fn replacing_course_details_keeps_watch_on_the_second_section() {
    let shell = test_shell(UserData::default());
    let key = CourseKey::parse("TEST 2000").unwrap();
    gap::open_course_window(&shell, &key);
    let window = shell.borrow().windows.borrow()[0].window.clone();
    activate(&window);
    let root = window.upcast_ref();
    list_selection(root, "section-results").set_selected(1);
    let watch = || find_named(root, "to-focus-watch-section-22222").unwrap();
    assert!(watch().grab_focus());

    replace_course_window(&shell, &key);
    assert_eq!(list_selection(root, "section-results").selected(), 1);
    assert!(watch().has_focus());
    window.close();
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires X11"]
fn refreshing_search_keeps_the_course_section_and_copy_button() {
    let shell = test_shell(UserData::default());
    select_area(&shell, 0);
    let window = shell.borrow().window.clone();
    let root = window.upcast_ref();
    list_selection(root, "course-results").set_selected(1);
    list_selection(root, "section-results").set_selected(1);
    let copy = || find_named(root, "to-focus-copy-22222").unwrap();
    assert!(copy().grab_focus());

    refresh(&shell);
    assert_eq!(list_selection(root, "course-results").selected(), 1);
    assert_eq!(list_selection(root, "section-results").selected(), 1);
    assert!(copy().has_focus());
    close_shell(&shell);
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
#[ignore = "requires a display"]
fn rooms_explain_the_timeline_in_both_contrast_modes() {
    let shell = test_shell(UserData::default());
    let page = rooms_page(&shell);
    let legend = page
        .first_child()
        .unwrap()
        .next_sibling()
        .and_downcast::<gtk::Label>()
        .unwrap()
        .text();
    assert!(legend.contains("Green shows free time"));
    assert!(legend.contains("gray shows classes"));
    assert!(legend.contains("past free time is dimmed"));
    assert!(legend.contains("In high contrast, gaps show free time and solid blocks show classes"));
    close_shell(&shell);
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

fn test_shell(initial: UserData) -> Rc<RefCell<Shell>> {
    adw::init().unwrap();
    // GTK tests share one GTK thread and one D-Bus connection. Register once.
    thread_local! {
        static APP: adw::Application = {
            let app = adw::Application::builder()
                .application_id("org.termorganize.WidgetTests")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            app.connect_startup(install_actions);
            app.register(None::<&gio::Cancellable>).unwrap();
            app
        };
    }
    let dir = std::env::temp_dir().join(format!("termorganize-{}", Uuid::new_v4()));
    store::save_user(&dir, &initial).unwrap();
    let (data, stamp) = store::load_stamped(&dir);
    let catalog = serde_json::from_value(serde_json::json!({
        "version": 1, "term": {"code": "202710", "bannerDescription": "Fall"},
        "subjects": [], "attributes": [], "campuses": [],
        "courses": [
            {"subject": "TEST", "number": "1000", "title": "First"},
            {"subject": "TEST", "number": "2000", "title": "Second"}
        ],
        "sections": [{
            "crn": "12345", "subject": "TEST", "number": "1000",
            "instructors": [{"name": "Alpha"}, {"name": "Beta"}, {"name": "Gamma"}]
        }, {
            "crn": "11111", "subject": "TEST", "number": "2000",
            "instructors": [], "restrictions": [],
            "meetings": [{"days": 2, "start": 540, "end": 600}]
        }, {
            "crn": "22222", "subject": "TEST", "number": "2000",
            "instructors": [], "restrictions": [],
            "meetings": [{"days": 4, "start": 600, "end": 660}]
        }]
    }))
    .unwrap();
    let shell = APP.with(|app| build_shell(app, CatalogIndex::build(catalog), data, stamp, dir));
    select_area(&shell, 2);
    let window = shell.borrow().window.clone();
    activate(&window);
    shell
}

fn close_shell(shell: &Rc<RefCell<Shell>>) {
    let shell = shell.borrow();
    shell.window.destroy();
    std::fs::remove_dir_all(&shell.user_dir).unwrap();
}

#[gtk::test]
#[ignore = "requires a display"]
fn meeting_times_stay_open_when_comparing_generated_schedules() {
    let mut data = UserData::default();
    let plan = data.create_plan("Compare", "202710");
    let key = CourseKey::parse("TEST 2000").unwrap();
    assert!(data.add_course(key.clone(), plan.id));
    let shell = test_shell(data);
    let state = shell.borrow().state.clone();
    let sections = state.borrow().index.sections_for(&key);
    state.borrow_mut().generated = sections
        .chunks(1)
        .map(|section| GeneratedSchedule::from_sections(section, &Default::default()))
        .collect();
    select_area(&shell, 5);
    let window = shell.borrow().window.clone();
    let times = || {
        find_named(window.upcast_ref(), "to-focus-meeting-times")
            .and_downcast::<gtk::Expander>()
            .unwrap()
    };
    let pick = |index| {
        let list = find_named(window.upcast_ref(), "to-list-generated")
            .and_downcast::<gtk::ListBox>()
            .unwrap();
        list.select_row(list.row_at_index(index).as_ref());
    };
    assert!(!times().is_expanded());
    times().set_expanded(true);
    pick(1);
    assert_eq!(state.borrow().picked, 1);
    assert!(times().is_expanded());
    assert!(has_label(
        times().upcast_ref(),
        "Week view. Tuesday, 10:00 AM to 11:00 AM, TEST 2000 22222."
    ));
    times().set_expanded(false);
    pick(0);
    assert!(!times().is_expanded());
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires a display"]
fn unrelated_json_leaves_populated_plans_and_file_untouched() {
    let mut initial = UserData::default();
    initial.create_plan("Keep this schedule", "202710");
    initial.degree_plans.push(DegreePlan::default());
    let shell = test_shell(initial);
    let path = shell.borrow().user_dir.join("user.json");
    let before = std::fs::read(&path).unwrap();
    let expected = store::load_user(path.parent().unwrap());
    for text in [
        r#"{"searchHistory":["example"]}"#,
        r#"{"version":1,"plans":[],"degreePlans":[]}"#,
    ] {
        apply_backup(&shell, store::import_json(text));
        assert_eq!(shell.borrow().state.borrow().data, expected);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(!path.with_extension("json.bak").exists());
    }
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires a display"]
fn import_discards_generated_sections_only_after_saving_the_new_plan() {
    let mut local = UserData::default();
    let old = local.create_plan("Original", "202710");
    assert!(local.add_course(CourseKey::parse("TEST 1000").unwrap(), old.id));
    let shell = test_shell(local);
    let state = shell.borrow().state.clone();
    let mut section = state.borrow().index.catalog.sections[0].clone();
    let first =
        GeneratedSchedule::from_sections(std::slice::from_ref(&section), &Default::default());
    section.crn = "54321".into();
    let second = GeneratedSchedule::from_sections(&[section], &Default::default());
    state.borrow_mut().generated = vec![first, second];
    state.borrow_mut().picked = 1;

    let mut backup = UserData::default();
    let new = backup.create_plan("Imported", "202710");
    assert!(backup.add_course(CourseKey::parse("TEST 2000").unwrap(), new.id));
    let obstacle = shell.borrow().user_dir.join("user.json.tmp");
    std::fs::create_dir(&obstacle).unwrap();
    apply_backup(&shell, Some(backup.clone()));
    let original = schedule_snapshot(&shell);
    assert_eq!(original.plan.unwrap().id, old.id);
    assert_eq!(original.generated.len(), 2);
    assert_eq!(state.borrow().picked, 1);
    assert_eq!(original.generated[1].crns, "54321");

    std::fs::remove_dir(obstacle).unwrap();
    apply_backup(&shell, Some(backup));
    let imported = schedule_snapshot(&shell);
    assert_eq!(imported.plan.unwrap().id, new.id);
    let clipboard = shell.borrow().window.clipboard();
    clipboard.set_text("Keep this text");
    let before = clipboard.content().unwrap();
    copy_crns(&shell);
    assert!(imported.generated.is_empty());
    assert_eq!(state.borrow().picked, 0);
    assert_eq!(clipboard.content().as_ref(), Some(&before));
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires a display"]
fn rejected_newer_folder_copy_survives_a_local_save() {
    let folder = std::env::temp_dir().join(format!("termorganize-sync-{}", Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("user.json");
    let mut future = serde_json::to_value(UserData::default()).unwrap();
    future["version"] = (USER_FILE_VERSION + 1).into();
    let bytes = serde_json::to_vec(&future).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    std::fs::File::open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(60))
        .unwrap();
    let mut local = UserData::default();
    let plan = local.create_plan("Keep locally", "202710");
    local.preferences.folder_sync_enabled = true;
    local.preferences.folder_sync_path = Some(folder.to_str().unwrap().into());
    let shell = test_shell(local);
    let warning = shell
        .borrow()
        .notices
        .borrow()
        .front()
        .and_then(|notice| notice.upgrade())
        .and_then(|notice| notice.title());
    remember_recent(&shell, &CourseKey::parse("TEST 1000").unwrap());
    let saved = store::load_user_checked(&shell.borrow().user_dir).unwrap();
    assert_eq!(saved.plans[0].id, plan.id);
    assert_eq!(saved.recents.len(), 1);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(warning.as_deref(), Some(folder_sync::PAUSED));
    close_shell(&shell);
    std::fs::remove_dir_all(folder).unwrap();
}

fn preference(widget: &gtk::Widget, title: &str) -> Option<adw::PreferencesRow> {
    if let Some(row) = widget.downcast_ref::<adw::PreferencesRow>() {
        if row.title() == title {
            return Some(row.clone());
        }
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(row) = preference(&current, title) {
            return Some(row);
        }
        child = current.next_sibling();
    }
    None
}

#[gtk::test]
#[ignore = "requires a display"]
fn import_returns_focus_to_the_rebuilt_import_row() {
    let shell = test_shell(UserData::default());
    open_settings(&shell);
    let window = shell.borrow().preferences.upgrade().unwrap();
    activate(&window);
    let row = |title| preference(window.visible_page().unwrap().upcast_ref(), title).unwrap();
    assert!(row("Color scheme").has_focus());
    let original = row("Import data");
    assert!(original.grab_focus());
    apply_backup(&shell, Some(UserData::default()));
    let rebuilt = row("Import data");
    assert_ne!(original, rebuilt);
    assert!(rebuilt.has_focus());
    window.destroy();
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires a display"]
fn import_refreshes_open_settings_without_granting_export_or_sync_consent() {
    let mut local = UserData::default();
    local.preferences.folder_sync_path = Some("local-folder".into());
    let shell = test_shell(local);
    open_settings(&shell);
    let window = shell.borrow().preferences.upgrade().unwrap();
    activate(&window);
    let dir = shell.borrow().user_dir.clone();
    let remote = dir.join("unapproved");
    let mut backup = UserData::default();
    backup.preferences.show_weekends = true;
    backup.preferences.include_student_in_export = true;
    backup.preferences.folder_sync_enabled = true;
    backup.preferences.folder_sync_path = Some(remote.to_string_lossy().into_owned());
    backup.degree_plans.push(DegreePlan {
        student_name: Some("SyntheticName".into()),
        student_id: Some("TEST-ID".into()),
        imported_from: Some("SyntheticName-TEST-ID.pdf".into()),
        ..Default::default()
    });
    apply_backup(
        &shell,
        store::import_json(&store::export_json(&backup, true)),
    );
    let exported = export_text(&shell);
    assert!(!exported.contains("SyntheticName"));
    assert!(!exported.contains("TEST-ID"));
    let saved = store::load_user(&dir);
    assert_eq!(saved.degree_plans, backup.degree_plans);
    assert!(!saved.preferences.include_student_in_export);
    assert!(!saved.preferences.folder_sync_enabled);
    assert_eq!(
        saved.preferences.folder_sync_path.as_deref(),
        Some("local-folder")
    );
    assert!(!remote.exists());

    assert!(window.is_visible());
    let page = window.visible_page().unwrap();
    let switch = |title| {
        preference(page.upcast_ref(), title)
            .unwrap()
            .downcast::<adw::SwitchRow>()
            .unwrap()
    };
    assert!(switch("Show weekends on the week view").is_active());
    assert!(!switch("Sync with a folder").is_active());
    let path = preference(page.upcast_ref(), "Sync folder path")
        .unwrap()
        .downcast::<adw::EntryRow>()
        .unwrap();
    assert_eq!(path.text(), "local-folder");
    let include = switch("Include student name and ID in exports");
    assert!(!include.is_active());
    include.set_active(true);
    assert!(export_text(&shell).contains("SyntheticName"));

    let approved = dir.join("approved");
    path.set_text(approved.to_str().unwrap());
    path.emit_by_name::<()>("entry-activated", &[]);
    switch("Sync with a folder").set_active(true);
    backup.preferences.include_student_in_export = false;
    backup.preferences.folder_sync_enabled = false;
    backup.degree_plans[0].name = "Updated".into();
    apply_backup(&shell, Some(backup));
    assert!(export_text(&shell).contains("SyntheticName"));
    let synced = std::fs::read_to_string(approved.join("user.json")).unwrap();
    assert!(synced.contains("Updated"));
    assert!(!synced.contains("SyntheticName"));
    assert!(!synced.contains("TEST-ID"));
    assert!(!remote.exists());
    window.destroy();
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires a display"]
fn failed_save_and_watch_can_be_retried_and_reloaded() {
    let shell = test_shell(UserData::default());
    let dir = shell.borrow().user_dir.clone();
    let section = shell.borrow().state.borrow().index.catalog.sections[0].clone();
    let key = section.course_key();
    // A directory at the atomic write path fails even for privileged test users.
    let obstacle = dir.join("user.json.tmp");
    std::fs::create_dir(&obstacle).unwrap();
    save_course(&shell, &key);
    watch_section(&shell, &section, "Example");
    assert_eq!(shell.borrow().state.borrow().data, UserData::default());
    assert_eq!(store::load_user_checked(&dir).unwrap(), UserData::default());

    std::fs::remove_dir(&obstacle).unwrap();
    save_course(&shell, &key);
    let saved = store::load_user_checked(&dir).unwrap();
    assert_eq!(saved.saved.len(), 1);
    assert_eq!(saved.saved[0].key, key);
    watch_section(&shell, &section, "Example");
    let saved = store::load_user_checked(&dir).unwrap();
    assert_eq!(saved.watchlist.len(), 1);
    assert_eq!(saved.watchlist[0].id(), "202710|12345");
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires a display"]
fn failed_sync_path_skips_paired_blur_and_accepts_an_unchanged_retry() {
    adw::init().unwrap();
    let attempts = Rc::new(Cell::new(0));
    let row = sync_folder_row(Some("old"), {
        let attempts = attempts.clone();
        move |path| {
            assert_eq!(path.as_deref(), Some("new"));
            attempts.set(attempts.get() + 1);
            attempts.get() == 2
        }
    });
    let next = gtk::Button::with_label("Next");
    let group = adw::PreferencesGroup::new();
    group.add(&row);
    group.add(&next);
    let window = adw::Window::builder().content(&group).build();
    activate(&window);
    assert!(row.grab_focus());
    row.set_text(" new ");
    row.emit_by_name::<()>("entry-activated", &[]);
    assert_eq!(attempts.get(), 1);
    assert!(next.grab_focus());
    assert_eq!(attempts.get(), 1);
    assert!(row.grab_focus());
    row.emit_by_name::<()>("entry-activated", &[]);
    assert_eq!(attempts.get(), 2);
    assert!(next.grab_focus());
    assert_eq!(attempts.get(), 2);
    window.destroy();
}

#[gtk::test]
#[ignore = "requires a display"]
fn sync_folder_preference_rolls_back_until_local_save_succeeds() {
    let mut initial = UserData::default();
    initial.preferences.folder_sync_path = Some("old".into());
    let shell = test_shell(initial.clone());
    let dir = shell.borrow().user_dir.clone();
    open_settings(&shell);
    let window = shell.borrow().preferences.upgrade().unwrap();
    activate(&window);
    let page = window.visible_page().unwrap();
    let row = preference(page.upcast_ref(), "Sync folder path")
        .unwrap()
        .downcast::<adw::EntryRow>()
        .unwrap();
    let obstacle = dir.join("user.json.tmp");
    std::fs::create_dir(&obstacle).unwrap();
    row.set_text("new");
    row.emit_by_name::<()>("entry-activated", &[]);
    assert_eq!(shell.borrow().state.borrow().data, initial);
    assert_eq!(store::load_user_checked(&dir).unwrap(), initial);
    std::fs::remove_dir(&obstacle).unwrap();
    row.emit_by_name::<()>("entry-activated", &[]);
    initial.preferences.folder_sync_path = Some("new".into());
    assert_eq!(shell.borrow().state.borrow().data, initial);
    assert_eq!(store::load_user_checked(&dir).unwrap(), initial);
    window.destroy();
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires X11"]
fn all_professors_returns_to_the_directory_after_changing_areas() {
    let shell = test_shell(UserData::default());
    select_area(&shell, 3);
    gap::open_professor_window(&shell, "Beta");
    let detail = shell.borrow().windows.borrow()[0].window.clone();
    activate(&detail);
    let back = gtk::prelude::RootExt::focus(&detail)
        .and_downcast::<gtk::Button>()
        .unwrap();
    assert_eq!(back.label().as_deref(), Some("All professors"));
    navigate(&shell, 5);
    back.emit_clicked();
    assert_eq!(shell.borrow().state.borrow().area, 3);
    assert!(find_named(shell.borrow().content.upcast_ref(), "to-list-professors").is_some());
    close_shell(&shell);
}

#[gtk::test]
#[ignore = "requires X11"]
fn reload_keeps_focus_on_the_same_professor_after_reordering() {
    let shell = test_shell(UserData::default());
    select_area(&shell, 3);
    let window = shell.borrow().window.clone();
    let list = || {
        find_named(window.upcast_ref(), "to-list-professors")
            .unwrap()
            .downcast::<gtk::ListBox>()
            .unwrap()
    };
    let second = list().row_at_index(1).unwrap();
    assert!(has_label(second.upcast_ref(), "Beta"));
    assert!(second.grab_focus());
    assert!(second.has_focus());
    shell
        .borrow()
        .state
        .borrow_mut()
        .index
        .instructors
        .swap(1, 2);
    gtk::prelude::WidgetExt::activate_action(&window, "win.reload", None).unwrap();
    let restored = list().row_at_index(2).unwrap();
    assert!(has_label(restored.upcast_ref(), "Beta"));
    assert!(restored.has_focus());
    assert_label(&list(), c"Professor results");
    assert_label(&restored, c"Beta, 1 course");
    close_shell(&shell);
}
