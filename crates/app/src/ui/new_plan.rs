// SPDX-License-Identifier: AGPL-3.0-only
//! Preview and create a degree plan, following MacNewDegreePlanSheet.swift.

use super::*;

struct Form {
    state: Rc<RefCell<State>>,
    sources: Vec<Uuid>,
    default_name: String,
    name: adw::EntryRow,
    name_hint: gtk::Label,
    program: adw::EntryRow,
    program_edited: Cell<bool>,
    source: adw::ComboRow,
    include: adw::SwitchRow,
    preview: gtk::Box,
    draft: RefCell<Option<DegreePlan>>,
    now: f64,
    catalogs: RefCell<HashMap<String, CatalogIndex>>,
}

impl Form {
    fn new(state: Rc<RefCell<State>>) -> Self {
        let sources = adw::ComboRow::builder()
            .title("Start from")
            .use_markup(false)
            .build();
        let (ids, default_name) = {
            let state = state.borrow();
            let plans = planlogic::degree_plan_sources(&state.data.degree_plans);
            let choices = gtk::StringList::new(&[]);
            for plan in &plans {
                let note = if plan.is_primary { " (primary)" } else { "" };
                choices.append(&format!("Copy “{}”{note}", plan.name));
            }
            choices.append("Empty plan");
            sources.set_model(Some(&choices));
            sources.set_selected(0);
            sources.set_visible(!plans.is_empty());
            let name =
                planlogic::unique_plan_name("New Plan", plans.iter().map(|p| p.name.as_str()));
            (plans.iter().map(|p| p.id).collect(), name)
        };
        let name = adw::EntryRow::builder()
            .title("Plan name")
            .text(default_name.as_str())
            .activates_default(true)
            .build();
        let program = adw::EntryRow::builder()
            .title("Program (optional)")
            .activates_default(true)
            .build();
        let include = adw::SwitchRow::builder()
            .title("Include courses from My Schedule")
            .subtitle("Add the primary schedule for each term that hasn't ended.")
            .active(true)
            .build();
        let preview = gtk::Box::new(gtk::Orientation::Vertical, 8);
        name.set_widget_name("plan-name");
        program.set_widget_name("plan-program");
        sources.set_widget_name("plan-source");
        include.set_widget_name("plan-schedules");
        preview.set_widget_name("plan-preview");
        Self {
            state,
            sources: ids,
            default_name,
            name,
            name_hint: dim_label(""),
            program,
            program_edited: Cell::new(false),
            source: sources,
            include,
            preview,
            draft: RefCell::new(None),
            now: now_secs(),
            catalogs: RefCell::new(HashMap::new()),
        }
    }

    fn source_id(&self) -> Option<Uuid> {
        self.sources.get(self.source.selected() as usize).copied()
    }

    fn unique_name(&self) -> String {
        let text = self.name.text();
        let base = if text.trim().is_empty() {
            &self.default_name
        } else {
            text.trim()
        };
        let state = self.state.borrow();
        planlogic::unique_plan_name(
            base,
            state.data.degree_plans.iter().map(|p| p.name.as_str()),
        )
    }

    fn update_name_hint(&self) {
        let name = self.unique_name();
        self.name_hint
            .set_text(&format!("This plan will be saved as “{name}”."));
        self.name_hint.set_visible(name != self.name.text().trim());
    }

