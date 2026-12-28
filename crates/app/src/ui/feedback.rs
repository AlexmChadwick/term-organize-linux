//! Present errors where the user is working, without taking keyboard focus.
use super::*;

fn needs_announcement(version: (u32, u32)) -> bool {
    // AdwToastOverlay announces each visible toast itself starting in 1.6.
    version < (1, 6)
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
        let toast = adw::Toast::builder().title(text).use_markup(false).build();
        if error {
            // A high priority toast otherwise interrupts the old error and
            // replays its now stale announcement after the new one expires.
            if let Some(previous) = self.last_error.upgrade() {
                previous.dismiss();
            }
            self.last_error.set(Some(&toast));
            toast.set_priority(adw::ToastPriority::High);
            toast.set_timeout(6);
        }
        let parent = self.dialog_parent();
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
        if let Some(settings) = parent.downcast_ref::<adw::PreferencesWindow>() {
            settings.add_toast(toast);
        } else {
            self.toast.add_toast(toast);
        }
    }

    pub(super) fn error(&self, text: &str) {
        self.notify(text, true);
    }

    pub(super) fn persist(&self, state: &mut State) -> bool {
        let Ok((data, stamp)) = store::save_merging(&store::data_dir(), &state.data, &state.stamp)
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

// A failed decode must never replace the user's current plans with defaults.
pub(super) fn parse_backup(text: &str) -> Option<UserData> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    if ![
        "preferences",
        "plans",
        "degreePlans",
        "watchlist",
        "saved",
        "recents",
        "searchHistory",
    ]
    .iter()
    .any(|key| object.contains_key(*key))
    {
        return None;
    }
    let mut data: UserData = serde_json::from_value(value).ok()?;
    if data.version > USER_FILE_VERSION {
        return None;
    }
    store::keep_one_primary(&mut data);
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert!(parse_backup(bad).is_none(), "{bad}");
        }
        let data = UserData::default();
        assert_eq!(parse_backup(&store::export_json(&data, false)), Some(data));
    }
}
