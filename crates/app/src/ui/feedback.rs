//! Present errors where the user is working, without taking keyboard focus.
use super::*;
use std::collections::VecDeque;

// Each overlay owns its toasts. Keep their order without extending their lives.
pub(super) type Notices = RefCell<VecDeque<glib::WeakRef<adw::Toast>>>;

fn enqueue<T>(pending: &mut VecDeque<T>, notice: T, error: bool) -> Option<T> {
    if error {
        let interrupted = pending.pop_front();
        pending.push_front(notice);
        interrupted
    } else {
        pending.push_back(notice);
        None
    }
}

fn needs_announcement(version: (u32, u32)) -> bool {
    // AdwToastOverlay announces each visible toast itself starting in 1.6.
    version < (1, 6)
}

/// Keep the overlay and its queue when a live course update replaces the page.
pub(super) struct DetailWindow {
    pub window: adw::Window,
    pub overlay: adw::ToastOverlay,
    notices: Notices,
}

impl DetailWindow {
    pub(super) fn new(window: adw::Window, page: &impl IsA<gtk::Widget>) -> Self {
        let overlay = adw::ToastOverlay::new();
        overlay.set_child(Some(page));
        window.set_content(Some(&overlay));
        Self {
            window,
            overlay,
            notices: Default::default(),
        }
    }
}

pub(super) fn present_detail(
    shell: &Rc<RefCell<Shell>>,
    window: adw::Window,
    page: &impl IsA<gtk::Widget>,
) {
    let detail = Rc::new(DetailWindow::new(window, page));
    detail
        .window
        .set_application(shell.borrow().window.application().as_ref());
    detail.window.connect_close_request({
        let shell = Rc::downgrade(shell);
        move |closing| {
            if let Some(shell) = shell.upgrade() {
                shell
                    .borrow()
                    .windows
                    .borrow_mut()
                    .retain(|item| item.window != *closing);
            }
            glib::Propagation::Proceed
        }
    });
    shell.borrow().windows.borrow_mut().push(detail.clone());
    detail.window.present();
}

pub(super) fn notify_active_detail(windows: &[Rc<DetailWindow>], text: &str, error: bool) -> bool {
    let Some(detail) = windows
        .iter()
        .find(|detail| detail.window.is_active() && detail.window.is_visible())
    else {
        return false;
    };
    show_notice(
        detail.window.upcast_ref(),
        &detail.notices,
        text,
        error,
        |toast| detail.overlay.add_toast(toast),
    );
    true
}

fn show_notice(
    parent: &gtk::Window,
    notices: &Notices,
    text: &str,
    error: bool,
    show: impl FnOnce(adw::Toast),
) {
    let toast = adw::Toast::builder().title(text).use_markup(false).build();
    if error {
        toast.set_priority(adw::ToastPriority::High);
        toast.set_timeout(6);
    }
    let interrupted = {
        let mut pending = notices.borrow_mut();
        pending.retain(|notice| notice.upgrade().is_some());
        enqueue(&mut pending, toast.downgrade(), error)
    };
    if needs_announcement((adw::major_version(), adw::minor_version())) {
        parent.announce(
            text,
            if error {
                gtk::AccessibleAnnouncementPriority::High
            } else {
                gtk::AccessibleAnnouncementPriority::Medium
            },
        );
    }
    show(toast);
    // A high priority toast pauses the visible one. Dismiss it only once
    // the error is showing, so queued notices stay put and nothing replays.
    if let Some(previous) = interrupted.and_then(|notice| notice.upgrade()) {
        previous.dismiss();
    }
}

impl Shell {
    pub(super) fn dialog_parent(&self) -> gtk::Window {
        self.preferences
            .upgrade()
            .filter(|window| window.is_visible())
            .map(|window| window.upcast())
            .unwrap_or_else(|| self.window.clone().upcast())
    }

    fn notify(&self, text: &str, error: bool) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if notify_active_detail(&self.windows.borrow(), text, error) {
            return;
        }
        let parent = self.dialog_parent();
        if let Some(settings) = parent.downcast_ref::<adw::PreferencesWindow>() {
            show_notice(&parent, &self.preferences_notices, text, error, |toast| {
                settings.add_toast(toast)
            });
        } else {
            show_notice(&parent, &self.notices, text, error, |toast| {
                self.toast.add_toast(toast)
            });
        }
    }

    pub(super) fn error(&self, text: &str) {
        self.notify(text, true);
    }

    pub(super) fn persist(&self, state: &mut State) -> bool {
        let Ok((data, stamp)) = store::save_merging(&self.user_dir, &state.data, &state.stamp)
        else {
            self.error("Could not save changes. Check the local data folder and try again.");
            return false;
        };
        state.data = data;
        state.stamp = stamp;
        if state.data.preferences.folder_sync_enabled {
            if let Some(dir) = &state.data.preferences.folder_sync_path {
                let dir = PathBuf::from(dir);
                let text = store::export_json(&state.data, false);
                if std::fs::create_dir_all(&dir)
                    .and_then(|_| std::fs::write(dir.join("user.json"), text))
                    .is_err()
                {
                    self.error("Saved locally. Could not write to the sync folder.");
                }
            }
        }
        true
    }
}

