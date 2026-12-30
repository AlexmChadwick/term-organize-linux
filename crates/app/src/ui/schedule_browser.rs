//! Preview a generated or starred week without changing the plan's chosen sections.
use super::*;
use std::borrow::Cow;

const PAGE_SIZE: usize = 12;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Saved,
    Generated,
    Favorites,
}

#[derive(Default)]
pub(super) struct Browser {
    generated: Option<Vec<GeneratedSchedule>>,
    view: View,
    picked: usize,
}

impl Browser {
    pub(super) fn generated(results: Vec<GeneratedSchedule>) -> Self {
        Self {
            generated: Some(results),
            view: View::Generated,
            picked: 0,
        }
    }

    fn show(&mut self, view: View) {
        self.view = view;
        self.picked = 0;
    }

    fn visible(&self, plan: &SchedulePlan, index: &CatalogIndex) -> Cow<'_, [GeneratedSchedule]> {
        match self.view {
            View::Generated => Cow::Borrowed(self.generated.as_deref().unwrap_or_default()),
            View::Favorites => Cow::Owned(schedule::favorites_of(
                plan,
                index,
                &plan.preferences.clone().unwrap_or_default(),
            )),
            View::Saved => {
                let sections: Vec<_> = schedule::pinned_sections(plan, Some(index))
                    .into_iter()
                    .flatten()
                    .collect();
                if sections.is_empty() {
                    return Cow::Borrowed(&[]);
                }
                Cow::Owned(vec![GeneratedSchedule::from_sections(
                    &sections,
                    &plan.preferences.clone().unwrap_or_default(),
                )])
            }
        }
    }

    fn selection(&self, count: usize) -> usize {
        // Removing the current favorite selects the next one, or the previous
        // one if the last row was removed.
        self.picked.min(count.saturating_sub(1))
    }

    pub(super) fn current(
        &self,
        plan: &SchedulePlan,
        index: &CatalogIndex,
    ) -> Option<GeneratedSchedule> {
        let shown = self.visible(plan, index);
        shown.get(self.selection(shown.len())).cloned()
    }

    pub(super) fn snapshot(&self, plan: &SchedulePlan, index: &CatalogIndex) -> Preview {
        let shown = self.visible(plan, index);
        let total = shown.len();
        let picked = self.selection(total);
        let start = picked / PAGE_SIZE * PAGE_SIZE;
        let rows = shown
            .iter()
            .enumerate()
            .skip(start)
            .take(PAGE_SIZE)
            .map(|(i, item)| {
                let mut label = format!("{}. {}", i + 1, item.crns.join(", "));
                if item.is_favorite(plan) {
                    label.push_str("  ★");
                }
                for reason in &item.reasons {
                    label.push_str(" · ");
                    label.push_str(&reason.text);
                }
                label
            })
            .collect();
        Preview {
            view: self.view,
            has_generated: self.generated.is_some(),
            rows,
            total,
            start,
            picked,
            current: shown.get(picked).cloned(),
        }
    }
}

#[derive(Default)]
pub(super) struct Preview {
    view: View,
    has_generated: bool,
    rows: Vec<String>,
    total: usize,
    start: usize,
    picked: usize,
    pub(super) current: Option<GeneratedSchedule>,
}

impl Preview {
    pub(super) fn no_results(&self) -> bool {
        self.view == View::Generated && self.total == 0
    }