    fn update_preview(&self) {
        while let Some(child) = self.preview.first_child() {
            self.preview.remove(&child);
        }
        let state = self.state.borrow();
        let source = self
            .source_id()
            .and_then(|id| state.data.degree_plans.iter().find(|p| p.id == id));
        if source.is_none() && self.source_id().is_some() {
            self.preview.append(&dim_label(
                "The selected plan was removed. Choose another starting point.",
            ));
            self.draft.replace(None);
            return;
        }
        if !self.program_edited.get() {
            self.program.set_text(
                source
                    .and_then(|p| p.program.as_deref())
                    .unwrap_or_default(),
            );
            self.program_edited.set(false);
        }
        let schedules = if self.include.is_active() {
            state.data.plans.as_slice()
        } else {
            &[]
        };
        let catalogs = self.catalogs.borrow();
        let draft = planlogic::new_degree_plan_draft_at(
            &self.default_name,
            source,
            schedules,
            self.now,
            |code| {
                if code == state.index.catalog.term.code {
                    Some(&state.index)
                } else {
                    catalogs.get(code)
                }
            },
        );
        if draft.completed.is_empty() && draft.terms.is_empty() {
            self.preview.append(&dim_label(
                "This plan starts empty. You can add semesters and courses after creating it.",
            ));
        } else {
            let n = draft.completed.len();
            let noun = if n == 1 { "course" } else { "courses" };
            let credits = draft.completed_credits();
            self.preview.append(&heading_label(&format!(
                "Completed · {n} {noun} · {}",
                credit_label(credits, credits)
            )));
            if draft.terms.is_empty() {
                self.preview.append(&dim_label("No semesters planned yet."));
            }
            for term in &draft.terms {
                let credits = term.credits();
                self.preview.append(&heading_label(&format!(
                    "{} · {}",
                    term.name(),
                    credit_label(credits, credits)
                )));
                let codes = term
                    .courses
                    .iter()
                    .map(|c| {
                        c.key
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_else(|| c.label.clone())
                    })
                    .collect::<Vec<_>>();
                let label = dim_label(&if codes.is_empty() {
                    "No courses yet".into()
                } else {
                    codes.join(", ")
                });
                label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                self.preview.append(&label);
            }
        }
        self.draft.replace(Some(draft));
    }

    /// Commit the preview once. Leave both the form and the user's data intact on a failed save.
    fn save(&self) -> Result<(), &'static str> {
        let mut draft = self
            .draft
            .borrow()
            .clone()
            .ok_or("Choose a starting point first.")?;
        draft.name = self.unique_name();
        let program = self.program.text();
        draft.program = (!program.trim().is_empty()).then(|| program.trim().to_string());
        draft.created_at = Some(termorganize_core::sync::unix_to_iso8601(now_secs()));
        draft.updated_at = draft.created_at.clone();
        let mut state = self.state.borrow_mut();
        if self
            .source_id()
            .is_some_and(|id| !state.data.degree_plans.iter().any(|p| p.id == id))
        {
            return Err("The selected plan was removed. Choose another starting point.");
        }
        let mut data = state.data.clone();
        let id = data.add_degree_plan(draft);
        // Linux keeps each plan's downloaded audit separate from user.json.
        let requirements = self
            .source_id()
            .and_then(|src| state.requirements.get(&src))
            .cloned();
        if let Some(req) = &requirements {
            save_requirements(id, req).map_err(|_| {
                "Couldn't save the copied requirements. Check your data folder and try again."
            })?;
        }
        let Ok((saved, stamp)) = store::save_merging(&store::data_dir(), &data, &state.stamp)
        else {
            if requirements.is_some() {
                let _ = std::fs::remove_file(requirements_dir().join(format!("{id}.json")));
            }
            return Err("Couldn't save the plan. Check your data folder and try again.");
        };
        state.data = saved;
        state.stamp = stamp;
        if let Some(req) = requirements {
            state.requirements.insert(id, req);
        }
        state.degree = Some(id);
        save_to_folder(&state);
        Ok(())
    }
}

