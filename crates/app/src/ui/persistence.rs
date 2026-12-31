//! Commit edits before reporting success or changing the selected plan.

use super::*;
use std::path::Path;

const READ_ERROR: &str = "Cannot read the import file. Choose a readable UTF-8 JSON file.";
const INVALID_IMPORT: &str = "Cannot import incomplete or unsupported user data.";

pub(super) fn load_startup(
    dir: &Path,
    term_code: &str,
    courses: &[Course],
) -> (
    UserData,
    store::FileStamp,
    store::FolderSync,
    Option<&'static str>,
) {
    let (mut stamp, mut warning) = store::load_with_warning(dir);
    let mut data = stamp.baseline.clone();
    let mut pulled = false;
    let mut folder_sync = store::FolderSync::default();
    if warning.is_some() {
        // A recovery copy is for display only. Keep the repair instructions
        // and skip automatic edits until the primary file can be loaded.
        return (data, stamp, folder_sync, warning);
    }
    match folder_sync.pull(dir, &data, &stamp) {
        Ok(Some(imported)) => {
            data = imported;
            pulled = true;
        }
        Ok(None) if folder_sync.needs_reconnect(&data) => {
            warning = Some("Kept your local changes. Turn folder sync off and back on to merge.");
        }
        Ok(None) => {}
        Err(error) if error == store::FOLDER_PATH_REQUIRED => {
            // Older settings could leave the switch on without a folder.
            data.preferences.folder_sync_enabled = false;
            warning = Some(store::FOLDER_PATH_REQUIRED);
        }
        Err(_) => {
            warning = Some("Cannot load folder sync data. Check the folder and reconnect to merge.")
        }
    }
    if data.preferences.selected_term_code.is_none() {
        data.preferences.selected_term_code = Some(term_code.to_owned());
    }
    let loaded = data.clone();
    planlogic::clamp_saved_credits(&mut data, courses);
    if pulled || data != loaded {
        match store::save_merging(dir, &data, &stamp) {
            Ok((saved, next)) => {
                data = saved;
                warning = next.durability_warning.or(warning);
                if pulled
                    && next.durability_warning.is_none()
                    && folder_sync.record_pull(dir, loaded, &next).is_err()
                {
                    warning
                        .get_or_insert("Could not record folder sync status. Reconnect to merge.");
                }
                stamp = next;
            }
            Err(_) => {
                data = stamp.baseline.clone();
                folder_sync = store::FolderSync::default();
                warning = Some("Cannot save startup changes. Using the previous local data.");
            }
        }
    }
    if (data.plans.iter()).any(|plan| !planlogic::degree_link_choices(&data, plan.id).is_empty()) {
        warning.get_or_insert(LINK_CHOICE);
    }
    (data, stamp, folder_sync, warning)
}

const LINK_CHOICE: &str =
    "A schedule has an unresolved degree plan link. Open Schedules to resolve it.";

pub(super) fn link_prompt(plans: usize) -> &'static str {
    if plans == 1 {
        "Courses in this schedule match a degree plan but are not linked to it. Link them to share its credits, or keep them separate."
    } else {
        "Courses in this schedule match these degree plans but are not linked. Choose a plan to share its credits, or keep them separate."
    }
}

pub(super) enum FolderChange<'a> {
    Toggle(bool),
    Apply(&'a str),
}

const FOLDER_CLEARED: &str = "Folder sync is off.";