    pub(super) fn append_to(
        &self,
        main: &gtk::Box,
        shell: &Rc<RefCell<Shell>>,
        plan: &SchedulePlan,
    ) {
        let modes = wrapping_box();
        for (view, label) in [
            (View::Saved, "Saved sections"),
            (View::Generated, "Generated"),
            (View::Favorites, "Favorites"),
        ] {
            if view == View::Generated && !self.has_generated {
                continue;
            }
            let button = gtk::ToggleButton::with_label(label);
            button.set_active(view == self.view);
            let shell = shell.clone();
            button.connect_clicked(move |_| {
                shell.borrow().state.borrow_mut().browser.show(view);
                refresh(&shell);
            });
            modes.append(&button);
        }
        main.append(&modes);

        let Some(current) = self.current.as_ref() else {
            main.append(&dim_label(match self.view {
                View::Saved => "Generate schedules to compare weeks and choose sections for this plan.",
                View::Generated => "No schedules fit the current rules.",
                View::Favorites => "No favorites available. Use Add to Favorites on a generated schedule to keep it here. Favorites with missing sections or courses are hidden.",
            }));
            return;
        };
        if self.view == View::Saved {
            main.append(&heading_label(&format!(
                "Saved CRNs · {}",
                current.crns.join(", ")
            )));
            return;
        }

        let start = self.start;
        let end = start + self.rows.len();
        let noun = match (self.view, self.total) {
            (View::Favorites, 1) => "favorite",
            (View::Favorites, _) => "favorites",
            (_, 1) => "schedule",
            _ => "schedules",
        };
        let heading = if self.total > PAGE_SIZE {
            format!("{} to {end} of {} {noun}", start + 1, self.total)
        } else {
            format!("{} {noun}", self.total)
        };
        let navigation = wrapping_box();
        navigation.append(&heading_label(&heading));
        if self.total > PAGE_SIZE {
            for (label, target) in [
                ("Previous", start.checked_sub(PAGE_SIZE)),
                ("Next", (end < self.total).then_some(end)),
            ] {
                let button = gtk::Button::with_label(label);
                button.set_sensitive(target.is_some());
                let shell = shell.clone();
                button.connect_clicked(move |_| {
                    if let Some(i) = target {
                        pick(&shell, i);
                    }
                });
                navigation.append(&button);
            }
        }
        main.append(&navigation);

        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        for (i, text) in self.rows.iter().enumerate() {
            let label = gtk::Label::new(Some(text));
            label.set_xalign(0.0);
            label.set_wrap(true);
            label.set_margin_top(6);
            label.set_margin_bottom(6);
            label.set_margin_start(8);
            let row = gtk::ListBoxRow::new();
            row.set_child(Some(&label));
            list.append(&row);
            if start + i == self.picked {
                row.set_widget_name(KeepFocus::ScheduleResult.widget_name());
                list.select_row(Some(&row));
            }
        }
        list.connect_row_selected({
            let shell = shell.clone();
            move |_, row| {
                let Some(row) = row else { return };
                let Ok(i) = usize::try_from(row.index()) else {
                    return;
                };
                pick(&shell, start + i);
            }
        });
        main.append(
            &gtk::ScrolledWindow::builder()
                .child(&list)
                .min_content_height(140)
                .build(),
        );

        let actions = wrapping_box();
        let plan_id = plan.id;
        let favorite = current.is_favorite(plan);
        let star = gtk::Button::with_label(if favorite {
            "Remove from Favorites"
        } else {
            "Add to Favorites"
        });
        star.connect_clicked({
            let shell = shell.clone();
            let current = current.clone();
            move |_| {
                edit(&shell, plan_id, false, |plan, _| {
                    current.set_favorite(plan, !favorite);
                    true
                })
            }
        });
        actions.append(&star);
        let apply = gtk::Button::with_label("Use This Schedule");
        apply.add_css_class("suggested-action");
        apply.connect_clicked({
            let shell = shell.clone();
            let crns = current.crns.clone();
            move |_| {
                edit(&shell, plan_id, true, |plan, index| {
                    schedule::adopt_generated_schedule(plan, &crns, index) > 0
                })
            }
        });
        actions.append(&apply);
        main.append(&actions);
        main.append(&dim_label("Use This Schedule fills unchosen sections only. Clear a saved section first to choose a different one."));
    }
}

/// Preview another result and leave keyboard focus on its row.
fn pick(shell: &Rc<RefCell<Shell>>, i: usize) {
    shell.borrow().state.borrow_mut().browser.picked = i;
    hold_focus(shell, KeepFocus::ScheduleResult);
    refresh(shell);
}

