//! Degree requirements setup. The dialog owns a draft until Save or a confirmed Turn Off.

use super::*;
use termorganize_core::program_catalog::ProgramCatalog;
use termorganize_core::program_setup::{self, ProgramChoices};

pub(super) fn estimate() -> CatalogEditions {
    let today = glib::DateTime::now_local().expect("local date");
    CatalogEditions::estimated(today.year(), today.month() as u32)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Source {
    Catalog,
    /// A per-plan copy from an older release, which stamped every download
    /// with the same year.
    Legacy,
    /// An `.html` file, held only in memory.
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Loaded {
    pub(super) rules: ProgramRequirements,
    pub(super) source: Source,
}

fn has_selection(plan: &DegreePlan) -> bool {
    plan.catalog_year.is_some() || plan.catalog_program_path.is_some()
}

pub(super) fn summary(plan: &DegreePlan, saved: Option<&Loaded>) -> String {
    if let Some(Loaded { rules: r, source }) = saved {
        let mut text = format!("{} · {}", r.year, r.program.title);
        if let Some(section) =
            program_setup::concentration(r, plan.concentration_id.as_deref(), None)
        {
            text.push_str(&format!(" · {}", section.concentration_name()));
        } else if !r.concentrations().is_empty() {
            text.push_str(" · Choose a concentration to include its requirements");
        }
        if *source == Source::Legacy && plan.catalog_year.is_none() {
            text.push_str(
                " · Year not confirmed. Open Load requirements to choose your catalog year.",
            );
        } else if has_selection(plan) && *source != Source::Catalog {
            text.push_str(
                " · Year not confirmed. Open Load requirements to download the selected year.",
            );
        }
        text
    } else if plan.catalog_year.is_some() {
        "Requirements are missing on this device. Open Load requirements to download them.".into()
    } else {
        "Choose Load requirements to check this plan against a catalog year and program.".into()
    }
}

pub(super) fn open(shell: &Rc<RefCell<Shell>>) {
    let shell_ref = shell.borrow();
    let state = shell_ref.state.borrow();
    let active = active_degree_id(&state);
    let Some(plan) = state
        .data
        .degree_plans
        .iter()
        .find(|p| Some(p.id) == active)
    else {
        return;
    };
    let id = plan.id;
    let weak = Rc::downgrade(shell);
    let catalog = ProgramCatalog::new(&store::data_dir(), now_secs());
    Setup::present(
        &shell_ref.window,
        plan,
        state.requirements.get(&id),
        catalog,
        move |rules, concentration| {
            let shell = weak.upgrade().ok_or("The plan window has closed.")?;
            {
                let shell = shell.borrow();
                let mut state = shell.state.borrow_mut();
                let (saved, stamp) = save_selection(
                    &store::data_dir(),
                    &state.data,
                    &state.stamp,
                    id,
                    rules,
                    concentration,
                )?;
                state.data = saved;
                state.stamp = stamp;
                super::publish_folder(&state);
                // The user just saved or turned off this plan, so rules held
                // only in memory for it must not survive the rebuild.
                restore_from(&store::data_dir(), &mut state, Some(id));
            }
            refresh(&shell);
            Ok(())
        },
    );
}

fn save_selection(
    dir: &std::path::Path,
    data: &UserData,
    stamp: &store::FileStamp,
    id: Uuid,
    rules: Option<&ProgramRequirements>,
    concentration: Option<&str>,
) -> Result<(UserData, store::FileStamp), String> {
    let mut data = data.clone();
    let plan = data
        .degree_plans
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or("This plan no longer exists.")?;
    program_setup::configure(plan, rules, concentration);
    plan.updated_at = Some(now_secs().to_string());

    // Both Save and Turn Off supersede the per-plan copy. Otherwise a later
    // sync that clears the selection could bring the old checks back.
    let legacy = legacy_path(dir, id);
    let retired = legacy.with_extension(format!("{}.old", Uuid::new_v4()));
    let retiring = legacy.is_file();
    if retiring {
        std::fs::rename(&legacy, &retired)
            .map_err(|e| format!("Could not set aside the old requirements file: {e}"))?;
    }
    let result = store::save_merging(dir, &data, stamp);
    if retiring {
        if result.is_err() {
            std::fs::rename(&retired, &legacy)
                .map_err(|e| format!("Could not restore the old requirements file: {e}"))?;
        } else {
            let _ = std::fs::remove_file(retired);
        }
    }
    result
}

fn legacy_path(dir: &std::path::Path, id: Uuid) -> PathBuf {
    dir.join("requirements").join(format!("{id}.json"))
}

pub(super) fn restore(state: &mut State) {
    restore_from(&store::data_dir(), state, None);
}

fn restore_from(dir: &std::path::Path, state: &mut State, forgotten: Option<Uuid>) {
    state.requirements = restored_map(
        dir,
        &state.data.degree_plans,
        &state.requirements,
        forgotten,
    );
}

/// Rebuild the requirements map from disk. File rules exist only in memory, so
/// keep them for plans without a catalog selection. `forgotten` names a plan
/// the user just saved or turned off, which replaces its file rules.
fn restored_map(
    dir: &std::path::Path,
    plans: &[DegreePlan],
    in_memory: &HashMap<Uuid, Loaded>,
    forgotten: Option<Uuid>,
) -> HashMap<Uuid, Loaded> {
    let catalog = ProgramCatalog::new(dir, now_secs());
    plans
        .iter()
        .filter_map(|plan| {
            in_memory
                .get(&plan.id)
                .filter(|loaded| {
                    loaded.source == Source::File
                        && !has_selection(plan)
                        && Some(plan.id) != forgotten
                })
                .cloned()
                .or_else(|| saved_for(dir, &catalog, plan))
                .map(|loaded| (plan.id, loaded))
        })
        .collect()
}

fn saved_for(dir: &std::path::Path, catalog: &ProgramCatalog, plan: &DegreePlan) -> Option<Loaded> {
    let year = plan
        .catalog_year
        .filter(|year| (1000..=9999).contains(year))
        .map(CatalogYear::new);
    let path = plan.catalog_program_path.as_deref();
    if let Some(rules) = year
        .zip(path)
        .and_then(|(year, path)| catalog.saved_requirements(year, path))
    {
        return Some(Loaded {
            rules,
            source: Source::Catalog,
        });
    }
    // The older per-plan copy still opens when it names the plan's program.
    let bytes = std::fs::read(legacy_path(dir, plan.id)).ok()?;
    let rules: ProgramRequirements = serde_json::from_slice(&bytes).ok()?;
    if let Some(path) = path {
        let year = year.unwrap_or(rules.year);
        let wanted = program_setup::program_path(path, year)?;
        if program_setup::legacy_program_path(&rules.program.path)? != wanted {
            return None;
        }
    }
    Some(Loaded {
        rules,
        source: Source::Legacy,
    })
}

fn previous_program(plan: &DegreePlan, saved: Option<&Loaded>) -> Option<CatalogProgram> {
    if let Some(path) = &plan.catalog_program_path {
        return Some(CatalogProgram {
            title: plan
                .catalog_program_title
                .clone()
                .unwrap_or_else(|| path.clone()),
            path: path.clone(),
        });
    }
    // Older downloads kept the path as typed. An opened file has no catalog
    // identity and must leave the audit code free to suggest a program.
    let rules = &saved
        .filter(|loaded| loaded.source == Source::Legacy)?
        .rules;
    Some(CatalogProgram {
        title: rules.program.title.clone(),
        path: program_setup::legacy_program_path(&rules.program.path)?,
    })
}

type Apply = dyn Fn(Option<&ProgramRequirements>, Option<&str>) -> Result<(), String>;

struct Setup {
    dialog: glib::WeakRef<adw::Dialog>,
    catalog: ProgramCatalog,
    editions: RefCell<CatalogEditions>,
    years: RefCell<Vec<CatalogYear>>,
    programs: RefCell<Vec<CatalogProgram>>,
    selected_program: RefCell<Option<CatalogProgram>>,
    selected_concentration: RefCell<Option<(String, String)>>,
    rules: RefCell<Option<ProgramRequirements>>,
    audit_code: Option<String>,
    original: Option<(CatalogYear, String)>,
    has_substitutions: bool,
    request: Cell<u64>,
    updating: Cell<bool>,
    year: gtk::DropDown,
    program: gtk::DropDown,
    concentration: gtk::DropDown,
    concentration_box: gtk::Box,
    path_box: gtk::Box,
    path: gtk::Entry,
    message: gtk::Label,
    warning: gtk::Label,
    retry: gtk::Button,
    save: gtk::Button,
    apply: Box<Apply>,
    #[cfg(test)]
    announced: RefCell<Vec<String>>,
}

fn picker(title: &str) -> (gtk::Box, gtk::DropDown) {
    let group = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let label = heading_label(title);
    let choices = gtk::DropDown::from_strings(&[]);
    choices.set_hexpand(true);
    // Search needs this expression. Setting it resets both factories, so it
    // must come before them.
    choices.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
    // GTK's default item never wraps or ellipsizes, so a long program title
    // would set the minimum width of the whole dialog.
    choices.set_factory(Some(&title_factory(None)));
    choices.set_list_factory(Some(&title_factory(Some(&choices))));
    label.set_mnemonic_widget(Some(&choices));
    choices.update_property(&[gtk::accessible::Property::Label(title)]);
    group.append(&label);
    group.append(&choices);
    (group, choices)
}

fn item_text(item: &gtk::ListItem) -> String {
    item.item()
        .and_then(|object| object.downcast::<gtk::StringObject>().ok())
        .map(|string| string.string().to_string())
        .unwrap_or_default()
}

/// The closed button ellipsizes its title. In the popup, wrap the title and
/// mark the committed selection even when keyboard focus moves to another row.
fn title_factory(popup: Option<&gtk::DropDown>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let in_list = popup.is_some();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        row.append(&label);
        if in_list {
            label.set_wrap(true);
            label.set_max_width_chars(60);
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            check.set_accessible_role(gtk::AccessibleRole::Presentation);
            row.append(&check);
        } else {
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let Some(label) = item
            .child()
            .and_then(|row| row.first_child())
            .and_downcast::<gtk::Label>()
        {
            let text = item_text(item);
            label.set_text(&text);
            label.set_tooltip_text(Some(&text));
        }
    });

    let Some(choices) = popup else {
        return factory;
    };
    // Search can reorder and recycle rows. Compare the bound object itself,
    // and keep each notification handler only for the lifetime of its binding.
    let handlers = Rc::new(RefCell::new(HashMap::new()));
    factory.connect_bind(glib::clone!(
        #[weak]
        choices,
        #[strong]
        handlers,
        move |_, object| {
            let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(check) = item.child().and_then(|row| row.last_child()) else {
                return;
            };
            let Some(value) = item.item() else {
                return;
            };
            let update = move |dropdown: &gtk::DropDown| {
                check.set_visible(dropdown.selected_item().as_ref() == Some(&value));
            };
            update(&choices);
            let handler = choices.connect_selected_item_notify(update);
            handlers.borrow_mut().insert(object.clone(), handler);
        }
    ));
    factory.connect_unbind(glib::clone!(
        #[weak]
        choices,
        move |_, object| {
            if let Some(handler) = handlers.borrow_mut().remove(object) {
                choices.disconnect(handler);
            }
        }
    ));
    factory
}

impl Setup {
    fn present(
        parent: &impl IsA<gtk::Widget>,
        plan: &DegreePlan,
        saved: Option<&Loaded>,
        catalog: ProgramCatalog,
        apply: impl Fn(Option<&ProgramRequirements>, Option<&str>) -> Result<(), String> + 'static,
    ) -> Rc<Self> {
        let dialog = adw::Dialog::builder()
            .title("Degree Requirements")
            .content_width(520)
            .content_height(550)
            .build();
        let header = adw::HeaderBar::new();
        header.set_show_end_title_buttons(false);
        header.set_show_start_title_buttons(false);
        let cancel = gtk::Button::with_label("Cancel");
        let save = gtk::Button::with_label("Save");
        save.set_sensitive(false);
        save.add_css_class("suggested-action");
        header.pack_start(&cancel);
        header.pack_end(&save);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 16);
        content.set_margin_top(16);
        content.set_margin_bottom(20);
        content.set_margin_start(20);
        content.set_margin_end(20);
        let (years, year) = picker("Catalog year");
        year.set_sensitive(false);
        years.append(&dim_label(
            "Use the year you started your program. Your degree audit lists it.",
        ));
        content.append(&years);
        let (programs, program) = picker("Program");
        program.set_sensitive(false);
        program.set_enable_search(true);
        program.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
        content.append(&programs);
        let path_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let path = gtk::Entry::builder()
            .placeholder_text("Catalog path for this year")
            .hexpand(true)
            .build();
        path.update_property(&[gtk::accessible::Property::Label("Catalog path")]);
        let load = gtk::Button::with_label("Load path");
        path_box.append(&path);
        path_box.append(&load);
        path_box.set_visible(false);
        content.append(&path_box);
        let (concentration_box, concentration) = picker("Concentration");
        concentration_box.set_visible(false);
        content.append(&concentration_box);
        let message = dim_label("Loading catalog years...");
        message.set_accessible_role(gtk::AccessibleRole::Status);
        content.append(&message);
        let retry = gtk::Button::with_label("Try again");
        retry.set_halign(gtk::Align::Start);
        retry.set_visible(false);
        content.append(&retry);
        let warning =
            dim_label("Your substitutions and petitions will be kept, but may no longer apply.");
        warning.set_visible(false);
        content.append(&warning);
        let disable = gtk::Button::with_label("Turn off requirement checks...");
        disable.set_visible(saved.is_some() || plan.catalog_year.is_some());
        disable.add_css_class("destructive-action");
        disable.set_halign(gtk::Align::Start);
        content.append(&disable);
        content.append(&dim_label(
            "Unofficial planning aid. Not affiliated with Northeastern University or Sandbox.",
        ));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&content)
                .build(),
        ));
        dialog.set_child(Some(&view));

        let previous = previous_program(plan, saved);
        // The initial year comes from the plan's own catalog selection, then
        // from completed credits. A legacy file's year was never chosen, so
        // it must not preselect the dropdown; it only anchors the warning
        // about substitutions below.
        let fixed_year = plan
            .catalog_year
            .filter(|year| (1000..=9999).contains(year))
            .map(CatalogYear::new);
        let original_year = fixed_year.or_else(|| saved.map(|loaded| loaded.rules.year));
        let selected_concentration = plan.concentration_id.clone().map(|id| {
            let name = saved
                .and_then(|loaded| program_setup::concentration(&loaded.rules, Some(&id), None))
                .map(|s| s.concentration_name())
                .unwrap_or_default();
            (id, name)
        });
        let form = Rc::new(Self {
            dialog: dialog.downgrade(),
            catalog,
            editions: RefCell::new(estimate()),
            years: RefCell::new(vec![]),
            programs: RefCell::new(vec![]),
            original: original_year.zip(previous.as_ref().map(|p| p.path.clone())),
            has_substitutions: !plan.substitutions.is_empty(),
            selected_program: RefCell::new(previous),
            selected_concentration: RefCell::new(selected_concentration),
            rules: RefCell::new(None),
            audit_code: plan.program.clone(),
            request: Cell::new(0),
            updating: Cell::new(false),
            year,
            program,
            concentration,
            concentration_box,
            path_box,
            path,
            message,
            warning,
            retry,
            save,
            apply: Box::new(apply),
            #[cfg(test)]
            announced: RefCell::default(),
        });

        cancel.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            move |_| {
                dialog.close();
            }
        ));
        form.year.connect_selected_notify(glib::clone!(
            #[weak]
            form,
            move |_| {
                if !form.updating.get() {
                    form.load_programs();
                }
            }
        ));
        form.program.connect_selected_notify(glib::clone!(
            #[weak]
            form,
            move |_| {
                if !form.updating.get() {
                    form.choose_program();
                }
            }
        ));
        form.path.connect_changed(glib::clone!(
            #[weak]
            form,
            move |_| {
                if form.path_box.is_visible() {
                    form.reset("Load the path to preview its requirements.");
                }
            }
        ));
        load.connect_clicked(glib::clone!(
            #[weak]
            form,
            move |_| form.load_path()
        ));
        form.path.connect_activate(glib::clone!(
            #[weak]
            form,
            move |_| form.load_path()
        ));
        form.concentration.connect_selected_notify(glib::clone!(
            #[weak]
            form,
            move |row| {
                if !form.updating.get() {
                    let rules = form.rules.borrow();
                    *form.selected_concentration.borrow_mut() = rules.as_ref().and_then(|r| {
                        let index = row.selected().checked_sub(1)? as usize;
                        r.concentrations()
                            .get(index)
                            .map(|s| (s.id.clone(), s.concentration_name()))
                    });
                }
            }
        ));
        form.retry.connect_clicked(glib::clone!(
            #[weak]
            form,
            move |_| {
                if form.path_box.is_visible() && !form.path.text().is_empty() {
                    form.load_path();
                } else if form.program.selected() > 0 && !form.path_box.is_visible() {
                    form.choose_program();
                } else {
                    form.load_programs();
                }
            }
        ));
        form.save.connect_clicked(glib::clone!(
            #[weak]
            form,
            move |_| form.commit(false)
        ));
        disable.connect_clicked(glib::clone!(#[weak] form, move |button| {
            let alert = adw::AlertDialog::new(Some("Turn off requirement checks?"),
                Some("This plan will no longer be checked against the catalog. Your substitutions and petitions will be kept."));
            alert.add_responses(&[("cancel", "Cancel"), ("off", "Turn Off")]);
            alert.set_response_appearance("off", adw::ResponseAppearance::Destructive);
            alert.set_default_response(Some("cancel"));
            alert.set_close_response("cancel");
            alert.connect_response(Some("off"), move |_, _| form.commit(true));
            alert.present(Some(button));
        }));
        // Keep the form alive only for the lifetime of this dialog.
        let keep = form.clone();
        dialog.connect_closed(move |_| keep.request.set(keep.request.get() + 1));
        dialog.present(Some(parent));
        let credits = plan.completed_credits();
        let initial = form.editions.borrow().clone();
        form.fetch(
            move |repo| Ok(repo.editions(initial)),
            move |form, editions| {
                let selected =
                    fixed_year.unwrap_or_else(|| program_setup::suggested_year(credits, &editions));
                let mut years = editions.all();
                if !years.contains(&selected) {
                    years.push(selected);
                    years.sort_unstable_by(|a, b| b.cmp(a));
                }
                let labels = gtk::StringList::new(&[]);
                for y in &years {
                    labels.append(&if *y == editions.current && !editions.is_estimated {
                        format!("{y} (current)")
                    } else {
                        y.label()
                    });
                }
                form.updating.set(true);
                form.year.set_model(Some(&labels));
                form.year
                    .set_selected(years.iter().position(|y| *y == selected).unwrap() as u32);
                form.year.set_sensitive(true);
                form.updating.set(false);
                *form.editions.borrow_mut() = editions;
                *form.years.borrow_mut() = years;
                form.load_programs();
            },
        );
        form
    }

    fn year(&self) -> CatalogYear {
        self.years.borrow()[self.year.selected() as usize]
    }

    fn reset(&self, message: &str) {
        self.request.set(self.request.get() + 1);
        self.rules.borrow_mut().take();
        self.save.set_sensitive(false);
        self.warning.set_visible(false);
        self.concentration_box.set_visible(false);
        self.retry.set_visible(false);
        self.message.set_text(message);
    }

    /// Show a result or error and announce it with any newly available action,
    /// since focus stays on a dropdown or the path entry. Announce from the
    /// label: GTK can crash announcing from a window without an accessibility bus.
    fn say(&self, text: &str, action: &str, priority: gtk::AccessibleAnnouncementPriority) {
        self.message.set_text(text);
        let spoken = format!("{text} {action}");
        self.message.announce(spoken.trim_end(), priority);
        #[cfg(test)]
        self.announced.borrow_mut().push(spoken);
    }

    fn fail(&self, text: &str) {
        self.retry.set_visible(true);
        self.say(
            text,
            "Try again is available.",
            gtk::AccessibleAnnouncementPriority::High,
        );
    }

    /// Reject a late index or page after another year or program was chosen.
    fn fetch<T: Send + 'static>(
        self: &Rc<Self>,
        load: impl FnOnce(ProgramCatalog) -> Result<T, String> + Send + 'static,
        ready: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        let request = self.request.get();
        let weak = Rc::downgrade(self);
        let catalog = self.catalog.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || load(catalog))
                .await
                .unwrap_or_else(|_| Err("Could not read the catalog.".into()));
            let Some(form) = weak.upgrade().filter(|f| f.request.get() == request) else {
                return;
            };
            match result {
                Ok(value) => ready(&form, value),
                Err(message) => form.fail(&message),
            }
        });
    }

    fn load_programs(self: &Rc<Self>) {
        self.reset("Loading programs...");
        self.program.set_sensitive(false);
        self.path_box.set_visible(false);
        let year = self.year();
        let editions = self.editions.borrow().clone();
        let previous = self.selected_program.borrow().clone();
        let code = self.audit_code.clone();
        self.fetch(
            move |repo| {
                let result = repo.programs(&editions, year);
                let error = result.as_ref().err().cloned();
                let mut programs = result.unwrap_or_default();
                if let Some(p) = &previous {
                    if let Some(path) = program_setup::program_path(&p.path, year) {
                        if repo.saved_requirements(year, &path).is_some()
                            && !programs.iter().any(|other| other.path == path)
                        {
                            programs.push(p.clone());
                        }
                    }
                }
                Ok((
                    ProgramChoices::new(programs, code.as_deref(), previous.as_ref()),
                    error,
                ))
            },
            |form, (choices, error)| {
                let labels = gtk::StringList::new(&["Choose a program"]);
                for (i, p) in choices.programs.iter().enumerate() {
                    let group = if i < choices.suggested {
                        "Suggested"
                    } else {
                        match p.level() {
                            ProgramLevel::Graduate => "Graduate",
                            ProgramLevel::Undergraduate => "Undergraduate",
                            ProgramLevel::Other => "Other",
                        }
                    };
                    labels.append(&format!("{} · {group}", p.title));
                }
                labels.append("Enter a catalog path...");
                *form.programs.borrow_mut() = choices.programs;
                form.updating.set(true);
                form.program.set_model(Some(&labels));
                form.program
                    .set_selected(choices.selected.map_or(0, |i| i as u32 + 1));
                form.program.set_sensitive(true);
                form.updating.set(false);
                form.choose_program();
                if let Some(error) = error.filter(|_| choices.selected.is_none()) {
                    form.fail(&error);
                }
            },
        );
    }

    fn choose_program(self: &Rc<Self>) {
        self.reset("Search by program name, degree or campus.");
        let selection = self.program.selected() as usize;
        let manual = selection > self.programs.borrow().len();
        self.path_box.set_visible(manual);
        if manual {
            self.message
                .set_text("Enter a catalog path beginning with undergraduate/ or graduate/.");
        } else if selection > 0 {
            let program = self.programs.borrow()[selection - 1].clone();
            self.load_rules(program);
        }
    }

    fn load_path(self: &Rc<Self>) {
        let Some(path) = program_setup::program_path(&self.path.text(), self.year()) else {
            self.reset("");
            self.say(
                "Use an undergraduate or graduate catalog path for the selected year.",
                "",
                gtk::AccessibleAnnouncementPriority::High,
            );
            return;
        };
        let program = self
            .programs
            .borrow()
            .iter()
            .find(|p| p.path == path)
            .cloned()
            .unwrap_or_else(|| CatalogProgram {
                title: path.clone(),
                path,
            });
        self.load_rules(program);
    }

    fn load_rules(self: &Rc<Self>, program: CatalogProgram) {
        self.reset("Loading requirements...");
        let year = self.year();
        let editions = self.editions.borrow().clone();
        *self.selected_program.borrow_mut() = Some(program.clone());
        self.warning.set_visible(
            self.has_substitutions
                && self
                    .original
                    .as_ref()
                    .is_some_and(|(y, path)| *y != year || *path != program.path),
        );
        self.fetch(
            move |repo| repo.requirements(&editions, year, &program),
            |form, rules| {
                let labels = gtk::StringList::new(&["Decide later"]);
                let concentrations = rules.concentrations();
                let previous = form.selected_concentration.borrow().clone();
                let selected = previous.as_ref().and_then(|(id, name)| {
                    program_setup::concentration(&rules, Some(id), Some(name))
                });
                let mut position = 0;
                for (i, section) in concentrations.iter().enumerate() {
                    labels.append(&section.concentration_name());
                    if Some(*section) == selected {
                        position = i as u32 + 1;
                    }
                }
                *form.selected_concentration.borrow_mut() =
                    selected.map(|s| (s.id.clone(), s.concentration_name()));
                form.updating.set(true);
                form.concentration.set_model(Some(&labels));
                form.concentration.set_selected(position);
                form.concentration_box
                    .set_visible(!concentrations.is_empty());
                form.updating.set(false);
                let text = format!(
                    "{} sections of requirements from {}.",
                    rules.sections.len(),
                    rules.year
                );
                *form.rules.borrow_mut() = Some(rules);
                form.save.set_sensitive(true);
                form.say(
                    &text,
                    "Save is available.",
                    gtk::AccessibleAnnouncementPriority::Medium,
                );
            },
        );
    }

    fn commit(&self, disable: bool) {
        let rules = self.rules.borrow();
        if rules.is_none() && !disable {
            return;
        }
        let chosen = self.selected_concentration.borrow();
        let result = (self.apply)(
            if disable { None } else { rules.as_ref() },
            chosen.as_ref().map(|(id, _)| id.as_str()),
        );
        match result {
            Ok(()) => {
                if let Some(dialog) = self.dialog.upgrade() {
                    dialog.close();
                }
            }
            Err(message) => self.say(&message, "", gtk::AccessibleAnnouncementPriority::High),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    const PAGE: &str = r#"<h2>Concentration in Systems</h2><table class="sc_courselist">
        <tr><td class="codecol"><a class="bubblelink code">CS 3000</a></td>
        <td>Example</td><td class="hourscol">4</td></tr></table>"#;

    #[test]
    fn legacy_rules_survive_a_failed_save_and_stay_off_after_confirmation() {
        let dir = std::env::temp_dir().join(format!("legacy-{}", Uuid::new_v4()));
        let mut data = UserData::default();
        let id = data.add_degree_plan(DegreePlan::default());
        let repo = ProgramCatalog::new(&dir, now_secs());
        let path = legacy_path(&dir, id);
        let program = CatalogProgram {
            title: "Imported program".into(),
            path: "undergraduate/example/".into(),
        };
        let rules =
            program_parser::requirements_from_html(PAGE, CatalogYear::new(2024), program).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_vec(&rules).unwrap()).unwrap();
        store::save_user(&dir, &data).unwrap();
        let (data, stamp) = store::load_stamped(&dir);
        assert_eq!(
            saved_for(&dir, &repo, &data.degree_plans[0]),
            Some(legacy(rules.clone()))
        );

        let user = dir.join("user.json");
        let original = fs::read(&user).unwrap();
        fs::write(&user, b"{").unwrap();
        assert!(save_selection(&dir, &data, &stamp, id, None, None).is_err());
        assert_eq!(
            saved_for(&dir, &repo, &data.degree_plans[0]),
            Some(legacy(rules))
        );
        fs::write(&user, original).unwrap();
        save_selection(&dir, &data, &stamp, id, None, None).unwrap();
        assert!(saved_for(&dir, &repo, &store::load_user(&dir).degree_plans[0]).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_catalog_rules_retires_the_old_audit_before_a_synced_turn_off() {
        let dir = std::env::temp_dir().join(format!("replace-{}", Uuid::new_v4()));
        let mut data = UserData::default();
        let id = data.add_degree_plan(DegreePlan::default());
        store::save_user(&dir, &data).unwrap();
        let (data, stamp) = store::load_stamped(&dir);
        let path = legacy_path(&dir, id);
        let old = file_rules(2026, "Imported program", "/undergraduate/example/");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();

        let repo = ProgramCatalog::new(&dir, now_secs()).with_fetcher(|url| {
            Ok(url
                .ends_with("/undergraduate/example/")
                .then(|| PAGE.into()))
        });
        let rules = repo
            .requirements(
                &CatalogEditions::estimated(2026, 3),
                CatalogYear::new(2024),
                &CatalogProgram {
                    title: "Example, BS".into(),
                    path: "undergraduate/example/".into(),
                },
            )
            .unwrap();

        let user = dir.join("user.json");
        let original = fs::read(&user).unwrap();
        fs::write(&user, b"{").unwrap();
        assert!(save_selection(&dir, &data, &stamp, id, Some(&rules), None).is_err());
        assert_eq!(
            saved_for(&dir, &repo, &data.degree_plans[0]),
            Some(legacy(old))
        );
        fs::write(&user, original).unwrap();

        save_selection(&dir, &data, &stamp, id, Some(&rules), None).unwrap();
        assert!(!path.exists());
        let mut saved = store::load_user(&dir);
        let plan = &mut saved.degree_plans[0];
        assert_eq!(
            saved_for(&dir, &repo, plan).unwrap().source,
            Source::Catalog
        );
        // Another device clears the selection without running save_selection here.
        program_setup::configure(plan, None, None);
        assert!(saved_for(&dir, &repo, plan).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    fn wait_for(condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for the dialog"
            );
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn find_button(widget: &gtk::Widget, text: &str) -> Option<gtk::Button> {
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            if button.label().as_deref() == Some(text) {
                return Some(button.clone());
            }
        }
        let mut child = widget.first_child();
        while let Some(item) = child {
            if let Some(button) = find_button(&item, text) {
                return Some(button);
            }
            child = item.next_sibling();
        }
        None
    }

    fn checkmarks(widget: &gtk::Widget) -> Vec<gtk::Image> {
        let mut marks = Vec::new();
        if let Some(image) = widget.downcast_ref::<gtk::Image>() {
            if image.icon_name().as_deref() == Some("object-select-symbolic") {
                marks.push(image.clone());
            }
        }
        let mut child = widget.first_child();
        while let Some(item) = child {
            marks.extend(checkmarks(&item));
            child = item.next_sibling();
        }
        marks
    }

    fn check_popup(choices: &gtk::DropDown, change_to: Option<u32>) {
        wait_for(|| choices.is_mapped());
        choices.emit_activate();
        wait_for(|| {
            checkmarks(choices.upcast_ref())
                .iter()
                .any(|m| m.is_mapped())
        });
        let marks = checkmarks(choices.upcast_ref());
        assert_eq!(marks.len(), choices.model().unwrap().n_items() as usize);
        let check_selection = || {
            let selected = choices
                .selected_item()
                .and_downcast::<gtk::StringObject>()
                .unwrap();
            let mut checked = Vec::new();
            for mark in &marks {
                assert_eq!(mark.accessible_role(), gtk::AccessibleRole::Presentation);
                if mark.get_visible() {
                    let label = mark.prev_sibling().and_downcast::<gtk::Label>().unwrap();
                    checked.push(label.text());
                }
            }
            assert_eq!(checked, [selected.string()]);
        };
        check_selection();
        if let Some(index) = change_to {
            // The same bound rows must update while the popup is open.
            choices.set_selected(index);
            check_selection();
        }
        let popup = marks[0]
            .ancestor(gtk::Popover::static_type())
            .and_downcast::<gtk::Popover>()
            .unwrap();
        popup.popdown();
        wait_for(|| !popup.is_mapped());
    }

    fn file_rules(year: i32, title: &str, path: &str) -> ProgramRequirements {
        program_parser::requirements_from_html(
            PAGE,
            CatalogYear::new(year),
            CatalogProgram {
                title: title.into(),
                path: path.into(),
            },
        )
        .unwrap()
    }

    fn legacy(rules: ProgramRequirements) -> Loaded {
        Loaded {
            rules,
            source: Source::Legacy,
        }
    }

    fn archived_audit() -> ProgramRequirements {
        file_rules(
            2026,
            "Imported program",
            "archive/2023-2024/undergraduate/example/",
        )
    }

    #[test]
    fn archived_audit_preselects_its_program_over_an_audit_code_suggestion() {
        let plan = DegreePlan {
            program: Some("OTHER-MS".into()),
            ..Default::default()
        };
        let previous = previous_program(&plan, Some(&legacy(archived_audit())));
        let example = CatalogProgram {
            title: "Example, BS".into(),
            path: "undergraduate/example/".into(),
        };
        let other = CatalogProgram {
            title: "Other, MS".into(),
            path: "graduate/other/".into(),
        };
        let choices = ProgramChoices::new(
            vec![example.clone(), other],
            plan.program.as_deref(),
            previous.as_ref(),
        );
        assert_eq!(choices.suggested, 1);
        assert_eq!(choices.programs[choices.selected.unwrap()], example);
    }

    #[test]
    fn audit_saved_from_a_fragment_link_keeps_its_program() {
        for path in [
            "undergraduate/example/#programrequirementstext",
            "archive/2023-2024/undergraduate/example/#programrequirementstext",
        ] {
            let old = file_rules(2026, "Imported program", path);
            let previous = previous_program(&DegreePlan::default(), Some(&legacy(old))).unwrap();
            assert_eq!(previous.path, "undergraduate/example/");
        }
    }

    #[test]
    fn archived_audit_matches_only_the_same_program_in_another_year() {
        let dir = std::env::temp_dir().join(format!("archived-{}", Uuid::new_v4()));
        let mut plan = DegreePlan {
            catalog_year: Some(2024),
            catalog_program_path: Some("undergraduate/example/".into()),
            ..Default::default()
        };
        let old = archived_audit();
        let path = legacy_path(&dir, plan.id);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec(&old).unwrap()).unwrap();
        let repo = ProgramCatalog::new(&dir, now_secs());
        let found = saved_for(&dir, &repo, &plan);
        plan.catalog_program_path = Some("undergraduate/other/".into());
        assert_eq!(saved_for(&dir, &repo, &plan), None);
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(found, Some(legacy(old)));
    }

    #[test]
    fn plan_program_matches_by_title_after_a_move_even_with_other_rules_loaded() {
        let plan = DegreePlan {
            catalog_year: Some(2024),
            catalog_program_path: Some("undergraduate/example/".into()),
            catalog_program_title: Some("Example, BS".into()),
            ..Default::default()
        };
        let moved = CatalogProgram {
            title: "Example, BS (Boston)".into(),
            path: "undergraduate/new/".into(),
        };
        for loaded in [
            legacy(file_rules(
                2026,
                "Imported program",
                "/undergraduate/example/",
            )),
            Loaded {
                rules: file_rules(2024, "File", "/tmp/audit.html"),
                source: Source::File,
            },
        ] {
            let previous = previous_program(&plan, Some(&loaded)).unwrap();
            assert_eq!(previous.path, "undergraduate/example/");
            let choices = ProgramChoices::new(vec![moved.clone()], None, Some(&previous));
            assert_eq!(choices.selected, Some(0));
        }
    }

    #[test]
    fn restore_keeps_in_memory_file_rules_only_for_unselected_plans() {
        let dir = std::env::temp_dir().join(format!("restore-{}", Uuid::new_v4()));
        let mut data = UserData::default();
        let keep = data.add_degree_plan(DegreePlan::default());
        let forgotten = data.add_degree_plan(DegreePlan::default());
        let selected = data.add_degree_plan(DegreePlan {
            catalog_year: Some(2024),
            catalog_program_path: Some("undergraduate/example/".into()),
            ..Default::default()
        });
        let rules = file_rules(2024, "File", "/tmp/audit.html");
        let file = Loaded {
            rules: rules.clone(),
            source: Source::File,
        };
        let turned_off_elsewhere = data.add_degree_plan(DegreePlan::default());
        let mut in_memory = HashMap::new();
        for id in [keep, forgotten, selected, Uuid::new_v4()] {
            in_memory.insert(id, file.clone());
        }
        in_memory.insert(
            turned_off_elsewhere,
            Loaded {
                rules: rules.clone(),
                source: Source::Catalog,
            },
        );
        // An opened file also wins over an older per-plan copy on disk.
        let path = legacy_path(&dir, keep);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = file_rules(2026, "Old", "undergraduate/example/");
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();

        let map = restored_map(&dir, &data.degree_plans, &in_memory, Some(forgotten));
        assert_eq!(map, HashMap::from([(keep, file)]));
        // Without the opened file, the older copy loads as before.
        let map = restored_map(&dir, &data.degree_plans, &HashMap::new(), None);
        assert_eq!(map, HashMap::from([(keep, legacy(old))]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn synced_plan_reuses_the_legacy_file_with_an_unconfirmed_year_label() {
        let dir = std::env::temp_dir().join(format!("synced-{}", Uuid::new_v4()));
        let mut data = UserData::default();
        let id = data.add_degree_plan(DegreePlan {
            catalog_year: Some(2024),
            catalog_program_path: Some("undergraduate/example/".into()),
            catalog_program_title: Some("Example, BS".into()),
            ..Default::default()
        });
        let plan = data.degree_plans.iter().find(|p| p.id == id).unwrap();
        // The old per-plan copy, stamped with the year the previous release
        // hardcoded for every download.
        let old = file_rules(2026, "Imported program", "/undergraduate/example/");
        let path = legacy_path(&dir, id);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let repo = ProgramCatalog::new(&dir, now_secs());

        // The cache has no copy, so the older file opens instead of the audit
        // vanishing, and its year is labeled as not confirmed.
        assert_eq!(saved_for(&dir, &repo, plan), Some(legacy(old.clone())));
        let text = summary(plan, Some(&legacy(old.clone())));
        assert!(
            text.contains(
                "Year not confirmed. Open Load requirements to download the selected year."
            ),
            "{text}"
        );
        let mut unselected = plan.clone();
        program_setup::configure(&mut unselected, None, None);
        let found = saved_for(&dir, &repo, &unselected).unwrap();
        let text = summary(&unselected, Some(&found));
        assert!(
            text.contains(
                "Year not confirmed. Open Load requirements to choose your catalog year."
            ),
            "{text}"
        );
        // The old stamp proves nothing even when it equals the selected year.
        let mut same_year = plan.clone();
        same_year.catalog_year = Some(2026);
        let found = saved_for(&dir, &repo, &same_year).unwrap();
        assert!(summary(&same_year, Some(&found)).contains("Year not confirmed"));
        // A plan carrying only one of the two fields also keeps its audit.
        same_year.catalog_program_path = None;
        assert!(saved_for(&dir, &repo, &same_year).is_some());

        // A legacy file for a different program is not this plan's audit.
        let other = file_rules(2026, "Other, MS", "graduate/other/");
        fs::write(&path, serde_json::to_vec(&other).unwrap()).unwrap();
        assert_eq!(saved_for(&dir, &repo, plan), None);

        // A link saved with a fragment, archive prefix or http scheme still
        // names the same program.
        for saved in [
            "undergraduate/example/#programrequirementstext",
            "archive/2023-2024/undergraduate/example/#programrequirementstext",
            "http://catalog.northeastern.edu/undergraduate/example/",
            "http://catalog.northeastern.edu/archive/2023-2024/undergraduate/example/#programrequirementstext",
        ] {
            let linked = file_rules(2026, "Imported program", saved);
            fs::write(&path, serde_json::to_vec(&linked).unwrap()).unwrap();
            assert_eq!(saved_for(&dir, &repo, plan), Some(legacy(linked)), "{saved}");
        }

        // Once the cached copy for the selected year exists it wins and its
        // year matches the plan, so no label is needed.
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let repo = ProgramCatalog::new(&dir, now_secs()).with_fetcher(|url| {
            match url.strip_prefix(CatalogEditions::SITE).unwrap() {
                "archive/2024-2025/undergraduate/example/" => Ok(Some(PAGE.to_string())),
                _ => Err("No fixture for this page".into()),
            }
        });
        let editions = CatalogEditions::estimated(2026, 3);
        let program = CatalogProgram {
            title: "Example, BS (Boston)".into(),
            path: "undergraduate/example/".into(),
        };
        let fetched = repo
            .requirements(&editions, CatalogYear::new(2024), &program)
            .unwrap();
        assert_eq!(fetched.year, CatalogYear::new(2024));
        let cached = saved_for(&dir, &repo, plan).unwrap();
        assert_eq!(cached.rules.year, CatalogYear::new(2024));
        assert_eq!(cached.source, Source::Catalog);
        assert!(!summary(plan, Some(&cached)).contains("Year not confirmed"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "requires GTK and Xvfb"]
    fn catalog_dialog_saves_only_the_previewed_program() {
        adw::init().unwrap();
        let window = adw::Window::builder()
            .default_width(800)
            .default_height(700)
            .build();
        window.present();
        let dir = std::env::temp_dir().join(format!("setup-{}", Uuid::new_v4()));
        let mut data = UserData::default();
        let other = data.add_degree_plan(DegreePlan::default());
        let id = data.add_degree_plan(DegreePlan {
            program: Some("EX-BS".into()),
            ..Default::default()
        });
        store::save_user(&dir, &data).unwrap();

        static FAILED_ONCE: AtomicBool = AtomicBool::new(false);
        let repo = ProgramCatalog::new(&dir, now_secs()).with_fetcher(|url| {
            let html = match url.strip_prefix(CatalogEditions::SITE).unwrap() {
                "archive/" => "Academic Catalog 2025-26 /archive/2024-2025/".to_string(),
                "azindex/" | "archive/2024-2025/azindex/" => {
                    r#"<a href="/undergraduate/example/">Example, BS (Boston)</a>
                    <a href="/graduate/other/">Other, MS</a>"#
                        .to_string()
                }
                "undergraduate/example/" if !FAILED_ONCE.swap(true, Ordering::SeqCst) => {
                    return Err("Try later".into())
                }
                "undergraduate/example/" => PAGE.to_string(),
                "archive/2024-2025/undergraduate/example/" => {
                    PAGE.replace("Concentration in Systems", "Systems Concentration")
                }
                "graduate/other/" => PAGE.replace("Concentration in Systems", "Other"),
                _ => return Err("No minimums for fixture".into()),
            };
            Ok(Some(html))
        });
        let open = |file: Option<Loaded>| {
            let (data, stamp) = store::load_stamped(&dir);
            let plan = data
                .degree_plans
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .clone();
            let saved = file.or_else(|| saved_for(&dir, &repo, &plan));
            let dir = dir.clone();
            Setup::present(
                &window,
                &plan,
                saved.as_ref(),
                repo.clone(),
                move |rules, concentration| {
                    save_selection(&dir, &data, &stamp, id, rules, concentration).map(|_| ())
                },
            )
        };
        let before = fs::read(dir.join("user.json")).unwrap();
        // An HTML file must not block the unique EX-BS suggestion.
        let form = open(Some(Loaded {
            rules: file_rules(2024, "File", "/tmp/audit.html"),
            source: Source::File,
        }));
        wait_for(|| form.retry.is_visible());
        assert_eq!(form.program.selected(), 1);
        assert_eq!(form.programs.borrow()[0].path, "undergraduate/example/");
        assert_eq!(form.message.text(), "Try later");
        assert_eq!(
            *form.announced.borrow(),
            ["Try later Try again is available."]
        );
        assert!(!form.save.is_sensitive());
        form.retry.emit_clicked();
        wait_for(|| form.save.is_sensitive());
        assert!(form
            .announced
            .borrow()
            .last()
            .unwrap()
            .ends_with("Save is available."));
        assert_eq!(form.program.selected(), 1);
        assert!(form.program.enables_search());
        assert_eq!(
            form.program.search_match_mode(),
            gtk::StringFilterMatchMode::Substring
        );
        check_popup(&form.year, None);
        check_popup(&form.program, None);
        check_popup(&form.concentration, Some(1));
        assert_eq!(form.concentration.selected(), 1);
        let dialog = window.visible_dialog().unwrap();
        find_button(dialog.upcast_ref(), "Cancel")
            .unwrap()
            .emit_clicked();
        wait_for(|| window.visible_dialog().is_none());
        assert_eq!(fs::read(dir.join("user.json")).unwrap(), before);

        let form = open(None);
        wait_for(|| form.save.is_sensitive());
        form.program.set_selected(3);
        form.path.set_text("https://example.com/");
        form.path.emit_activate();
        assert!(form
            .announced
            .borrow()
            .last()
            .unwrap()
            .starts_with("Use an undergraduate"));
        form.path
            .set_text("archive/2024-2025/undergraduate/example/");
        form.path.emit_activate();
        assert!(!form.save.is_sensitive());
        form.program.set_selected(1);
        wait_for(|| form.save.is_sensitive());
        form.concentration.set_selected(1);
        // Both requests are queued on this thread. The year change must
        // invalidate the first completion even if that page is already cached.
        form.program.set_selected(2);
        form.program.set_selected(1);
        form.year.set_selected(1);
        assert!(!form.save.is_sensitive());
        wait_for(|| form.save.is_sensitive());
        assert_eq!(form.year(), CatalogYear::new(2024));
        assert_eq!(form.concentration.selected(), 1);
        form.save.emit_clicked();
        wait_for(|| window.visible_dialog().is_none());
        let saved = store::load_user(&dir);
        let plan = saved.degree_plans.iter().find(|p| p.id == id).unwrap();
        assert_eq!(plan.catalog_year, Some(2024));
        assert_eq!(plan.catalog_program_title.as_deref(), Some("Example, BS"));
        assert_eq!(
            plan.concentration_id.as_deref(),
            Some("systems-concentration")
        );
        assert!(saved
            .degree_plans
            .iter()
            .find(|p| p.id == other)
            .unwrap()
            .catalog_year
            .is_none());
        let rules = saved_for(&dir, &repo, plan).unwrap();
        assert_eq!(rules.rules.year, CatalogYear::new(2024));
        assert!(summary(plan, Some(&rules)).contains("Systems"));

        let form = open(None);
        wait_for(|| form.save.is_sensitive());
        assert_eq!(form.year.selected(), 1);
        assert_eq!(form.concentration.selected(), 1);
        let dialog = window.visible_dialog().unwrap();
        find_button(dialog.upcast_ref(), "Turn off requirement checks...")
            .unwrap()
            .emit_clicked();
        wait_for(|| {
            window
                .visible_dialog()
                .is_some_and(|d| d.is::<adw::AlertDialog>())
        });
        let alert = window.visible_dialog().unwrap();
        find_button(alert.upcast_ref(), "Turn Off")
            .unwrap()
            .emit_clicked();
        wait_for(|| window.visible_dialog().is_none());
        let saved = store::load_user(&dir);
        let plan = saved.degree_plans.iter().find(|p| p.id == id).unwrap();
        assert!(plan.catalog_year.is_none());
        assert!(saved_for(&dir, &repo, plan).is_none());
        window.close();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "requires GTK and Xvfb"]
    fn catalog_dialog_suggests_credit_year_and_caps_long_titles() {
        adw::init().unwrap();
        let window = adw::Window::builder()
            .default_width(800)
            .default_height(700)
            .build();
        window.present();
        let dir = std::env::temp_dir().join(format!("legacy-dialog-{}", Uuid::new_v4()));
        let mut data = UserData::default();
        let id = data.add_degree_plan(DegreePlan {
            completed: vec![DegreePlanCourse::other("CS 1", "Example", 96.0)],
            substitutions: vec![RequirementSubstitution {
                id: Uuid::new_v4(),
                rule_id: "example".into(),
                rule_title: "Example".into(),
                change: SubstitutionChange::Waive,
                note: String::new(),
                approved_on: None,
                created_at: None,
            }],
            ..Default::default()
        });
        let legacy = archived_audit();
        let path = legacy_path(&dir, id);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        store::save_user(&dir, &data).unwrap();

        const LONG_TITLE: &str = "Interdisciplinary Studies in Media, Music and Communication with a Title That Keeps Going Well Past The Design Width, BA (Boston)";
        let repo = ProgramCatalog::new(&dir, now_secs()).with_fetcher(|url| {
            let html = match url.strip_prefix(CatalogEditions::SITE).unwrap() {
                "archive/" => concat!(
                    "Academic Catalog 2025-26 ",
                    "/archive/2024-2025/ /archive/2023-2024/ /archive/2022-2023/"
                )
                .to_string(),
                "azindex/"
                | "archive/2024-2025/azindex/"
                | "archive/2023-2024/azindex/"
                | "archive/2022-2023/azindex/" => format!(
                    r#"<a href="/undergraduate/example/">Example, BS (Boston)</a>
                    <a href="/graduate/other/">Other, MS</a>
                    <a href="/undergraduate/long/">{LONG_TITLE}</a>"#
                ),
                "archive/2022-2023/undergraduate/example/" => PAGE.to_string(),
                "archive/2022-2023/undergraduate/long/" => PAGE.to_string(),
                _ => return Err("No minimums for fixture".into()),
            };
            Ok(Some(html))
        });
        let (data, _stamp) = store::load_stamped(&dir);
        let plan = data
            .degree_plans
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .clone();
        let saved = saved_for(&dir, &repo, &plan);
        assert_eq!(
            saved.as_ref().map(|r| r.rules.year),
            Some(CatalogYear::new(2026))
        );
        let form = Setup::present(
            &window,
            &plan,
            saved.as_ref(),
            repo.clone(),
            |_, _| -> Result<(), String> { Ok(()) },
        );
        // The 96 completed credits determine the year. The archive path
        // identifies the program even though the old file was stamped 2026.
        wait_for(|| !form.years.borrow().is_empty());
        assert_eq!(form.year(), CatalogYear::new(2022));
        assert_eq!(form.message.accessible_role(), gtk::AccessibleRole::Status);
        wait_for(|| form.save.is_sensitive());
        assert_eq!(form.program.selected(), 1);
        assert_eq!(form.programs.borrow()[0].path, "undergraduate/example/");
        assert!(form.warning.is_visible());

        // A title far longer than the dialog design must not widen it.
        let index = form
            .programs
            .borrow()
            .iter()
            .position(|p| p.path == "undergraduate/long/")
            .unwrap();
        form.program.set_selected(index as u32 + 1);
        wait_for(|| form.save.is_sensitive());
        assert_eq!(
            form.selected_program
                .borrow()
                .as_ref()
                .map(|p| p.path.as_str()),
            Some("undergraduate/long/")
        );
        let dialog = window.visible_dialog().unwrap();
        let content = dialog.child().unwrap();
        let (min, _, _, _) = content.measure(gtk::Orientation::Horizontal, -1);
        // The main window can be 360 wide.
        assert!(min <= 360, "dialog minimum width is {min}");
        find_button(dialog.upcast_ref(), "Cancel")
            .unwrap()
            .emit_clicked();
        wait_for(|| window.visible_dialog().is_none());
        window.close();
        fs::remove_dir_all(dir).unwrap();
    }
}