fn stage_folder_change(
    dir: &Path,
    local: &UserData,
    change: FolderChange<'_>,
) -> Result<(store::FolderSync, UserData, Option<&'static str>), &'static str> {
    let prefs = &local.preferences;
    let (enabled, path, notice) = match change {
        FolderChange::Toggle(enabled) => (enabled, prefs.folder_sync_path.clone(), None),
        FolderChange::Apply(text) if text.trim().is_empty() => (
            false,
            None,
            prefs.folder_sync_enabled.then_some(FOLDER_CLEARED),
        ),
        FolderChange::Apply(text) => (
            prefs.folder_sync_enabled,
            Some(text.trim().to_owned()),
            None,
        ),
    };
    match store::FolderSync::configure(dir, local, enabled, path) {
        Ok((sync, data)) => Ok((sync, data, notice)),
        Err(error) if error == store::FOLDER_PATH_REQUIRED => Err(store::FOLDER_PATH_REQUIRED),
        Err(_) => Err(
            "Cannot connect. Choose a separate folder with a valid user.json or an empty folder.",
        ),
    }
}

pub(super) fn configure_folder(state: &mut State, change: FolderChange<'_>) -> bool {
    let (sync, next, notice) = match stage_folder_change(&store::data_dir(), &state.data, change) {
        Ok(settings) => settings,
        Err(message) => {
            save_error(state, message);
            return false;
        }
    };
    let old_sync = std::mem::replace(&mut state.folder_sync, sync);
    let previous = std::mem::replace(&mut state.data, next);
    if !persist_with_notice(state, notice) {
        state.data = previous;
        state.folder_sync = old_sync;
        return false;
    }
    state.generated.clear();
    true
}

pub(super) fn read_import(
    file: &gio::File,
    local: &AppPreferences,
) -> Result<UserData, &'static str> {
    let (bytes, _) = file
        .load_contents(None::<&gio::Cancellable>)
        .map_err(|_| READ_ERROR)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| READ_ERROR)?;
    let mut imported = store::import_snapshot(text).map_err(|_| INVALID_IMPORT)?;
    imported.preferences.folder_sync_enabled = local.folder_sync_enabled;
    imported
        .preferences
        .folder_sync_path
        .clone_from(&local.folder_sync_path);
    imported.preferences.include_student_in_export = local.include_student_in_export;
    Ok(imported)
}

pub(super) fn selected_file(
    result: Result<gio::File, glib::Error>,
) -> Result<Option<gio::File>, &'static str> {
    match result {
        Ok(file) => Ok(Some(file)),
        Err(error)
            if error.matches(gtk::DialogError::Dismissed)
                || error.matches(gtk::DialogError::Cancelled)
                || error.matches(gio::IOErrorEnum::Cancelled) =>
        {
            Ok(None)
        }
        Err(_) => Err("Cannot open the selected file. Check access and try again."),
    }
}

fn preferences(state: &State) -> Option<adw::PreferencesWindow> {
    state
        .preferences_window
        .upgrade()
        .filter(|window| window.is_visible())
}

pub(super) fn dialog_parent(shell: &Shell) -> gtk::Window {
    preferences(&shell.state.borrow())
        .map(|window| window.upcast())
        .unwrap_or_else(|| shell.window.clone().upcast())
}

fn active_overlay(state: &State) -> Option<adw::ToastOverlay> {
    gio::Application::default()
        .and_downcast::<gtk::Application>()
        .and_then(|app| app.active_window())
        .and_downcast::<adw::Window>()
        .and_then(|window| window.content())
        .and_downcast::<adw::ToastOverlay>()
        .or_else(|| state.save_notices.upgrade())
}

pub(super) fn save_notice(state: &State, message: &str, priority: adw::ToastPriority) {
    let notice = adw::Toast::new(message);
    notice.set_use_markup(false);
    notice.set_priority(priority);
    let announcement = if priority == adw::ToastPriority::High {
        gtk::AccessibleAnnouncementPriority::High
    } else {
        gtk::AccessibleAnnouncementPriority::Medium
    };
    if let Some(window) = preferences(state) {
        // Announcing on the window itself crashes GTK when no accessibility
        // bus is running, so announce from the visible page widget instead.
        if let Some(page) = window.visible_page() {
            page.announce(message, announcement);
        }
        window.add_toast(notice);
    } else if let Some(overlay) = active_overlay(state) {
        overlay.announce(message, announcement);
        overlay.add_toast(notice);
    }
}