/// Offer removal by CRN when a missing section cannot be tied to one row.
pub(super) fn append_unlisted(
    main: &gtk::Box,
    shell: &Rc<RefCell<Shell>>,
    plan_id: Uuid,
    crns: &[String],
) {
    if crns.is_empty() {
        return;
    }
    main.append(&dim_label(
        "These saved CRNs are not in the current catalog, and the plan does not record which course they were for. A course locked by one stays locked until you remove it.",
    ));
    let actions = wrapping_box();
    for crn in crns {
        let button = gtk::Button::with_label(&format!("Remove CRN {crn}"));
        let shell = shell.clone();
        let crn = crn.clone();
        button.connect_clicked(move |_| {
            edit(&shell, plan_id, true, |plan, index| {
                schedule::remove_unlisted_crn(plan, &crn, index)
            })
        });
        actions.append(&button);
    }
    main.append(&actions);
}

pub(super) fn clear(shell: &Rc<RefCell<Shell>>, plan_id: Uuid, row_id: Uuid) {
    edit(shell, plan_id, true, |plan, index| {
        schedule::clear_section(plan, row_id, index)
    });
}

fn edit(
    shell: &Rc<RefCell<Shell>>,
    plan_id: Uuid,
    changes_sections: bool,
    change: impl FnOnce(&mut SchedulePlan, &CatalogIndex) -> bool,
) {
    let result = {
        let shell_ref = shell.borrow();
        let mut state = shell_ref.state.borrow_mut();
        if current_plan_id(&state) != Some(plan_id) {
            return;
        }
        let State { data, index, .. } = &mut *state;
        let Some(plan) = data.plans.iter_mut().find(|plan| plan.id == plan_id) else {
            return;
        };
        let before = plan.clone();
        let changed = change(plan, index);
        let result = if changed {
            plan.updated_at = now_secs();
            try_persist(&mut state)
        } else {
            Ok(())
        };
        if result.is_err() {
            state.data.update_plan(plan_id, |plan| *plan = before);
        } else if changes_sections {
            state.browser = Browser::default();
        }
        result.map(|_| changed)
    };
    refresh(shell);
    match result {
        Err(error) => toast(shell, &format!("Could not save schedule. {error}")),
        Ok(false) => toast(shell, "No sections changed. Existing choices were kept."),
        Ok(true) if changes_sections => toast(shell, "Saved sections updated"),
        Ok(true) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(count: usize) -> (SchedulePlan, CatalogIndex) {
        let sections: Vec<_> = (1..=count)
            .map(|i| {
                json!({
                    "crn": i.to_string(), "subject": "TEST", "number": "1000", "seatsRemaining": 2
                })
            })
            .collect();
        let catalog = serde_json::from_value(json!({
            "version": 1,
            "term": {"code": "202710", "bannerDescription": "Fall 2026 Semester"},
            "courses": [{"subject": "TEST", "number": "1000", "title": "Example"}],
            "subjects": [], "attributes": [], "campuses": [], "sections": sections
        }))
        .unwrap();
        let mut data = UserData::default();
        let plan = data.create_plan("Example", "202710");
        data.add_course(CourseKey::parse("TEST 1000").unwrap(), plan.id);
        let mut plan = data.plans.remove(0);
        plan.favorite_combinations = (1..=count).map(|i| vec![i.to_string()]).collect();
        (plan, CatalogIndex::build(catalog))
    }

    #[test]
    fn favorites_reopen_without_generation_and_removal_selects_a_neighbor() {
        let (mut plan, index) = fixture(3);
        plan.favorite_combinations.push(vec!["gone".into()]);
        let mut browser = Browser::default();
        browser.show(View::Favorites);
        let first = browser.snapshot(&plan, &index);
        assert!(!first.has_generated);
        assert_eq!(first.total, 3);
        assert_eq!(first.current.unwrap().crns, ["3"]);
        browser.picked = 1;
        for expected in ["2", "1", "3"] {
            let current = browser.current(&plan, &index).unwrap();
            assert_eq!(current.crns, [expected]);
            assert_eq!(schedule::copy_crns(&current.sections), expected);
            current.set_favorite(&mut plan, false);
        }
        let empty = browser.snapshot(&plan, &index);
        assert!(empty.current.is_none());
        assert!(!empty.no_results());
        assert!(plan.selected_crns.is_empty());
        assert_eq!(plan.favorite_combinations, [vec!["gone"]]);
    }

    #[test]
    fn preview_actions_follow_the_selected_page_and_saved_sections_survive_reopening() {
        let (mut plan, index) = fixture(PAGE_SIZE + 1);
        let results = schedule::favorites_of(&plan, &index, &SchedulePreferences::default());
        plan.favorite_combinations.clear();
        let mut browser = Browser::generated(results);
        assert_eq!(browser.snapshot(&plan, &index).rows.len(), PAGE_SIZE);
        browser.picked = PAGE_SIZE;
        let page = browser.snapshot(&plan, &index);
        assert_eq!(page.start, PAGE_SIZE);
        assert_eq!(page.rows.len(), 1);
        let preview = page.current.unwrap();
        assert_eq!(preview.crns, ["1"]);
        preview.set_favorite(&mut plan, true);
        assert_eq!(browser.current(&plan, &index).unwrap().crns, preview.crns);
        browser.show(View::Saved);
        assert!(browser.current(&plan, &index).is_none());
        browser.show(View::Favorites);
        let favorite = browser.current(&plan, &index).unwrap();
        assert_eq!(favorite.crns, ["1"]);
        browser.show(View::Generated);
        assert_eq!(browser.snapshot(&plan, &index).total, PAGE_SIZE + 1);
        assert_eq!(browser.snapshot(&plan, &index).picked, 0);
        schedule::adopt_generated_schedule(&mut plan, &favorite.crns, &index);
        let saved = Browser::default().current(&plan, &index).unwrap();
        assert_eq!(saved.crns, ["1"]);
        assert!(Browser::generated(vec![])
            .snapshot(&plan, &index)
            .no_results());
    }

    fn button(root: &gtk::Widget, name: &str) -> Option<gtk::Button> {
        if let Some(button) = root.downcast_ref::<gtk::Button>() {
            if button.label().as_deref() == Some(name) {
                return Some(button.clone());
            }
        }
        let mut child = root.first_child();
        while let Some(widget) = child {
            if let Some(found) = button(&widget, name) {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }

    /// Open Schedules on a saved plan with these courses and selected CRNs.
    fn open_plan(codes: &[&str], selected: &[&str]) -> gtk::Window {
        let dir = std::env::var_os("TERMORGANIZE_DATA").expect("isolated test directory");
        assert!(std::fs::read_dir(dir).unwrap().next().is_none());
        let mut data = UserData::default();
        data.preferences.has_completed_onboarding = true;
        data.preferences.selected_term_code = Some("202710".into());
        let plan = data.create_plan("Example", "202710");
        for code in codes {
            data.add_course(CourseKey::parse(code).unwrap(), plan.id);
        }
        data.plans[0].selected_crns = selected.iter().map(|crn| crn.to_string()).collect();
        store::save(&data).unwrap();

        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.connect_startup(install_actions);
        app.register(None::<&gio::Cancellable>).unwrap();
        present(&app, Some("termorganize://schedule".into()), true);
        app.windows().remove(0)
    }

    fn press(window: &gtk::Window, label: &str) {
        button(window.upcast_ref(), label)
            .unwrap_or_else(|| panic!("Missing schedule control {label}"))
            .emit_clicked();
    }

    /// The focused result's text. Fails if focus is anywhere but a result.
    fn focused_result(window: &gtk::Window) -> (gtk::ListBoxRow, String) {
        let row = gtk::prelude::RootExt::focus(window)
            .and_downcast::<gtk::ListBoxRow>()
            .expect("focus stays on a result row");
        assert!(row.is_selected());
        let text = row.child().and_downcast::<gtk::Label>().unwrap().text();
        (row, text.to_string())
    }

    /// Check the focused result's number and that Copy CRNs follows it.
    fn assert_active(window: &gtk::Window, number: usize) {
        let (_, text) = focused_result(window);
        press(window, "Copy CRNs");
        let copied = window
            .clipboard()
            .content()
            .unwrap()
            .value(glib::Type::STRING)
            .unwrap()
            .get::<String>()
            .unwrap();
        assert!(!copied.is_empty());
        let shown = text.split(" · ").next().unwrap();
        assert_eq!(shown, format!("{number}. {copied}"));
    }

    /// Emit the action GTK binds to Down (or End) on the focused result's list.
    fn move_focus(window: &gtk::Window, step: gtk::MovementStep) {
        focused_result(window)
            .0
            .parent()
            .and_downcast::<gtk::ListBox>()
            .unwrap()
            .emit_move_cursor(step, 1, false, false);
    }

    fn settle() {
        let done = Rc::new(Cell::new(false));
        glib::timeout_add_local_once(Duration::from_millis(700), {
            let done = done.clone();
            move || done.set(true)
        });
        while !done.get() {
            glib::MainContext::default().iteration(true);
        }
    }

    fn list_scroll(row: &gtk::ListBoxRow) -> gtk::Adjustment {
        row.ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .unwrap()
            .vadjustment()
    }

    #[test]
    #[ignore = "run with a fresh TERMORGANIZE_DATA under Xvfb, see CI"]
    fn gtk_unlisted_crn_and_keyboard_results() {
        let window = open_plan(&["ENGW 1111", "CS 3000"], &["GONE"]);
        // Either course could own the CRN, so neither row offers to clear it.
        assert!(button(window.upcast_ref(), "Clear section").is_none());
        press(&window, "Remove CRN GONE");
        assert!(store::load().plans[0].selected_crns.is_empty());
        assert!(button(window.upcast_ref(), "Remove CRN GONE").is_none());

        press(&window, "Generate");
        settle();
        find_named(window.upcast_ref(), KeepFocus::ScheduleResult.widget_name())
            .unwrap()
            .grab_focus();
        assert_active(&window, 1);
        move_focus(&window, gtk::MovementStep::DisplayLines);
        assert_active(&window, 2);
        move_focus(&window, gtk::MovementStep::DisplayLines);
        assert_active(&window, 3);
        move_focus(&window, gtk::MovementStep::BufferEnds);
        assert_active(&window, PAGE_SIZE);
        settle();
        // The end of the page is scrolled into view, and Next returns to the top.
        assert!(list_scroll(&focused_result(&window).0).value() > 1.0);
        press(&window, "Next");
        assert_active(&window, PAGE_SIZE + 1);
        settle();
        assert_active(&window, PAGE_SIZE + 1);
        assert!(list_scroll(&focused_result(&window).0).value() < 1.0);
        press(&window, "Previous");
        assert_active(&window, 1);
    }

    #[test]
    #[ignore = "run with a fresh TERMORGANIZE_DATA under Xvfb, see CI"]
    fn gtk_star_apply_and_clear() {
        let window = open_plan(&["CS 3000"], &["GONE"]);
        let click = |label: &str| press(&window, label);
        // The only course must own the missing CRN, so its row can clear it.
        assert!(button(window.upcast_ref(), "Remove CRN GONE").is_none());
        click("Clear section");
        assert!(store::load().plans[0].selected_crns.is_empty());
        click("Generate");
        click("Add to Favorites");
        let starred = store::load().plans.remove(0);
        assert_eq!(starred.favorite_combinations.len(), 1);
        assert!(starred.selected_crns.is_empty());
        click("Saved sections");
        click("Favorites");
        click("Use This Schedule");
        let saved = store::load().plans.remove(0);
        assert_eq!(saved.selected_crns, starred.favorite_combinations[0]);
        assert_eq!(
            saved.courses[0].pinned_crn.as_ref(),
            saved.selected_crns.first()
        );
        click("Favorites");
        click("Remove from Favorites");
        let unstarred = store::load().plans.remove(0);
        assert!(unstarred.favorite_combinations.is_empty());
        assert_eq!(unstarred.selected_crns, saved.selected_crns);
        click("Saved sections");
        click("Clear section");
        let cleared = store::load().plans.remove(0);
        assert!(cleared.selected_crns.is_empty());
        assert!(cleared.courses[0].pinned_crn.is_none());
    }
}