pub(super) fn new_degree(shell: &Rc<RefCell<Shell>>) {
    let form = Rc::new(Form::new(shell.borrow().state.clone()));
    let cancel = gtk::Button::with_label("Cancel");
    cancel.set_widget_name("plan-cancel");
    let create = gtk::Button::with_label("Create");
    create.set_widget_name("plan-create");
    create.add_css_class("suggested-action");
    let header = adw::HeaderBar::new();
    header.set_show_start_title_buttons(false);
    header.set_show_end_title_buttons(false);
    header.pack_start(&cancel);
    header.pack_end(&create);

    let fields = adw::PreferencesGroup::new();
    fields.add(&form.name);
    fields.add(&form.program);
    let options = adw::PreferencesGroup::new();
    options.add(&form.source);
    options.add(&form.include);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.set_margin_top(16);
    body.set_margin_bottom(20);
    body.set_margin_start(18);
    body.set_margin_end(18);
    body.append(&fields);
    body.append(&form.name_hint);
    body.append(&options);
    body.append(&heading_label("Preview"));
    body.append(&form.preview);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&body)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&scroll));
    let error = heading_label("");
    error.add_css_class("error");
    error.set_visible(false);
    view.add_bottom_bar(&error);
    let dialog = adw::Dialog::builder()
        .title("New Degree Plan")
        .content_width(540)
        .content_height(600)
        .child(&view)
        .default_widget(&create)
        .focus_widget(&form.name)
        .build();

    form.name.connect_changed(glib::clone!(
        #[weak]
        form,
        move |_| form.update_name_hint()
    ));
    form.program.connect_changed(glib::clone!(
        #[weak]
        form,
        move |_| form.program_edited.set(true)
    ));
    form.source.connect_selected_notify(glib::clone!(
        #[weak]
        form,
        move |_| form.update_preview()
    ));
    form.include.connect_active_notify(glib::clone!(
        #[weak]
        form,
        move |_| form.update_preview()
    ));
    cancel.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    create.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        #[strong]
        shell,
        #[strong]
        form,
        move |button| {
            match form.save() {
                Ok(()) => {
                    button.set_sensitive(false);
                    dialog.close();
                    select_area(&shell, 6);
                }
                Err(message) => {
                    error.set_text(message);
                    error.set_visible(true);
                }
            }
        }
    ));
    form.update_name_hint();
    form.update_preview();
    form.name.select_region(0, -1);
    dialog.present(Some(&shell.borrow().window));

    // Read other terms once, off the GTK thread. Never contact Banner to build a draft.
    let codes: HashSet<String> = {
        let state = form.state.borrow();
        planlogic::draft_schedules(&state.data.plans, form.now)
            .filter(|p| p.term_code != state.index.catalog.term.code)
            .map(|p| p.term_code.clone())
            .collect()
    };
    if !codes.is_empty() {
        create.set_sensitive(false);
        let status = dim_label("Reading local catalogs…");
        body.insert_child_after(&status, Some(&options));
        glib::spawn_future_local(async move {
            let catalogs = gio::spawn_blocking(move || {
                codes
                    .into_iter()
                    .filter_map(|code| index_for_code(&code).map(|index| (code, index)))
                    .collect()
            })
            .await
            .unwrap_or_default();
            form.catalogs.replace(catalogs);
            form.update_preview();
            status.set_visible(false);
            create.set_sensitive(true);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(condition: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(10), "GTK timed out");
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn preview(dialog: &adw::Dialog) -> String {
        let root = find_named(dialog.upcast_ref(), "plan-preview").unwrap();
        let mut child = root.first_child();
        let mut lines = Vec::new();
        while let Some(row) = child {
            if let Some(label) = row.downcast_ref::<gtk::Label>() {
                lines.push(label.text().to_string());
            }
            child = row.next_sibling();
        }
        lines.join("\n")
    }

    #[test]
    #[ignore = "run in its own process under Xvfb, see CI"]
    fn preview_cancel_and_create() {
        let dir = std::env::temp_dir().join(format!("new-plan-{}", Uuid::new_v4()));
        std::env::set_var("TERMORGANIZE_DATA", &dir);
        let mut data = UserData::default();
        data.preferences.has_completed_onboarding = true;
        data.preferences.selected_term_code = Some("202730".into());
        let id = data.add_degree_plan(DegreePlan {
            name: "New Plan".into(),
            program: Some("CS".into()),
            completed: vec![DegreePlanCourse::other("Transfer", "Elective", 1.0)],
            ..Default::default()
        });
        data.add_degree_plan(DegreePlan {
            name: "Other".into(),
            program: Some("ART".into()),
            ..Default::default()
        });
        let schedule = data.create_plan("My Schedule", "209930");
        data.add_course(CourseKey::parse("CS 3000").unwrap(), schedule.id);
        let summer = data.create_plan("Summer", "209940");
        data.add_course(CourseKey::parse("CS 3650").unwrap(), summer.id);
        store::save_user(&dir, &data).unwrap();
        let requirements = ProgramRequirements {
            year: CatalogYear::new(2026),
            program: CatalogProgram {
                title: "CS".into(),
                path: "cs/".into(),
            },
            sections: vec![],
            total_hours: None,
            fetched_at: 0.0,
            course_titles: Default::default(),
            universitywide: None,
        };
        save_requirements(id, &requirements).unwrap();
        adw::init().unwrap();
        gtk::Settings::default()
            .unwrap()
            .set_gtk_enable_animations(false);
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        present(&app, None, true);
        let window = app
            .active_window()
            .unwrap()
            .downcast::<adw::ApplicationWindow>()
            .unwrap();
        let open = || {
            window.lookup_action("new-degree").unwrap().activate(None);
            let dialog = window.visible_dialog().unwrap();
            wait_for(|| {
                find_named(dialog.upcast_ref(), "plan-create")
                    .unwrap()
                    .is_sensitive()
            });
            dialog
        };
        let before = std::fs::read(store::user_path()).unwrap();
        let dialog = open();
        assert!(preview(&dialog).contains("Spring 2099 · 4 credits"));
        assert!(preview(&dialog).contains("Summer Session A 2099 · 4 credits"));
        assert!(preview(&dialog).contains("CS 3000"));
        find_named(dialog.upcast_ref(), "plan-cancel")
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        wait_for(|| window.visible_dialog().is_none());
        assert_eq!(std::fs::read(store::user_path()).unwrap(), before);

        let dialog = open();
        let get = |name| find_named(dialog.upcast_ref(), name).unwrap();
        let name = get("plan-name").downcast::<adw::EntryRow>().unwrap();
        let program = get("plan-program").downcast::<adw::EntryRow>().unwrap();
        let source = get("plan-source").downcast::<adw::ComboRow>().unwrap();
        let include = get("plan-schedules").downcast::<adw::SwitchRow>().unwrap();
        assert_eq!(name.text(), "New Plan 2");
        assert_eq!(program.text(), "CS");
        source.set_selected(1);
        assert_eq!(program.text(), "ART");
        program.set_text("  CUSTOM  ");
        source.set_selected(2);
        include.set_active(false);
        assert!(preview(&dialog).contains("starts empty"));
        source.set_selected(0);
        assert!(preview(&dialog).contains("Completed · 1 course · 1 credit"));
        assert!(!preview(&dialog).contains("CS 3000"));
        include.set_active(true);
        assert!(preview(&dialog).contains("CS 3000"));
        name.set_text("  new PLAN  ");
        get("plan-create")
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
        wait_for(|| window.visible_dialog().is_none());
        let saved = store::load_user(&dir);
        assert_eq!(saved.degree_plans.len(), 3);
        assert_eq!(saved.primary_degree_plan().unwrap().id, id);
        let copy = &saved.degree_plans[2];
        assert_eq!(copy.name, "new PLAN 2");
        assert_eq!(copy.program.as_deref(), Some("CUSTOM"));
        assert_eq!(copy.completed_credits(), 1.0);
        assert_eq!(copy.terms[0].courses[0].label, "CS 3000");
        assert_eq!(copy.terms[1].courses[0].label, "CS 3650");
        assert_eq!(
            std::fs::read(requirements_dir().join(format!("{}.json", copy.id))).unwrap(),
            serde_json::to_vec(&requirements).unwrap()
        );
        let title = find_named(window.upcast_ref(), "degree-plan-title")
            .unwrap()
            .downcast::<gtk::Label>()
            .unwrap();
        assert_eq!(title.text(), copy.name);
        window.close();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