pub(super) fn toast(shell: &Rc<RefCell<Shell>>, text: &str) {
    shell.borrow().notify(text, false);
}

pub(super) fn error_notice(shell: &Rc<RefCell<Shell>>, text: &str) {
    shell.borrow().error(text);
}

pub(super) fn invalid(shell: &Rc<RefCell<Shell>>, field: &impl IsA<gtk::Editable>, message: &str) {
    let field = field.as_ref();
    field.add_css_class("error");
    for target in std::iter::once(field.clone()).chain(field.delegate()) {
        target.update_state(&[gtk::accessible::State::Invalid(
            gtk::AccessibleInvalidState::True,
        )]);
        target.update_property(&[gtk::accessible::Property::Description(message)]);
    }
    error_notice(shell, message);
}

pub(super) fn chosen_path(
    shell: &Rc<RefCell<Shell>>,
    result: Result<gio::File, glib::Error>,
) -> Option<PathBuf> {
    match result {
        Ok(file) => {
            let path = file.path();
            if path.is_none() {
                error_notice(shell, "Choose a local file.");
            }
            path
        }
        Err(error) => {
            if !cancelled(&error) {
                error_notice(shell, "Could not open the file chooser. Try again.");
            }
            None
        }
    }
}

fn cancelled(error: &glib::Error) -> bool {
    error.matches(gtk::DialogError::Dismissed)
        || error.matches(gtk::DialogError::Cancelled)
        || error.matches(gio::IOErrorEnum::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_replace_only_the_visible_notice_without_replaying_it() {
        let mut notices = VecDeque::new();
        assert_eq!(enqueue(&mut notices, "Saved", false), None);
        assert_eq!(enqueue(&mut notices, "Seat alert", false), None);
        assert_eq!(enqueue(&mut notices, "Invalid time", true), Some("Saved"));
        assert_eq!(
            enqueue(&mut notices, "Invalid code", true),
            Some("Invalid time")
        );
        assert_eq!(notices, ["Invalid code", "Seat alert"]);
    }

    #[test]
    fn only_announce_toasts_manually_on_older_adwaita() {
        assert!(needs_announcement((1, 5)));
        assert!(!needs_announcement((1, 6)));
        assert!(!needs_announcement((2, 0)));
    }

    #[test]
    fn closing_a_chooser_is_quiet_but_failed_operations_are_errors() {
        for reason in [gtk::DialogError::Dismissed, gtk::DialogError::Cancelled] {
            assert!(cancelled(&glib::Error::new(reason, "cancel")));
        }
        assert!(cancelled(&glib::Error::new(
            gio::IOErrorEnum::Cancelled,
            "cancel"
        )));
        assert!(!cancelled(&glib::Error::new(
            gtk::DialogError::Failed,
            "failed"
        )));
    }

    #[test]
    fn invalid_imports_do_not_become_an_empty_plan() {
        for bad in [
            "{",
            "[]",
            "{}",
            r#"{"anotherApp":true}"#,
            r#"{"plans":[{}]}"#,
            r#"{"version":999,"plans":[]}"#,
        ] {
            assert!(store::import_json(bad).is_none(), "{bad}");
        }
        let data = UserData::default();
        let backup = store::export_json(&data, false);
        assert_eq!(store::import_json(&backup), Some(data));
        let full: serde_json::Value = serde_json::from_str(&backup).unwrap();
        for key in full.as_object().unwrap().keys() {
            let mut partial = full.clone();
            partial.as_object_mut().unwrap().remove(key);
            assert!(store::import_json(&partial.to_string()).is_none(), "{key}");
        }
        let mut invalid = full;
        for version in ["0", "-1", "2", "4294967297", "1.5", r#""1""#] {
            invalid["version"] = serde_json::from_str(version).unwrap();
            assert!(store::import_json(&invalid.to_string()).is_none());
        }
        invalid["version"] = USER_FILE_VERSION.into();
        invalid["plans"] = serde_json::json!([{}]);
        assert!(store::import_json(&invalid.to_string()).is_none());
    }
}
