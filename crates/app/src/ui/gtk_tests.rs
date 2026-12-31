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
#[ignore = "requires a display with GTK_A11Y=test"]
fn free_rooms_names_the_day_menu_and_both_date_widgets() {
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
        "courses": [], "subjects": [], "attributes": [], "campuses": [],
        "sections": [{
            "crn": "12345", "subject": "TEST", "number": "1000",
            "instructors": [{"name": "Alpha"}, {"name": "Beta"}, {"name": "Gamma"}]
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
    close_shell(&shell);
}
