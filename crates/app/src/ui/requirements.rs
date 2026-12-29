//! Degree requirements setup. The dialog owns a draft until Save or a confirmed Turn Off.

use super::*;
use termorganize_core::program_catalog::ProgramCatalog;
use termorganize_core::program_setup::{self, ProgramChoices};

pub(super) fn estimate() -> CatalogEditions {
    let today = glib::DateTime::now_local().expect("local date");
    CatalogEditions::estimated(today.year(), today.month() as u32)
}

pub(super) fn summary(plan: &DegreePlan, saved: Option<&ProgramRequirements>) -> String {
    if let Some(r) = saved {
        let mut text = format!("{} · {}", r.year, r.program.title);
        if let Some(section) =
            program_setup::concentration(r, plan.concentration_id.as_deref(), None)
        {
            text.push_str(&format!(" · {}", section.concentration_name()));
        } else if !r.concentrations().is_empty() {
            text.push_str(" · Choose a concentration to include its requirements");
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
    let Some(plan) = state
        .data
        .degree_plans
        .iter()
        .find(|p| Some(p.id) == active_degree_id(&state))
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
                let mut data = state.data.clone();
                let plan = data
                    .degree_plans
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or("This plan no longer exists.")?;
                program_setup::configure(plan, rules, concentration);
                plan.updated_at = Some(now_secs().to_string());
                let dir = store::data_dir();
                let (saved, stamp) = store::save_merging(&dir, &data, &state.stamp)?;
                state.data = saved;
                state.stamp = stamp;
                super::publish_folder(&state);
                // A legacy per-plan file has no catalog selection in user.json. It
                // must not turn checks back on after a restart.
                if rules.is_none() {
                    let path = legacy_path(&dir, id);
                    if let Err(e) = std::fs::remove_file(path) {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            return Err(format!("Could not remove the old requirements file: {e}"));
                        }
                    }
                }
                restore(&mut state);
            }
            refresh(&shell);
            Ok(())
        },
    );
}

fn legacy_path(dir: &std::path::Path, id: Uuid) -> PathBuf {
    dir.join("requirements").join(format!("{id}.json"))
}

pub(super) fn restore(state: &mut State) {
    let dir = store::data_dir();
    let catalog = ProgramCatalog::new(&dir, now_secs());
    state.requirements.clear();
    for plan in &state.data.degree_plans {
        let rules = match (plan.catalog_year, plan.catalog_program_path.as_deref()) {
            (Some(year @ 1000..=9999), Some(path)) => {
                catalog.saved_requirements(CatalogYear::new(year), path)
            }
            (None, None) => std::fs::read(legacy_path(&dir, plan.id))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok()),
            _ => None,
        };
        if let Some(rules) = rules {
            state.requirements.insert(plan.id, rules);
        }
    }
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
}

fn picker(title: &str) -> (gtk::Box, gtk::DropDown) {
    let group = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let label = heading_label(title);
    let choices = gtk::DropDown::from_strings(&[]);
    choices.set_hexpand(true);
    label.set_mnemonic_widget(Some(&choices));
    choices.update_property(&[gtk::accessible::Property::Label(title)]);
    group.append(&label);
    group.append(&choices);
    (group, choices)
}

impl Setup {
    fn present(
        parent: &impl IsA<gtk::Widget>,
        plan: &DegreePlan,
        saved: Option<&ProgramRequirements>,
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
        program.set_expression(Some(gtk::PropertyExpression::new(
            gtk::StringObject::static_type(),
            None::<gtk::Expression>,
            "string",
        )));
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

        let previous = saved.map(|r| r.program.clone()).or_else(|| {
            plan.catalog_program_path
                .as_ref()
                .map(|path| CatalogProgram {
                    title: plan
                        .catalog_program_title
                        .clone()
                        .unwrap_or_else(|| path.clone()),
                    path: path.clone(),
                })
        });
        let fixed_year = plan
            .catalog_year
            .filter(|year| (1000..=9999).contains(year))
            .map(CatalogYear::new)
            .or_else(|| saved.map(|r| r.year));
        let selected_concentration = plan.concentration_id.clone().map(|id| {
            let name = saved
                .and_then(|r| program_setup::concentration(r, Some(&id), None))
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
            original: fixed_year.zip(previous.as_ref().map(|p| p.path.clone())),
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
                Err(message) => {
                    form.message.set_text(&message);
                    form.retry.set_visible(true);
                }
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
                if let Some(error) = error {
                    form.message.set_text(&error);
                    form.retry.set_visible(true);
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
            self.reset("Use an undergraduate or graduate catalog path for the selected year.");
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
                form.message.set_text(&format!(
                    "{} sections of requirements from {}.",
                    rules.sections.len(),
                    rules.year
                ));
                *form.rules.borrow_mut() = Some(rules);
                form.save.set_sensitive(true);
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
            Err(message) => self.message.set_text(&message),
        }
    }
}