pub(super) fn save_error(state: &State, message: &str) {
    save_notice(state, message, adw::ToastPriority::High);
}

/// An error means nothing was committed. A warning means the local rename
/// succeeded, even if durability or folder sync could not be confirmed.
fn save_changes(
    dir: &Path,
    data: &mut UserData,
    stamp: &mut store::FileStamp,
    sync: &mut store::FolderSync,
) -> Result<Option<&'static str>, &'static str> {
    let Ok((saved, next)) = store::save_merging(dir, data, stamp) else {
        data.clone_from(&stamp.baseline);
        return Err("Changes were not saved. Check the local user.json file and directory.");
    };
    *data = saved;
    *stamp = next;
    if let Some(message) = stamp.durability_warning {
        return Ok(Some(message));
    }
    if sync.push(dir, data).is_err() {
        return Ok(Some(
            "Saved locally. Check the sync folder and reconnect to merge.",
        ));
    }
    Ok(None)
}

pub(super) fn persist(state: &mut State) -> bool {
    persist_with_notice(state, None)
}

pub(super) fn persist_with_notice(state: &mut State, success: Option<&str>) -> bool {
    let result = save_changes(
        &store::data_dir(),
        &mut state.data,
        &mut state.stamp,
        &mut state.folder_sync,
    );
    match result {
        Err(message) => {
            save_error(state, message);
            return false;
        }
        Ok(Some(message)) => save_error(state, message),
        Ok(None) => {
            if let Some(message) = success {
                save_notice(state, message, adw::ToastPriority::Normal);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn test_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("termorganize-ui-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn startup_credit_clamp_preserves_the_backup_and_repair_warning() {
        let dir = test_dir();
        let course: Course = serde_json::from_value(serde_json::json!({
            "subject": "CS", "number": "8982", "title": "Readings",
            "minCredits": 2, "maxCredits": 6
        }))
        .unwrap();
        let mut data = UserData::default();
        let mut plan = DegreePlan::default();
        plan.completed
            .push(DegreePlanCourse::catalog(course.key(), "Readings", 8.0));
        data.add_degree_plan(plan);
        store::save_user(&dir, &data).unwrap();
        let primary = dir.join("user.json");
        let backup = dir.join("user.json.bak");
        fs::rename(&primary, &backup).unwrap();
        let original = fs::read(&backup).unwrap();
        fs::write(&primary, "{").unwrap();

        let (loaded, stamp, _, warning) = load_startup(&dir, "202710", &[course]);
        let message = warning.unwrap();
        assert!(message.contains("user.json.bak"), "{message}");
        assert!(message.contains("repaired"), "{message}");
        assert_eq!(loaded, stamp.baseline);
        assert_eq!(loaded.degree_plans[0].completed[0].credits, 8.0);
        assert_eq!(fs::read(&primary).unwrap(), b"{");
        assert_eq!(fs::read(&backup).unwrap(), original);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "run alone under Xvfb with TERMORGANIZE_DATA set to an empty temporary directory"]
    fn folder_switch_and_repeated_add_do_not_publish_rejected_edits() {
        use std::os::unix::fs::MetadataExt;

        let dir = store::data_dir();
        assert!(dir.starts_with(std::env::temp_dir()));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let mut local = UserData::default();
        local.preferences.has_completed_onboarding = true;
        local.preferences.selected_term_code = Some("202710".into());
        store::save_user(&dir, &local).unwrap();
        adw::init().unwrap();
        let app = adw::Application::builder()
            .application_id("org.termorganize.TermOrganize.PersistenceTest")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.connect_startup(install_actions);
        app.register(None::<&gio::Cancellable>).unwrap();
        let shell = present(&app, None, true).unwrap();
        let (switch, path) = folder_controls(&shell);
        let folder = dir.join("shared");
        path.set_text(folder.to_str().unwrap());
        switch.set_active(true);
        assert!(!switch.is_active());
        assert!(!folder.exists());
        path.emit_by_name::<()>("apply", &[]);
        switch.set_active(true);
        assert!(switch.is_active());
        assert!(
            store::load_user_checked(&dir)
                .unwrap()
                .preferences
                .folder_sync_enabled
        );

        let key = CourseKey::parse("CS 8982").unwrap();
        add_course_to_plan(&shell, &key);
        assert_eq!(
            store::load_user_checked(&folder).unwrap().plans[0]
                .courses
                .len(),
            1
        );
        let snapshot = || {
            [
                "user.json",
                "user.json.bak",
                "folder-sync.json",
                "shared/user.json",
            ]
            .map(|name| {
                let file = dir.join(name);
                (fs::metadata(&file).unwrap().ino(), fs::read(file).unwrap())
            })
        };
        let before = snapshot();
        // A redundant save would commit this pending edit and push the folder.
        shell
            .borrow()
            .state
            .borrow_mut()
            .data
            .search_history
            .push("pending".into());
        add_course_to_plan(&shell, &key);
        assert_eq!(snapshot(), before);
        assert_eq!(shell.borrow().state.borrow().data.plans[0].courses.len(), 1);

        path.set_text("");
        path.emit_by_name::<()>("apply", &[]);
        assert!(!switch.is_active());
        let prefs = store::load_user_checked(&dir).unwrap().preferences;
        assert!(!prefs.folder_sync_enabled);
        assert_eq!(prefs.folder_sync_path, None);

        // Connecting adopts the folder's weekend setting while Settings is open.
        let remote_dir = dir.join("remote");
        let mut remote = UserData::default();
        remote.preferences.show_weekends = true;
        store::save_user(&remote_dir, &remote).unwrap();
        open_settings(&shell);
        let (weekends, minutes, sync_on, settings) = {
            let shell = shell.borrow();
            let rows = shell.settings.borrow();
            let window = shell.state.borrow().preferences_window.upgrade();
            (
                rows.weekends.upgrade().unwrap(),
                rows.minutes.upgrade().unwrap(),
                rows.sync_on.upgrade().unwrap(),
                window.unwrap(),
            )
        };
        assert!(!weekends.is_active());
        assert!(configure_folder(
            &mut shell.borrow().state.borrow_mut(),
            FolderChange::Apply(remote_dir.to_str().unwrap()),
        ));
        sync_on.set_active(true);
        assert!(sync_on.is_active());
        assert!(weekends.is_active());
        let saved = || store::load_user_checked(&dir).unwrap().preferences;
        assert!(saved().show_weekends);

        // An import refreshes the rows without saving a clamped value back.
        let mut replacement = UserData::default();
        replacement.preferences.seat_check_minutes = 3;
        let import = dir.join("import.json");
        fs::write(&import, store::export_json(&replacement, false)).unwrap();
        finish_import(&shell, Ok(gio::File::for_path(&import)));
        assert!(!weekends.is_active());
        assert_eq!(minutes.value(), 5.0);
        assert!(sync_on.is_active());
        assert!(!saved().show_weekends);
        assert_eq!(saved().seat_check_minutes, 3);
        assert_eq!(shell.borrow().state.borrow().data.preferences, saved());

        // The switch still saves the user's own change.
        weekends.set_active(true);
        assert!(saved().show_weekends);

        // Unapplied typing survives a refresh that leaves the saved path alone.
        let path_row = shell.borrow().settings.borrow().path.upgrade().unwrap();
        assert_eq!(path_row.text(), remote_dir.to_str().unwrap());
        path_row.set_text("typing");
        refresh(&shell);
        assert_eq!(path_row.text(), "typing");

        // An outside edit replaces the path, so Apply cannot restore the old one.
        let moved = dir.join("moved").to_string_lossy().into_owned();
        let mut outside = store::load_user_checked(&dir).unwrap();
        outside.preferences.folder_sync_enabled = false;
        outside.preferences.folder_sync_path = Some(moved.clone());
        store::save_user(&dir, &outside).unwrap();
        apply_external_file(&shell);
        assert_eq!(path_row.text(), moved);
        assert!(!sync_on.is_active());
        path_row.emit_by_name::<()>("apply", &[]);
        assert_eq!(saved().folder_sync_path, Some(moved));
        settings.close();
        check_watch_controls_for_reused_crn(&shell, &dir);
        shell.borrow().window.close();
    }

    fn check_watch_controls_for_reused_crn(shell: &Rc<RefCell<Shell>>, dir: &Path) {
        let mut data = store::load_user_checked(dir).unwrap();
        let section: CourseSection = serde_json::from_value(serde_json::json!({
            "crn": "12345", "subject": "CS", "number": "3000"
        }))
        .unwrap();
        let fall = WatchItem {
            term_code: "202710".into(),
            notify_on_waitlist: true,
            ..WatchItem::seed(&section)
        };
        let mut spring = WatchItem {
            term_code: "202730".into(),
            ..WatchItem::seed(&section)
        };
        data.watchlist = vec![fall.clone(), spring.clone()];
        store::save_user(dir, &data).unwrap();
        apply_external_file(shell);

        let page = watch_page(shell);
        let list = find_named(&page, "GtkListBox")
            .unwrap()
            .downcast::<gtk::ListBox>()
            .unwrap();
        let row = list.row_at_index(1).unwrap();
        let toggle = find_named(row.upcast_ref(), "GtkCheckButton")
            .unwrap()
            .downcast::<gtk::CheckButton>()
            .unwrap();
        let remove = find_named(row.upcast_ref(), "GtkButton")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        let saved = || store::load_user_checked(dir).unwrap().watchlist;
        for active in [true, false] {
            toggle.set_active(active);
            spring.notify_on_waitlist = active;
            assert_eq!(saved(), [fall.clone(), spring.clone()]);
        }
        remove.emit_clicked();
        assert_eq!(saved(), [fall]);
    }

    #[test]
    fn repeat_rejections_leave_the_schedule_unchanged_and_explain_the_duplicate() {
        let key = CourseKey::parse("CS 8982").unwrap();
        for (first, rejected) in [
            (None, None),
            (None, Some("12345")),
            (Some("12345"), Some("12345")),
        ] {
            let mut plan = UserData::default().create_plan("Fall", "202710");
            insert_schedule_course(&mut plan, &key, first, Some(3.0)).unwrap();
            let before = plan.clone();
            let message = insert_schedule_course(&mut plan, &key, rejected, Some(4.0)).unwrap_err();
            assert!(message.contains("already added"), "{message}");
            assert_eq!(plan, before);
            if first.is_some() {
                insert_schedule_course(&mut plan, &key, Some("23456"), Some(4.0)).unwrap();
                assert_eq!(plan.selected_crns, ["12345", "23456"]);
                assert_eq!(plan.courses.len(), 2);
                assert_eq!(plan.courses[1].credits, Some(4.0));
            }
        }
    }

    #[test]
    fn failed_course_pdf_and_setting_saves_restore_the_last_commit() {
        let dir = test_dir();
        let mut data = UserData::default();
        data.create_plan("Keep", "202710");
        store::save_user(&dir, &data).unwrap();
        let mut stamp = store::read_stamp(&dir);
        let original = stamp.baseline.clone();
        let bytes = fs::read(dir.join("user.json")).unwrap();
        let mut sync = store::FolderSync::default();

        // Refuse the backup rename even when running as root.
        fs::create_dir(dir.join("user.json.bak")).unwrap();
        data.saved.push(SavedCourse {
            term_code: "202710".into(),
            key: CourseKey::parse("CS 3000").unwrap(),
            saved_at: 1.0,
        });
        assert!(save_changes(&dir, &mut data, &mut stamp, &mut sync).is_err());
        assert_eq!(data, original);

        let audit = degree_format::parse("Plan Name: Imported", Some("MARKER.pdf")).unwrap();
        data.add_degree_plan(audit.plan);
        assert!(save_changes(&dir, &mut data, &mut stamp, &mut sync).is_err());
        assert_eq!(data, original);

        data.preferences.include_student_in_export = true;
        assert!(save_changes(&dir, &mut data, &mut stamp, &mut sync).is_err());
        assert_eq!(data, original);
        assert_eq!(stamp.baseline, original);
        assert_eq!(fs::read(dir.join("user.json")).unwrap(), bytes);

        fs::remove_dir(dir.join("user.json.bak")).unwrap();
        data.preferences.show_weekends = true;
        let result = save_changes(&dir, &mut data, &mut stamp, &mut sync);
        assert_eq!(result, Ok(None));
        assert_eq!(store::load_user_checked(&dir).unwrap(), data);
        assert!(data.saved.is_empty() && data.degree_plans.is_empty());
        assert!(!data.preferences.include_student_in_export);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folder_switch_requires_an_applied_path_and_clearing_disables_it() {
        let dir = test_dir();
        let folder = dir.join("shared");
        let text = folder.to_string_lossy();
        let mut local = UserData::default();
        let mut stamp = store::FileStamp::empty();
        for path in [None, Some("   ".to_owned())] {
            local.preferences.folder_sync_path = path;
            assert_eq!(
                stage_folder_change(&dir, &local, FolderChange::Toggle(true)).unwrap_err(),
                store::FOLDER_PATH_REQUIRED
            );
            assert!(!local.preferences.folder_sync_enabled);
            assert!(!dir.join("user.json").exists());
        }
        let (_, applied, _) =
            stage_folder_change(&dir, &local, FolderChange::Apply(&text)).unwrap();
        assert!(!applied.preferences.folder_sync_enabled);
        let (mut sync, mut on, _) =
            stage_folder_change(&dir, &applied, FolderChange::Toggle(true)).unwrap();
        assert!(on.preferences.folder_sync_enabled);
        assert_eq!(save_changes(&dir, &mut on, &mut stamp, &mut sync), Ok(None));
        let published = fs::read(folder.join("user.json")).unwrap();
        let (mut sync, mut off, notice) =
            stage_folder_change(&dir, &on, FolderChange::Apply("  ")).unwrap();
        assert_eq!(notice, Some("Folder sync is off."));
        assert_eq!(
            save_changes(&dir, &mut off, &mut stamp, &mut sync),
            Ok(None)
        );
        assert!(!off.preferences.folder_sync_enabled);
        assert_eq!(off.preferences.folder_sync_path, None);
        assert_eq!(store::load_user_checked(&dir).unwrap(), off);
        assert_eq!(fs::read(folder.join("user.json")).unwrap(), published);

        off.preferences.folder_sync_enabled = true;
        store::save_user(&dir, &off).unwrap();
        let (reopened, _, _, warning) = load_startup(&dir, "202710", &[]);
        assert!(!reopened.preferences.folder_sync_enabled);
        assert_eq!(warning, Some(store::FOLDER_PATH_REQUIRED));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sync_conflict_warns_and_keeps_the_local_commit() {
        let dir = test_dir();
        let folder = dir.join("shared");
        let path = Some(folder.display().to_string());
        let mut stamp = store::FileStamp::empty();
        let (mut sync, mut data) =
            store::FolderSync::configure(&dir, &stamp.baseline, true, path).unwrap();
        let mut remote = UserData::default();
        remote.create_plan("Another writer", "202710");
        store::save_user(&folder, &remote).unwrap();
        data.create_plan("Mine", "202710");

        let warning = save_changes(&dir, &mut data, &mut stamp, &mut sync).unwrap();
        assert!(warning.unwrap().contains("Saved locally"));
        assert_eq!(stamp.baseline, data);
        assert_eq!(store::load_user_checked(&dir).unwrap(), data);
        assert_eq!(store::load_user_checked(&folder).unwrap(), remote);

        // The first push never succeeded, so no shared baseline exists yet.
        remote.create_plan("Another save", "202710");
        store::save_user(&folder, &remote).unwrap();
        let file = fs::File::options()
            .write(true)
            .open(folder.join("user.json"))
            .unwrap();
        file.set_modified(stamp.mtime.unwrap() + Duration::from_secs(10))
            .unwrap();
        let (reopened, _, mut sync, warning) = load_startup(&dir, "202710", &[]);
        assert!(warning.unwrap().contains("off and back on"));
        assert_eq!(reopened.plans, data.plans);
        assert!(sync.push(&dir, &reopened).is_err());
        assert_eq!(store::load_user_checked(&dir).unwrap(), data);
        assert_eq!(store::load_user_checked(&folder).unwrap(), remote);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn incomplete_nested_imports_and_newer_pulls_preserve_both_local_files() {
        let dir = test_dir();
        let folder = dir.join("shared");
        let path = Some(folder.display().to_string());
        let mut stamp = store::FileStamp::empty();
        let (mut sync, mut local) =
            store::FolderSync::configure(&dir, &stamp.baseline, true, path).unwrap();
        local.preferences.selected_term_code = Some("202710".into());
        let mut plan = DegreePlan::default();
        plan.completed
            .push(DegreePlanCourse::other("Done", "Completed", 4.0));
        let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
        term.courses
            .push(DegreePlanCourse::other("Next", "Planned", 3.0));
        plan.terms.push(term);
        local.add_degree_plan(plan);
        assert_eq!(
            save_changes(&dir, &mut local, &mut stamp, &mut sync),
            Ok(None)
        );
        let schedule = local.create_plan("Schedule", "202710");
        local.add_course(CourseKey::parse("CS 3000").unwrap(), schedule.id);
        assert_eq!(
            save_changes(&dir, &mut local, &mut stamp, &mut sync),
            Ok(None)
        );

        let files = ["user.json", "user.json.bak", "folder-sync.json"];
        let read_files = || files.map(|name| fs::read(dir.join(name)).unwrap());
        let original = read_files();
        assert_ne!(original[0], original[1]);
        let shared = folder.join("user.json");
        let file = gio::File::for_path(&shared);
        let valid: serde_json::Value = serde_json::from_slice(&fs::read(&shared).unwrap()).unwrap();
        for (path, key) in [
            ("/degreePlans/0", "id only"),
            ("/degreePlans/0", "completed"),
            ("/degreePlans/0", "terms"),
            ("/degreePlans/0/completed/0", "credits"),
            ("/degreePlans/0/terms/0", "courses"),
            ("/degreePlans/0/terms/0", "id"),
            ("/degreePlans/0/terms/0/courses/0", "title"),
            ("/degreePlans/0/terms/0/courses/0", "id"),
            ("/plans/0", "courses"),
        ] {
            let mut partial = valid.clone();
            let object = partial.pointer_mut(path).unwrap().as_object_mut().unwrap();
            if key == "id only" {
                object.retain(|key, _| key == "id");
            } else {
                assert!(object.remove(key).is_some());
            }
            let text = partial.to_string();
            fs::write(&shared, &text).unwrap();
            fs::File::options()
                .write(true)
                .open(&shared)
                .unwrap()
                .set_modified(stamp.mtime.unwrap() + Duration::from_secs(10))
                .unwrap();
            assert_eq!(read_import(&file, &local.preferences), Err(INVALID_IMPORT));
            let (loaded, _, mut sync, warning) = load_startup(&dir, "202710", &[]);
            assert!(warning.unwrap().contains("Cannot load folder"));
            assert_eq!(loaded, local, "{path}/{key}");
            assert!(sync.push(&dir, &loaded).is_err());
            assert_eq!(fs::read_to_string(&shared).unwrap(), text);
            assert_eq!(read_files(), original, "{path}/{key}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn repeated_semester_ids_cannot_be_imported_or_pulled() {
        let dir = test_dir();
        let folder = dir.join("shared");
        let path = Some(folder.display().to_string());
        let mut stamp = store::FileStamp::empty();
        let (mut sync, mut local) =
            store::FolderSync::configure(&dir, &stamp.baseline, true, path).unwrap();
        local.preferences.selected_term_code = Some("202710".into());
        let mut plan = DegreePlan::default();
        for (season, year, title) in [
            (PlanSeason::Fall, 2026, "First"),
            (PlanSeason::Spring, 2027, "Second"),
        ] {
            let mut term = DegreePlanTerm::new(season, year);
            term.courses.push(DegreePlanCourse::other(title, "", 4.0));
            plan.terms.push(term);
        }
        local.add_degree_plan(plan);
        for _ in 0..2 {
            local.search_history.push("query".into());
            assert_eq!(
                save_changes(&dir, &mut local, &mut stamp, &mut sync),
                Ok(None)
            );
        }
        let files = ["user.json", "user.json.bak", "folder-sync.json"];
        let read_files = || files.map(|name| fs::read(dir.join(name)).unwrap());
        let original = read_files();
        let shared = folder.join("user.json");
        let valid: serde_json::Value = serde_json::from_slice(&fs::read(&shared).unwrap()).unwrap();
        let first = valid["degreePlans"][0]["terms"][0]["id"].clone();
        for id in [first, Uuid::nil().to_string().into()] {
            let mut repeated = valid.clone();
            repeated["degreePlans"][0]["terms"][1]["id"] = id;
            fs::write(&shared, repeated.to_string()).unwrap();
            fs::File::options()
                .write(true)
                .open(&shared)
                .unwrap()
                .set_modified(stamp.mtime.unwrap() + Duration::from_secs(10))
                .unwrap();
            let file = gio::File::for_path(&shared);
            assert_eq!(read_import(&file, &local.preferences), Err(INVALID_IMPORT));
            let (loaded, _, _, warning) = load_startup(&dir, "202710", &[]);
            assert!(warning.unwrap().contains("Cannot load folder"));
            assert_eq!(loaded, local);
            assert_eq!(read_files(), original);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_non_utf8_and_incomplete_imports_preserve_existing_data() {
        let dir = test_dir();
        let mut local = UserData::default();
        local.create_plan("Keep", "202710");
        local.preferences.folder_sync_path = Some("local".into());
        store::save_user(&dir, &local).unwrap();
        let path = dir.join("import.json");
        let file = gio::File::for_path(&path);
        let read = || read_import(&file, &local.preferences);
        assert_eq!(read(), Err(READ_ERROR));
        fs::write(&path, b"\xff").unwrap();
        assert_eq!(read(), Err(READ_ERROR));
        fs::write(&path, b"{}").unwrap();
        assert_eq!(read(), Err(INVALID_IMPORT));
        assert_eq!(store::load_user_checked(&dir).unwrap(), local);

        let mut imported = UserData::default();
        imported.preferences.folder_sync_enabled = true;
        imported.preferences.include_student_in_export = true;
        imported.create_plan("Replacement", "202710");
        fs::write(&path, store::export_json(&imported, true)).unwrap();
        let replacement = read().unwrap();
        assert_eq!(replacement.plans, imported.plans);
        assert_eq!(replacement.preferences, local.preferences);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelling_a_picker_is_silent_but_open_errors_are_reported() {
        for kind in [gtk::DialogError::Cancelled, gtk::DialogError::Dismissed] {
            let error = glib::Error::new(kind, "cancelled");
            assert!(selected_file(Err(error)).unwrap().is_none());
        }
        let error = glib::Error::new(gtk::DialogError::Failed, "failed");
        assert!(selected_file(Err(error)).is_err());
    }
}
