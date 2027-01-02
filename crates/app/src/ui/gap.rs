//! Term menu, course windows, prerequisite trees, semester drag-and-drop,
//! petition questions, and the rest of the preferences survey.

use super::*;
use termorganize_core::archive;
use termorganize_core::catalog;
use termorganize_core::course_info::{self, CourseInfoRepository};
use termorganize_core::editing;
use termorganize_core::offering::{OfferingHistory, OfferingRepository, OfferingSource};
use termorganize_core::outline::{
    GroupKind, ItemKind, PathContent, RequisiteItem, RequisiteLayout, RequisitePart,
};
use termorganize_core::petition::{self, CourseNumberChoice};
use termorganize_core::reorder;
use termorganize_core::suggestions;

struct LocalTerms {
    terms: Vec<Term>,
}

impl OfferingSource for LocalTerms {
    fn terms(&self) -> Result<Vec<Term>, String> {
        Ok(self.terms.clone())
    }
    fn offered_courses(
        &self,
        _term: &str,
        _courses: &[CourseKey],
    ) -> Result<HashSet<CourseKey>, String> {
        Err("offline".into())
    }
}

pub fn install_css() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(
        ".req-chip { padding: 2px 4px; }
         .req-grey { opacity: 0.5; }
         .req-branch { margin-left: 12px; padding: 4px; }
         .semester-card { padding: 12px; }
         .day-toggle { min-width: 2.75em; padding: 6px 8px; }",
    );
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

pub fn term_label(term: &Term) -> String {
    let name = term.name();
    if name.is_empty() {
        term.code.clone()
    } else if name.contains(&term.code) {
        name
    } else {
        format!("{name} · {}", term.code)
    }
}

pub fn known_terms(current: &CatalogIndex) -> Vec<(String, String)> {
    let mut map = std::collections::BTreeMap::new();
    let mut add = |term: &Term| {
        map.entry(term.code.clone())
            .or_insert_with(|| term_label(term));
    };
    add(&current.catalog.term);
    for path in archive::bundled_catalog_paths() {
        if let Ok(catalog) = archive::read(&path) {
            add(&catalog.term);
        }
    }
    for catalog in catalog::cached_catalogs() {
        add(&catalog.term);
    }
    let mut terms: Vec<_> = map.into_iter().collect();
    terms.sort_by(|a, b| b.0.cmp(&a.0));
    terms
}

pub fn install_term_menu(shell: &Rc<RefCell<Shell>>, smoke: bool) {
    let current = shell
        .borrow()
        .state
        .borrow()
        .index
        .catalog
        .term
        .code
        .clone();
    let terms = known_terms(&shell.borrow().state.borrow().index);
    apply_term_model(shell, &terms, &current);
    let menu = shell.borrow().term_menu.clone();
    menu.connect_selected_notify({
        let shell = shell.clone();
        move |menu| {
            if shell.borrow().guard.get() {
                return;
            }
            let index = menu.selected() as usize;
            let code = shell.borrow().state.borrow().term_codes.get(index).cloned();
            if let Some(code) = code {
                switch_term(&shell, &code);
            }
        }
    });
    if !smoke {
        refresh_remote_terms(shell);
    }
}

fn apply_term_model(shell: &Rc<RefCell<Shell>>, terms: &[(String, String)], selected: &str) {
    shell.borrow().guard.set(true);
    shell.borrow().state.borrow_mut().term_codes =
        terms.iter().map(|(code, _)| code.clone()).collect();
    shell.borrow().state.borrow_mut().term_labels =
        terms.iter().map(|(_, label)| label.clone()).collect();
    let labels: Vec<&str> = terms.iter().map(|(_, label)| label.as_str()).collect();
    let model = gtk::StringList::new(&labels);
    let menu = shell.borrow().term_menu.clone();
    menu.set_model(Some(&model));
    let index = terms
        .iter()
        .position(|(code, _)| code == selected)
        .unwrap_or(0) as u32;
    if !terms.is_empty() {
        menu.set_selected(index);
    }
    shell.borrow().guard.set(false);
}

fn refresh_remote_terms(shell: &Rc<RefCell<Shell>>) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(BannerClient::default().fetch_terms(120));
    });
    let shell = shell.clone();
    glib::timeout_add_local(Duration::from_millis(300), move || match rx.try_recv() {
        Ok(Ok(remote)) => {
            let current = shell
                .borrow()
                .state
                .borrow()
                .index
                .catalog
                .term
                .code
                .clone();
            let mut terms = known_terms(&shell.borrow().state.borrow().index);
            for term in remote {
                if !terms.iter().any(|(code, _)| code == &term.code) {
                    terms.push((term.code.clone(), term_label(&term)));
                }
            }
            terms.sort_by(|a, b| b.0.cmp(&a.0));
            apply_term_model(&shell, &terms, &current);
            glib::ControlFlow::Break
        }
        Ok(Err(_)) => glib::ControlFlow::Break,
        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
    });
}

pub fn index_for_code(code: &str) -> Option<CatalogIndex> {
    let mut catalog = catalog::load_cached(code).or_else(|| {
        let path = archive::bundled_catalog_path_for(code)?;
        archive::read(&path)
            .ok()
            .filter(|catalog| catalog.term.code == code)
    })?;
    catalog.recompute_postreqs();
    Some(CatalogIndex::build(catalog))
}

fn switch_term(shell: &Rc<RefCell<Shell>>, code: &str) {
    if shell.borrow().state.borrow().index.catalog.term.code == code {
        return;
    }
    if let Some(index) = index_for_code(code) {
        install_index(shell, index);
        return;
    }
    toast(
        shell,
        &format!("Downloading term {code} from Banner. This can take a minute."),
    );
    let code = code.to_string();
    let (knowledge, subjects, campuses, attributes, description) = {
        let shell_ref = shell.borrow();
        let state = shell_ref.state.borrow();
        let knowledge = state
            .index
            .catalog
            .courses
            .iter()
            .map(|course| (course.key(), course.clone()))
            .collect::<HashMap<_, _>>();
        let description = state
            .term_codes
            .iter()
            .position(|item| item == &code)
            .and_then(|index| state.term_labels.get(index))
            .map(|label| {
                label
                    .trim_end_matches(&format!(" · {code}"))
                    .trim()
                    .to_string()
            })
            .unwrap_or_default();
        (
            knowledge,
            state.index.catalog.subjects.clone(),
            state.index.catalog.campuses.clone(),
            state.index.catalog.attributes.clone(),
            description,
        )
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let client = BannerClient::default();
        let result = (|| {
            let sections = client.fetch_all_sections(&code)?;
            let subjects = client.fetch_subjects(&code).ok().or(Some(subjects));
            let campuses = client.fetch_campuses(&code).ok().or(Some(campuses));
            let attributes = client.fetch_attributes(&code).ok().or(Some(attributes));
            let existing = catalog::load_cached(&code);
            let term = Term {
                code: code.clone(),
                banner_description: description,
            };
            let now = now_secs();
            let merged = catalog::merge(
                existing.as_ref(),
                &sections,
                term,
                subjects,
                campuses,
                attributes,
                &knowledge,
                now,
            );
            catalog::save_cached(&merged)?;
            Ok::<_, String>(merged.term.code)
        })();
        let _ = tx.send(result);
    });
    let shell = shell.clone();
    glib::timeout_add_local(Duration::from_millis(400), move || match rx.try_recv() {
        Ok(Ok(code)) => {
            if let Some(index) = index_for_code(&code) {
                toast(&shell, &format!("Loaded {}", index.catalog.term.name()));
                install_index(&shell, index);
            }
            glib::ControlFlow::Break
        }
        Ok(Err(error)) => {
            toast(&shell, &format!("Could not download that term ({error})."));
            let current = shell
                .borrow()
                .state
                .borrow()
                .index
                .catalog
                .term
                .code
                .clone();
            let terms = known_terms(&shell.borrow().state.borrow().index);
            apply_term_model(&shell, &terms, &current);
            glib::ControlFlow::Break
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
    });
}

pub(super) fn install_index(shell: &Rc<RefCell<Shell>>, index: CatalogIndex) {
    let code = index.catalog.term.code.clone();
    {
        let shell_ref = shell.borrow();
        let mut state = shell_ref.state.borrow_mut();
        state.data.preferences.selected_term_code = Some(code.clone());
        planlogic::clamp_saved_credits(&mut state.data, &code, &index.catalog.courses);
        state.index = Arc::new(index);
        state.plan = current_plan_id(&state);
        state.generated.clear();
        state.course = None;
        state.offering = OfferingHistory::empty();
        state.course_notes.clear();
        // An open course window keeps its term, so its lookup still has a page to fill.
        let windows = shell_ref.windows.borrow();
        shell_ref.lookups.borrow_mut().reset(|term, key| {
            let name = course_window_name(term, key);
            windows
                .iter()
                .any(|w| w.widget_name().as_str() == name && w.is_visible())
        });
        // A read-only window can still browse other terms.
        if state.load_error.is_none() {
            persist(&mut state);
        }
    }
    let terms = known_terms(&shell.borrow().state.borrow().index);
    apply_term_model(shell, &terms, &code);
    refresh(shell);
}

fn course_index(active: &Arc<CatalogIndex>, term: &str) -> Option<Arc<CatalogIndex>> {
    if active.catalog.term.code == term {
        Some(active.clone())
    } else {
        index_for_code(term).map(Arc::new)
    }
}

fn window_index(shell: &Rc<RefCell<Shell>>, term: &str) -> Option<Arc<CatalogIndex>> {
    let index = course_index(&shell.borrow().state.borrow().index, term);
    if index.is_none() {
        toast(shell, &format!("Download term {term} to open this course."));
    }
    index
}

pub(super) fn load_live_course(shell: &Rc<RefCell<Shell>>, term: &str, key: &CourseKey) {
    if let Some(index) = window_index(shell, term) {
        request_course(shell, &index, key, true);
    }
}

pub(super) fn request_course(
    shell: &Rc<RefCell<Shell>>,
    index: &CatalogIndex,
    key: &CourseKey,
    live: bool,
) {
    let term = &index.catalog.term.code;
    let token = format!("{term}|{key}");
    let mut catalog = {
        let shell_ref = shell.borrow();
        if shell_ref.course_loading.borrow().contains(&token) {
            if live {
                toast(
                    shell,
                    "A Banner request for this course is already in progress.",
                );
            }
            return;
        }
        if !live {
            if shell_ref.details_attempted.borrow().contains(&token) {
                return;
            }
            let Some(course) = index.course(key) else {
                return;
            };
            let needs_details = index.sections_for(key).iter().any(|section| {
                !course.details_loaded
                    || section.instructors.is_none()
                    || section.restrictions.is_none()
                    || (course.special_topics && section.description.is_none())
            });
            if !needs_details {
                return;
            }
            shell_ref
                .details_attempted
                .borrow_mut()
                .insert(token.clone());
        }
        shell_ref.course_loading.borrow_mut().insert(token.clone());
        index.catalog.clone()
    };
    let term = term.to_owned();
    if live {
        toast(shell, "Asking Banner for current sections…");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let key = key.clone();
    let worker_key = key.clone();
    std::thread::spawn(move || {
        let client = BannerClient::default();
        let result = if live {
            client.refresh_course(&mut catalog, &worker_key, now_secs())
        } else {
            client
                .load_course_details(&mut catalog, &worker_key)
                .map(|()| true)
        };
        let _ = tx.send(result.map(|changed| changed.then_some(catalog)));
    });
    let shell = shell.clone();
    glib::timeout_add_local(Duration::from_millis(200), move || {
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("Section request stopped".into())
            }
        };
        shell.borrow().course_loading.borrow_mut().remove(&token);
        match result {
            Ok(Some(update)) => {
                if let Some(saved) = install_course_refresh(&shell, &term, &key, update) {
                    if live {
                        shell
                            .borrow()
                            .details_attempted
                            .borrow_mut()
                            .insert(token.clone());
                    }
                    match saved {
                        Err(error) => toast(
                            &shell,
                            &format!("Updated Banner data for this session. Could not save the catalog ({error})."),
                        ),
                        Ok(()) if live => toast(&shell, "Updated sections from Banner"),
                        Ok(()) => {}
                    }
                } else {
                    toast(&shell, &format!("Could not update sections for term {term}. Reopen the course to retry."));
                }
            }
            Ok(None) => toast(&shell, "Banner returned no sections. Showing cached data."),
            Err(error) => toast(
                &shell,
                &format!("Could not load Banner data ({error}). Showing cached data."),
            ),
        }
        glib::ControlFlow::Break
    });
}

/// A term can change while Banner is working. Merge into the latest index
/// for this window, leaving the selected term and its schedules alone.
fn install_course_refresh(
    shell: &Rc<RefCell<Shell>>,
    term: &str,
    key: &CourseKey,
    update: TermCatalog,
) -> Option<Result<(), String>> {
    let index = {
        let shell_ref = shell.borrow();
        let state = shell_ref.state.borrow();
        course_index(&state.index, term)?.with_course_refresh(key, update)?
    };
    let course = index.course(key)?;
    let saved = catalog::save_cached(&index.catalog);
    replace_course_window(shell, term, key, || {
        listed_course_page(shell, &index, course, false)
    });
    if shell.borrow().state.borrow().index.catalog.term.code == term {
        {
            let shell_ref = shell.borrow();
            let mut state = shell_ref.state.borrow_mut();
            state.index = Arc::new(index);
            state.generated.clear();
            state.picked = 0;
        }
        refresh(shell);
    }
    Some(saved)
}

pub fn open_course_window(shell: &Rc<RefCell<Shell>>, key: &CourseKey) {
    let index = shell.borrow().state.borrow().index.clone();
    open_course_in(shell, &index, key);
}

fn open_course_in(shell: &Rc<RefCell<Shell>>, index: &CatalogIndex, key: &CourseKey) {
    let term = index.catalog.term.code.clone();
    remember_recent(shell, &term, key);
    {
        let shell_ref = shell.borrow();
        let token = format!("{term}|{key}");
        if !shell_ref.course_loading.borrow().contains(&token) {
            shell_ref.details_attempted.borrow_mut().remove(&token);
        }
        // Opening the course again retries a lookup that failed.
        shell_ref.lookups.borrow_mut().forget_failed(&term, key);
    }
    let clamp = course_window_frame(&course_page(shell, index, key, false));
    let title = index
        .course(key)
        .map(|course| format!("{} · {}", course.code(), course.title))
        .or_else(|| {
            let shell_ref = shell.borrow();
            let state = shell_ref.state.borrow();
            state
                .course_notes
                .get(key)
                .filter(|_| state.index.catalog.term.code == term)
                .map(|info| format!("{} · {}", info.key, info.title))
        })
        .unwrap_or_else(|| key.to_string());
    let window = adw::Window::builder()
        .title(format!("{title} · {term}"))
        .default_width(760)
        .default_height(680)
        .content(&clamp)
        .build();
    let name = course_window_name(&term, key);
    window.set_widget_name(&name);
    window.connect_close_request({
        let shell = shell.clone();
        let key = key.clone();
        move |closing| {
            let shell_ref = shell.borrow();
            let other_open = shell_ref
                .windows
                .borrow()
                .iter()
                .any(|w| w != closing && w.widget_name().as_str() == name && w.is_visible());
            if !other_open {
                shell_ref.lookups.borrow_mut().leave(&term, &key);
            }
            glib::Propagation::Proceed
        }
    });
    if let Some(app) = shell.borrow().window.application() {
        window.set_application(Some(&app));
    }
    window.present();
    shell.borrow().windows.borrow_mut().push(window);
}

type LookupResult = Result<Option<course_page::MissingCoursePage>, String>;

/// A lookup waiting for the worker. `reply` carries the answer back to the main loop.
pub(crate) struct LookupJob {
    ticket: course_page::Ticket,
    subjects: Vec<Subject>,
    reply: std::sync::mpsc::Sender<LookupResult>,
}

/// One worker, one course at a time, a short gap between courses and between requests.
pub(crate) fn spawn_lookup_queue() -> course_page::LookupQueue<LookupJob> {
    let client = BannerClient::default();
    course_page::LookupQueue::spawn(
        1,
        |job: &LookupJob| job.ticket.wanted(),
        move |job| {
            let wanted = || job.ticket.wanted();
            let control = banner::LookupControl::paced(true, &wanted);
            let result = client.fetch_course_page(
                job.ticket.key(),
                job.ticket.term(),
                &banner::SubjectLookup::new(&job.subjects),
                now_secs(),
                &control,
            );
            let _ = job.reply.send(result);
            std::thread::sleep(BannerClient::RESTRICTION_GAP);
        },
    )
}

fn page_root() -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    root.set_margin_top(18);
    root.set_margin_start(18);
    root.set_margin_end(18);
    root.set_margin_bottom(8);
    root
}

fn page_title(text: &str) -> gtk::Label {
    let heading = gtk::Label::new(Some(text));
    heading.add_css_class("title-1");
    heading.set_xalign(0.0);
    heading.set_wrap(true);
    heading
}

fn page_frame(root: &gtk::Box, preview: bool) -> gtk::Widget {
    let header = gtk::ScrolledWindow::builder()
        .child(root)
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .height_request(if preview { 200 } else { 160 })
        .propagate_natural_height(false)
        .build();
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.set_vexpand(true);
    page.append(&header);
    page.upcast()
}

fn catalog_link_button(key: &CourseKey, term_code: &str) -> gtk::Button {
    let url = BannerClient::catalog_page_url(term_code, key);
    let button = gtk::Button::with_label("View on Northeastern website");
    button.connect_clicked(move |_| {
        let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
    });
    button
}

pub fn missing_course_page(
    shell: &Rc<RefCell<Shell>>,
    index: &CatalogIndex,
    key: &CourseKey,
    preview: bool,
) -> gtk::Widget {
    let term_code = index.catalog.term.code.clone();
    let term_name = index.catalog.term.name();
    let known = shell
        .borrow()
        .lookups
        .borrow()
        .state(&term_code, key)
        .cloned();
    match known {
        Some(course_page::PageState::Found(page)) => {
            return render_missing_course(shell, index, key, &page.info, Some(&page), preview);
        }
        Some(course_page::PageState::Failed(message)) => {
            let (heading, body) = course_page::failed_copy(key, &term_name, &message);
            let root = page_root();
            root.append(&page_title(&heading));
            root.append(&dim_label(&body));
            let retry = gtk::Button::with_label("Try again");
            retry.set_halign(gtk::Align::Start);
            retry.connect_clicked({
                let shell = shell.clone();
                let key = key.clone();
                let term_code = term_code.clone();
                move |_| {
                    let Some(index) = window_index(&shell, &term_code) else {
                        return;
                    };
                    shell
                        .borrow()
                        .lookups
                        .borrow_mut()
                        .forget_failed(&term_code, &key);
                    replace_course_window(&shell, &term_code, &key, || {
                        course_page(&shell, &index, &key, false)
                    });
                }
            });
            root.append(&retry);
            return page_frame(&root, preview);
        }
        Some(course_page::PageState::NotListed) => {
            let (heading, body) = course_page::not_listed_copy(key, &term_name);
            let root = page_root();
            root.append(&page_title(&heading));
            root.append(&dim_label(&body));
            let link = catalog_link_button(key, &term_code);
            link.set_halign(gtk::Align::Start);
            root.append(&link);
            return page_frame(&root, preview);
        }
        Some(course_page::PageState::Loading) => return loading_page(key, preview),
        None => {}
    }
    let active = shell.borrow().state.borrow().index.catalog.term.code == term_code;
    if active {
        if let Some(info) = shell.borrow().state.borrow().course_notes.get(key).cloned() {
            return render_missing_course(shell, index, key, &info, None, preview);
        }
    }
    if let Some(info) = find_local_course(&term_code, key) {
        if active {
            shell
                .borrow()
                .state
                .borrow_mut()
                .course_notes
                .insert(key.clone(), info.clone());
        }
        return render_missing_course(shell, index, key, &info, None, preview);
    }
    start_banner_lookup(shell, index, key);
    loading_page(key, preview)
}

fn loading_page(key: &CourseKey, preview: bool) -> gtk::Widget {
    let root = page_root();
    root.append(&page_title(&key.to_string()));
    let spinner = gtk::Spinner::new();
    spinner.set_spinning(true);
    let status_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    status_box.append(&spinner);
    status_box.append(&dim_label("Checking Banner's catalog…"));
    root.append(&status_box);
    page_frame(&root, preview)
}

fn find_local_course(current_code: &str, key: &CourseKey) -> Option<CourseInfo> {
    for code in archive::bundled_term_codes() {
        if code == current_code {
            continue;
        }
        if let Some(index) = index_for_code(&code) {
            if let Some(course) = index.course(key) {
                return Some(CourseInfo {
                    key: course.key(),
                    title: course.title.clone(),
                    description: if course.description.trim().is_empty() {
                        None
                    } else {
                        Some(course.description.clone())
                    },
                    min_credits: Some(course.min_credits),
                    max_credits: Some(course.max_credits),
                    prerequisites: course.prereqs.clone(),
                    corequisites: course.coreqs.clone(),
                    equivalents: vec![],
                    source_term: code.to_string(),
                    // Whether the course was retired is not known from an older term's list.
                    is_retired: None,
                    fetched_at: index.catalog.generated_at,
                });
            }
        }
    }
    None
}

/// Only a pending reply should keep the loading timer running.
fn poll_lookup(rx: &std::sync::mpsc::Receiver<LookupResult>) -> Option<LookupResult> {
    use std::sync::mpsc::TryRecvError;

    match rx.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err(course_page::LOOKUP_LOST_MESSAGE.into())),
    }
}

fn start_banner_lookup(shell: &Rc<RefCell<Shell>>, index: &CatalogIndex, key: &CourseKey) {
    let term = &index.catalog.term.code;
    let Some(ticket) = shell.borrow().lookups.borrow_mut().begin(term, key) else {
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    shell.borrow().lookup_queue.push(LookupJob {
        ticket: ticket.clone(),
        subjects: index.catalog.subjects.clone(),
        reply: tx,
    });

    let shell = shell.clone();
    glib::timeout_add_local(Duration::from_millis(200), move || {
        let Some(result) = poll_lookup(&rx) else {
            return glib::ControlFlow::Continue;
        };
        let key = ticket.key().clone();
        let (applied, was_found) = {
            let shell_ref = shell.borrow();
            let active = shell_ref.state.borrow().index.catalog.term.code == ticket.term();
            let name = course_window_name(ticket.term(), &key);
            let window_open = shell_ref
                .windows
                .borrow()
                .iter()
                .any(|w| w.widget_name().as_str() == name && w.is_visible());
            let found = match &result {
                Ok(Some(page)) => Some(page.info.clone()),
                _ => None,
            };
            let was_found = active && found.is_some();
            let applied =
                shell_ref
                    .lookups
                    .borrow_mut()
                    .finish(&ticket, ticket.term(), window_open, result);
            if active && applied == course_page::Applied::Stored {
                if let Some(info) = found {
                    shell_ref
                        .state
                        .borrow_mut()
                        .course_notes
                        .insert(key.clone(), info);
                }
            }
            (applied, was_found)
        };
        if applied == course_page::Applied::Stored {
            if let Some(index) = window_index(&shell, ticket.term()) {
                replace_course_window(&shell, ticket.term(), &key, || {
                    course_page(&shell, &index, &key, false)
                });
            }
            if was_found {
                refresh(&shell);
            }
        }
        glib::ControlFlow::Break
    });
}

fn extra_section<T>(
    root: &gtk::Box,
    title: &str,
    section: &course_page::Section<T>,
    lines: impl FnOnce(&T) -> Vec<String>,
) {
    match section {
        course_page::Section::Loaded(value) => {
            let lines = lines(value);
            if lines.is_empty() {
                return;
            }
            root.append(&heading_label(title));
            root.append(&selectable(&lines.join("\n")));
        }
        course_page::Section::Failed(message) => {
            root.append(&heading_label(title));
            root.append(&dim_label(&format!(
                "Couldn't load this section ({message})"
            )));
        }
    }
}

fn render_missing_course(
    shell: &Rc<RefCell<Shell>>,
    index: &CatalogIndex,
    key: &CourseKey,
    info: &CourseInfo,
    extras: Option<&course_page::MissingCoursePage>,
    preview: bool,
) -> gtk::Widget {
    let root = page_root();

    let bar = wrapping_box();
    let term_code = index.catalog.term.code.as_str();
    let term_name = index.catalog.term.name();
    bar.append(&save_course_button(shell, term_code, key));
    bar.append(&catalog_link_button(key, term_code));
    root.append(&bar);

    root.append(&page_title(&format!("{}  {}", key, info.title)));

    let availability = info.availability_label(term_code, &term_name);
    let subtitle = if let Some(credits) = info.credits_label() {
        format!("{credits} · {availability}")
    } else {
        availability
    };
    root.append(&dim_label(&subtitle));

    if let Some(desc) = &info.description {
        if !desc.is_empty() {
            let body = gtk::Label::new(Some(desc));
            body.set_wrap(true);
            body.set_xalign(0.0);
            body.set_selectable(true);
            root.append(&body);
        }
    }
    if let Some(message) = extras.and_then(|page| page.description.error()) {
        root.append(&dim_label(&format!("Description unavailable ({message})")));
    }

    if let Some(prereq) = &info.prerequisites {
        root.append(&heading_label("Prerequisites"));
        root.append(&requisite_block(shell, index, prereq, "Prerequisites"));
    }
    if let Some(coreq) = &info.corequisites {
        root.append(&heading_label("Corequisites"));
        root.append(&requisite_block(shell, index, coreq, "Corequisites"));
    }

    if let Some(page) = extras {
        extra_section(&root, "Mutually exclusive with", &page.exclusions, |keys| {
            keys.iter().map(|k| k.to_string()).collect()
        });
        if let Some(attributes) = &page.attributes {
            extra_section(&root, "Attributes", attributes, |items| items.clone());
        }
        if let Some(restrictions) = &page.restrictions {
            extra_section(&root, "Restrictions", restrictions, |items| {
                items.iter().map(course_page::restriction_line).collect()
            });
        }
        if let Some(fees) = &page.fees {
            extra_section(&root, "Fees", fees, |items| {
                items.iter().map(course_page::fee_line).collect()
            });
        }
    }

    let dependents: Vec<CourseKey> = index
        .courses
        .iter()
        .filter(|c| {
            c.prereqs
                .as_ref()
                .is_some_and(|r| r.referenced_courses().contains(key))
        })
        .map(|c| c.key())
        .collect();
    if !dependents.is_empty() {
        root.append(&heading_label("Leads to"));
        root.append(&selectable(
            &dependents
                .iter()
                .map(|k| k.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        ));
    }

    root.append(&heading_label("0 sections"));
    root.append(&dim_label("No sections in this term."));

    page_frame(&root, preview)
}

pub fn open_professor_window(shell: &Rc<RefCell<Shell>>, name: &str) {
    shell.borrow().state.borrow_mut().professor = Some(name.to_string());
    let page = professor_page(shell);
    shell.borrow().state.borrow_mut().professor = None;
    let window = adw::Window::builder()
        .title(name)
        .default_width(720)
        .default_height(640)
        .content(&page)
        .build();
    if let Some(app) = shell.borrow().window.application() {
        window.set_application(Some(&app));
    }
    window.present();
    shell.borrow().windows.borrow_mut().push(window);
}

pub fn attach_course_drag(widget: &impl IsA<gtk::Widget>, key: &CourseKey) {
    let source = gtk::DragSource::new();
    source.set_actions(gtk::gdk::DragAction::COPY);
    let payload = format!("key:{}", key);
    source.connect_prepare(move |_, _, _| {
        Some(gtk::gdk::ContentProvider::for_value(&payload.to_value()))
    });
    widget.add_controller(source);
}

/// Drag payload is the row's widget name, so a recycled list row can change course.
pub fn attach_named_course_drag(widget: &impl IsA<gtk::Widget>) {
    let source = gtk::DragSource::new();
    source.set_actions(gtk::gdk::DragAction::COPY);
    source.connect_prepare(|source, _, _| {
        let widget = source.widget()?;
        let key = CourseKey::parse(&widget.widget_name())?;
        let payload = format!("key:{key}");
        Some(gtk::gdk::ContentProvider::for_value(&payload.to_value()))
    });
    widget.add_controller(source);
}

pub fn requisite_block(
    shell: &Rc<RefCell<Shell>>,
    index: &CatalogIndex,
    requisite: &Requisite,
    title: &str,
) -> gtk::Widget {
    let (completed, equivalences) = {
        let shell_ref = shell.borrow();
        let state = shell_ref.state.borrow();
        let plan = state.data.primary_degree_plan();
        let completed: HashSet<CourseKey> = plan
            .map(|plan| plan.completed_keys().into_iter().collect())
            .unwrap_or_default();
        let equivalences = CourseEquivalences::from_cross_listed(index).merging(
            &CourseEquivalences::from_declarations(
                plan.map(|plan| plan.course_equivalences.as_slice())
                    .unwrap_or(&[]),
            ),
        );
        (completed, equivalences)
    };
    let Some(layout) = RequisiteLayout::build(
        requisite,
        |key| index.course(key).is_some(),
        |key| {
            if completed.contains(key) {
                return (true, None);
            }
            match equivalences.satisfier(key, &completed) {
                Some(via) if via != key => (true, Some(via.clone())),
                Some(_) => (true, None),
                None => (false, None),
            }
        },
    ) else {
        return dim_label("None listed").upcast();
    };
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let open: OpenRequisite = Rc::new({
        let shell = shell.clone();
        let term = index.catalog.term.code.clone();
        move |key| {
            if let Some(index) = window_index(&shell, &term) {
                open_course_in(&shell, &index, key);
            }
        }
    });
    box_.append(&draw_layout(&open, &layout));
    box_.append(&dim_label(&layout.spoken_description(title)));
    box_.upcast()
}

type OpenRequisite = Rc<dyn Fn(&CourseKey)>;

fn draw_layout(open: &OpenRequisite, layout: &RequisiteLayout) -> gtk::Widget {
    match layout {
        RequisiteLayout::Item(item) => chip(open, item),
        RequisiteLayout::Group(group) => chip_row(open, &group.items, group.kind),
        RequisiteLayout::Checklist(list) => {
            let box_ = gtk::Box::new(gtk::Orientation::Vertical, 4);
            box_.append(&dim_label("All of these"));
            for part in &list.parts {
                box_.append(&draw_part(open, part));
            }
            box_.upcast()
        }
        RequisiteLayout::Paths(paths) => {
            let box_ = gtk::Box::new(gtk::Orientation::Vertical, 4);
            box_.append(&dim_label("One of these paths"));
            for (index, path) in paths.iter().enumerate() {
                if index > 0 {
                    box_.append(&dim_label("or"));
                }
                let branch = gtk::Box::new(gtk::Orientation::Vertical, 4);
                branch.add_css_class("card");
                branch.add_css_class("req-branch");
                branch.append(&draw_path(open, &path.content));
                box_.append(&branch);
            }
            box_.upcast()
        }
    }
}

fn draw_path(open: &OpenRequisite, content: &PathContent) -> gtk::Widget {
    match content {
        PathContent::Item(item) => chip(open, item),
        PathContent::Group(group) => chip_row(open, &group.items, group.kind),
        PathContent::Checklist(list) => {
            draw_layout(open, &RequisiteLayout::Checklist(list.clone()))
        }
    }
}

fn draw_part(open: &OpenRequisite, part: &RequisitePart) -> gtk::Widget {
    match part {
        RequisitePart::Item(item) => chip(open, item),
        RequisitePart::Group(group) => chip_row(open, &group.items, group.kind),
        RequisitePart::Expression(node) => draw_layout(open, &RequisiteLayout::from_node(node)),
    }
}

fn chip_row(open: &OpenRequisite, items: &[RequisiteItem], kind: GroupKind) -> gtk::Widget {
    let row = gtk::FlowBox::new();
    row.set_selection_mode(gtk::SelectionMode::None);
    row.set_column_spacing(6);
    row.set_row_spacing(6);
    row.set_max_children_per_line(8);
    let word = match kind {
        GroupKind::All => "and",
        GroupKind::OneOf => "or",
    };
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            row.insert(&dim_label(word), -1);
        }
        row.insert(&chip(open, item), -1);
    }
    row.upcast()
}

fn chip(open: &OpenRequisite, item: &RequisiteItem) -> gtk::Widget {
    let text = match &item.kind {
        ItemKind::Course(key) => {
            if let Some(via) = &item.via {
                format!("{key} via {via}")
            } else if item.is_complete {
                format!("{key} · done")
            } else {
                key.to_string()
            }
        }
        ItemKind::Test { name, .. } => match item.score_text() {
            Some(score) => format!("{name} · {score}"),
            None => name.clone(),
        },
    };
    let button = gtk::Button::with_label(&text);
    button.add_css_class("pill");
    button.add_css_class("req-chip");
    if item.is_complete {
        button.add_css_class("suggested-action");
    }
    if item.is_greyed_out() {
        button.add_css_class("req-grey");
    }
    if let Some(key) = item.course_key().cloned() {
        button.connect_clicked({
            let open = open.clone();
            move |_| open(&key)
        });
    }
    button.upcast()
}

/// Small whole-number stepper. The label reads `Credits: 4 (1 to 8)`.
pub fn credit_spin(low: f64, high: f64, value: f64, changed: impl Fn(f64) + 'static) -> gtk::Box {
    use std::cell::Cell;
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_valign(gtk::Align::Center);
    let label_text = move |chosen: f64| {
        format!(
            "Credits: {} ({} to {})",
            termorganize_core::model::credit_number(chosen),
            termorganize_core::model::credit_number(low),
            termorganize_core::model::credit_number(high)
        )
    };
    let label = gtk::Label::new(Some(&label_text(value)));
    label.add_css_class("dim-label");
    label.set_xalign(0.0);
    let spin = gtk::SpinButton::with_range(low.ceil(), high.floor().max(low.ceil()), 1.0);
    spin.set_digits(0);
    spin.set_snap_to_ticks(true);
    spin.set_numeric(true);
    spin.set_value(value.clamp(low.ceil(), high.floor().max(low.ceil())));
    let guard = Rc::new(Cell::new(false));
    spin.connect_value_changed({
        let label = label.clone();
        let guard = guard.clone();
        move |spin| {
            if guard.get() {
                return;
            }
            let next = spin.value().round();
            if (next - spin.value()).abs() > 1e-6 {
                guard.set(true);
                spin.set_value(next);
                guard.set(false);
            }
            label.set_text(&label_text(next));
            changed(next);
        }
    });
    row.append(&label);
    row.append(&spin);
    row
}

pub fn semester_section(shell: &Rc<RefCell<Shell>>) -> gtk::Widget {
    let snap = semester_snapshot(shell);
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let tools = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let older = gtk::Button::with_label("Check older terms");
    older.connect_clicked({
        let shell = shell.clone();
        move |_| refresh_older_terms(&shell)
    });
    tools.append(&older);
    tools.append(&dim_label("Drag a course onto another semester. Return opens it. Delete removes it. Older-term checks fill offering history and catalog details Banner still has."));
    root.append(&tools);
    if snap.is_empty() {
        root.append(&dim_label("Add a semester, then drop courses into it."));
        return root.upcast();
    }
    for semester in snap {
        root.append(&semester_card(shell, &semester));
    }
    root.upcast()
}

struct CourseRow {
    id: Uuid,
    key: Option<CourseKey>,
    label: String,
    detail: String,
    /// Low, high, and the chosen value when this row is variable credit.
    credits: Option<(f64, f64, f64)>,
    cps: Option<String>,
}

struct SemesterSnap {
    id: Uuid,
    title: String,
    courses: Vec<CourseRow>,
    suggestions: Vec<reorder::Suggestion>,
}

fn semester_snapshot(shell: &Rc<RefCell<Shell>>) -> Vec<SemesterSnap> {
    ensure_local_offering(shell);
    let shell_ref = shell.borrow();
    let state = shell_ref.state.borrow();
    let Some(plan_id) = state
        .degree
        .filter(|id| state.data.degree_plans.iter().any(|plan| plan.id == *id))
        .or_else(|| state.data.degree_plans.first().map(|plan| plan.id))
    else {
        return vec![];
    };
    let Some(plan) = state
        .data
        .degree_plans
        .iter()
        .find(|plan| plan.id == plan_id)
    else {
        return vec![];
    };
    let history = &state.offering;
    let equivalences = CourseEquivalences::from_cross_listed(&state.index).merging(
        &CourseEquivalences::from_declarations(&plan.course_equivalences),
    );
    let mut views = Vec::new();
    for term in &plan.terms {
        let mut courses = Vec::new();
        let mut blocking = Vec::new();
        for course in &term.courses {
            let detail = match &course.key {
                Some(key) => history.summary(key),
                None => String::new(),
            };
            if let Some(key) = &course.key {
                if history.is_likely_offered(key, term.season) == Some(false) {
                    blocking.push(key.clone());
                }
            }
            let mut label = format!("{} {}", course.label, course.title);
            if let Some(pin) = planlogic::chosen_crn(course.crn.as_deref()) {
                label.push_str(&format!("  CRN {pin}"));
            }
            let cps = course.key.as_ref().and_then(|key| {
                cps_note(
                    state
                        .index
                        .sections_for(key)
                        .iter()
                        .map(|section| section.cps_only()),
                )
                .map(str::to_string)
            });
            let credits = course.key.as_ref().and_then(|key| {
                let listed = state.index.course(key)?;
                if !listed.is_variable_credit() {
                    return None;
                }
                Some((
                    listed.min_credits,
                    listed.max_credits,
                    listed.clamp_credits(course.credits),
                ))
            });
            courses.push(CourseRow {
                id: course.id,
                key: course.key.clone(),
                label,
                detail,
                credits,
                cps,
            });
        }
        let notes = &state.course_notes;
        let index = &state.index;
        let suggestions = if blocking.is_empty() {
            vec![]
        } else {
            reorder::suggestions(
                plan,
                term.id,
                &blocking,
                history,
                |key| {
                    if let Some(course) = index.course(key) {
                        if course.details_loaded {
                            return Some(course.prereqs.clone());
                        }
                    }
                    notes.get(key).map(|info| info.prerequisites.clone())
                },
                &equivalences,
                20.0,
            )
        };
        views.push(SemesterSnap {
            id: term.id,
            title: format!("{} · {:.1} credits", term.name(), term.credits()),
            courses,
            suggestions,
        });
    }
    views
}

fn ensure_local_offering(shell: &Rc<RefCell<Shell>>) {
    let ready = !shell
        .borrow()
        .state
        .borrow()
        .offering
        .checked_terms
        .is_empty();
    if ready {
        return;
    }
    let shell_ref = shell.borrow();
    let mut state = shell_ref.state.borrow_mut();
    let keys = {
        let Some(plan) = state
            .degree
            .filter(|id| state.data.degree_plans.iter().any(|plan| plan.id == *id))
            .or_else(|| state.data.degree_plans.first().map(|plan| plan.id))
            .and_then(|id| state.data.degree_plans.iter().find(|plan| plan.id == id))
        else {
            return;
        };
        plan_keys(plan)
    };
    if keys.is_empty() {
        return;
    }
    state.offering = local_history(&state.index, &keys);
}

fn plan_keys(plan: &DegreePlan) -> Vec<CourseKey> {
    let mut keys = Vec::new();
    for course in plan
        .completed
        .iter()
        .chain(plan.terms.iter().flat_map(|term| term.courses.iter()))
    {
        if let Some(key) = &course.key {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
    }
    keys
}

fn local_history(index: &CatalogIndex, keys: &[CourseKey]) -> OfferingHistory {
    let indexes = termorganize_core::offering::indexes_for_history(index);
    let terms = indexes
        .iter()
        .map(|index| index.catalog.term.clone())
        .collect();
    let mut repo = OfferingRepository::new(
        LocalTerms { terms },
        store::data_dir().join("offering-history.json"),
        now_secs(),
    );
    repo.history(keys, &indexes)
}

fn refresh_older_terms(shell: &Rc<RefCell<Shell>>) {
    let (index, keys) = {
        let shell_ref = shell.borrow();
        let state = shell_ref.state.borrow();
        let Some(plan) = state
            .degree
            .and_then(|id| state.data.degree_plans.iter().find(|plan| plan.id == id))
            .or_else(|| state.data.degree_plans.first())
        else {
            toast(shell, "Open a degree plan first.");
            return;
        };
        (state.index.clone(), plan_keys(plan))
    };
    if keys.is_empty() {
        toast(shell, "Add a course before checking older terms.");
        return;
    }
    toast(shell, "Asking Banner about older terms…");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let indexes = termorganize_core::offering::indexes_for_history(&index);
        let now = now_secs();
        let mut offering_repo = OfferingRepository::new(
            BannerClient::default(),
            store::data_dir().join("offering-history.json"),
            now,
        );
        let history = offering_repo.history(&keys, &indexes);
        let missing: Vec<CourseKey> = keys
            .iter()
            .filter(|key| {
                indexes.iter().all(|index| {
                    index
                        .course(key)
                        .is_none_or(|course| !course.details_loaded)
                })
            })
            .cloned()
            .collect();
        let mut info_repo = CourseInfoRepository::new(
            BannerClient::default(),
            store::data_dir().join("course-info.json"),
            now,
        );
        let looked = info_repo.lookup(&missing, &indexes);
        let mut notes = HashMap::new();
        for (key, lookup) in looked {
            if let course_info::Lookup::Found(info) = lookup {
                notes.insert(key, info);
            }
        }
        let _ = tx.send((history, notes));
    });
    let shell = shell.clone();
    glib::timeout_add_local(Duration::from_millis(400), move || match rx.try_recv() {
        Ok((history, notes)) => {
            let checked = history.checked_terms.len();
            let found = notes.len();
            {
                let shell_ref = shell.borrow();
                let mut state = shell_ref.state.borrow_mut();
                state.offering = history;
                for (key, info) in notes {
                    state.course_notes.insert(key, info);
                }
            }
            toast(
                &shell,
                &format!("Checked {checked} terms. {found} older catalog entries."),
            );
            refresh(&shell);
            glib::ControlFlow::Break
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
    });
}

fn semester_card(shell: &Rc<RefCell<Shell>>, semester: &SemesterSnap) -> gtk::Widget {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("card");
    card.add_css_class("semester-card");
    card.append(&heading_label(&semester.title));
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.set_activate_on_single_click(false);
    let count = semester.courses.len() as i32;
    let ids: Vec<Uuid> = semester.courses.iter().map(|course| course.id).collect();
    let keys: Vec<Option<CourseKey>> = semester
        .courses
        .iter()
        .map(|course| course.key.clone())
        .collect();
    for (index, course) in semester.courses.iter().enumerate() {
        list.append(&course_drag_row(shell, semester.id, course, index as i32));
    }
    list.connect_row_activated({
        let shell = shell.clone();
        let keys = keys.clone();
        move |_, row| {
            if let Some(Some(key)) = keys.get(row.index() as usize) {
                open_course_window(&shell, key);
            }
        }
    });
    super::attach_delete_key(&list, {
        let shell = shell.clone();
        let ids = ids.clone();
        std::rc::Rc::new(move |index| {
            if let Some(id) = ids.get(index as usize) {
                super::remove_degree_course(&shell, *id);
            }
        })
    });
    attach_semester_drop(&list, shell, semester.id, count);
    card.append(&list);
    for suggestion in &semester.suggestions {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
        row.append(&selectable(&suggestion.title));
        row.append(&dim_label(&suggestion.reasons.join(" · ")));
        let apply = gtk::Button::with_label("Move");
        let suggestion = suggestion.clone();
        apply.connect_clicked({
            let shell = shell.clone();
            move |_| apply_move(&shell, &suggestion)
        });
        row.append(&apply);
        card.append(&row);
    }
    card.upcast()
}

fn course_drag_row(
    shell: &Rc<RefCell<Shell>>,
    term_id: Uuid,
    course: &CourseRow,
    position: i32,
) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    box_.set_margin_top(6);
    box_.set_margin_bottom(6);
    box_.set_margin_start(8);
    box_.set_margin_end(8);
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_hexpand(true);
    let label = gtk::Label::new(Some(&course.label));
    label.set_xalign(0.0);
    label.set_wrap(true);
    text.append(&label);
    if !course.detail.is_empty() {
        text.append(&dim_label(&course.detail));
    }
    if let Some(note) = &course.cps {
        text.append(&dim_label(note));
    }
    if let Some((low, high, value)) = course.credits {
        let course_id = course.id;
        let shell_spin = shell.clone();
        text.append(&credit_spin(low, high, value, move |chosen| {
            {
                let shell_ref = shell_spin.borrow();
                let mut state = shell_ref.state.borrow_mut();
                planlogic::set_chosen_credits(
                    &mut state.data,
                    planlogic::CreditEdit::DegreeRow(course_id),
                    chosen,
                );
                persist(&mut state);
            }
            // Rebuild after the click is finished. Refreshing under a held
            // pointer delivers the rest of the click to the new stepper.
            let later = shell_spin.clone();
            glib::timeout_add_local(Duration::from_millis(250), move || {
                refresh(&later);
                glib::ControlFlow::Break
            });
        }));
    }
    box_.append(&text);
    if let Some(key) = &course.key {
        let open = gtk::Button::with_label("Open");
        let key_open = key.clone();
        open.connect_clicked({
            let shell = shell.clone();
            move |_| open_course_window(&shell, &key_open)
        });
        box_.append(&open);
        attach_course_drag(&box_, key);
    }
    let mut entries = Vec::new();
    if let Some(key) = &course.key {
        let shell_open = shell.clone();
        let key_open = key.clone();
        entries.push(super::menu_action("Open", move || {
            open_course_window(&shell_open, &key_open)
        }));
        let shell_copy = shell.clone();
        let code = key.to_string();
        entries.push(super::menu_action("Copy code", move || {
            super::copy_text(&shell_copy, &code, "Course code copied")
        }));
    }
    let shell_remove = shell.clone();
    let course_id = course.id;
    entries.push(super::menu_action("Remove", move || {
        super::remove_degree_course(&shell_remove, course_id)
    }));
    super::attach_context_menu(&row, entries);
    let source = gtk::DragSource::new();
    source.set_actions(gtk::gdk::DragAction::MOVE);
    let payload = format!("id:{}", course.id);
    source.connect_prepare(move |_, _, _| {
        Some(gtk::gdk::ContentProvider::for_value(&payload.to_value()))
    });
    row.add_controller(source);
    row.set_child(Some(&box_));
    attach_semester_drop(&row, shell, term_id, position);
    row
}

fn attach_semester_drop(
    widget: &impl IsA<gtk::Widget>,
    shell: &Rc<RefCell<Shell>>,
    term_id: Uuid,
    position: i32,
) {
    let target = gtk::DropTarget::new(
        glib::Type::STRING,
        gtk::gdk::DragAction::COPY | gtk::gdk::DragAction::MOVE,
    );
    target.connect_drop({
        let shell = shell.clone();
        move |_, value, _, _| {
            let Ok(text) = value.get::<String>() else {
                return false;
            };
            apply_drop(&shell, &text, term_id, position)
        }
    });
    widget.add_controller(target);
}

fn apply_drop(shell: &Rc<RefCell<Shell>>, payload: &str, term_id: Uuid, position: i32) -> bool {
    let added = if let Some(raw) = payload.strip_prefix("key:") {
        let Some(key) = CourseKey::parse(raw) else {
            return false;
        };
        let (title, credits) = {
            let shell_ref = shell.borrow();
            let state = shell_ref.state.borrow();
            state
                .index
                .course(&key)
                .map(|course| (course.title.clone(), course.default_credits()))
                .unwrap_or_else(|| (key.to_string(), 4.0))
        };
        Some(DegreePlanCourse::catalog(key, title, credits))
    } else {
        None
    };
    let moved = {
        let shell_ref = shell.borrow();
        let mut state = shell_ref.state.borrow_mut();
        let Some(plan_id) = state
            .degree
            .or_else(|| state.data.degree_plans.first().map(|plan| plan.id))
        else {
            return false;
        };
        let Some(plan) = state
            .data
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == plan_id)
        else {
            return false;
        };
        if let Some(id) = payload
            .strip_prefix("id:")
            .and_then(|raw| Uuid::parse_str(raw).ok())
        {
            editing::move_course_at(id, term_id, position, plan);
        } else if let Some(course) = added {
            let id = course.id;
            editing::add(course, term_id, plan);
            editing::move_course_at(id, term_id, position, plan);
        } else {
            return false;
        }
        plan.updated_at = Some(now_secs().to_string());
        persist(&mut state)
    };
    if moved {
        refresh(shell);
    }
    moved
}

fn apply_move(shell: &Rc<RefCell<Shell>>, suggestion: &reorder::Suggestion) {
    {
        let shell_ref = shell.borrow();
        let mut state = shell_ref.state.borrow_mut();
        let Some(plan_id) = state
            .degree
            .or_else(|| state.data.degree_plans.first().map(|plan| plan.id))
        else {
            return;
        };
        let Some(plan) = state
            .data
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == plan_id)
        else {
            return;
        };
        reorder::apply(suggestion, plan);
        plan.updated_at = Some(now_secs().to_string());
        if !persist(&mut state) {
            return;
        }
    }
    toast(shell, &suggestion.title);
    refresh(shell);
}

pub fn petition_section(shell: &Rc<RefCell<Shell>>) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let (questions, misses) = {
        let shell_ref = shell.borrow();
        let state = shell_ref.state.borrow();
        let Some(plan) = state
            .degree
            .and_then(|id| state.data.degree_plans.iter().find(|plan| plan.id == id))
            .or_else(|| state.data.degree_plans.first())
        else {
            return root.upcast();
        };
        let Some(requirements) = state.requirements.get(&plan.id) else {
            return root.upcast();
        };
        let equivalences = CourseEquivalences::from_cross_listed(&state.index).merging(
            &CourseEquivalences::from_declarations(&plan.course_equivalences),
        );
        let questions = petition::questions(plan, requirements, &equivalences, None);
        let audit = DegreeAudit::run(
            plan,
            requirements,
            &equivalences,
            &DegreeCourseAttributes::none(),
        );
        let mut misses = Vec::new();
        for result in audit.rule_results() {
            for miss in audit.near_misses(&result.rule.id) {
                misses.push(format!(
                    "{} · {} · {}",
                    result.rule.display_label(),
                    miss.course.key,
                    miss.reason
                ));
            }
        }
        (questions, misses)
    };
    if questions.is_empty() && misses.is_empty() {
        return root.upcast();
    }
    if !questions.is_empty() {
        root.append(&heading_label("Petition questions"));
        root.append(&dim_label("A petition copied a requirement that has a course-number minimum. Say whether that minimum still applies."));
        for question in questions {
            root.append(&petition_card(shell, &question));
        }
    }
    if !misses.is_empty() {
        root.append(&heading_label("Near misses"));
        for line in misses.iter().take(12) {
            root.append(&selectable(line));
        }
    }
    root.upcast()
}

fn petition_card(
    shell: &Rc<RefCell<Shell>>,
    question: &petition::DegreePetitionQuestion,
) -> gtk::Widget {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("card");
    card.add_css_class("semester-card");
    card.append(&heading_label(&question.question()));
    card.append(&selectable(&question.explanation()));
    let minimum = CourseNumberChoice::suggested_minimum(&question.ranges, None);
    let entry = gtk::Entry::builder()
        .placeholder_text("Minimum, like 2000")
        .text(minimum.to_string())
        .build();
    let group = gtk::CheckButton::with_label(
        &CourseNumberChoice::SameAsRequirement.title(&question.like_title),
    );
    group.set_tooltip_text(Some(
        &CourseNumberChoice::SameAsRequirement.detail(&question.ranges, minimum),
    ));
    let any =
        gtk::CheckButton::with_label(&CourseNumberChoice::AnyNumber.title(&question.like_title));
    any.set_group(Some(&group));
    any.set_tooltip_text(Some(
        &CourseNumberChoice::AnyNumber.detail(&question.ranges, minimum),
    ));
    let least =
        gtk::CheckButton::with_label(&CourseNumberChoice::AtLeast.title(&question.like_title));
    least.set_group(Some(&group));
    least.set_tooltip_text(Some(
        &CourseNumberChoice::AtLeast.detail(&question.ranges, minimum),
    ));
    let id = question.id();
    let wire = |button: &gtk::CheckButton, choice: CourseNumberChoice, entry: &gtk::Entry| {
        button.connect_toggled({
            let shell = shell.clone();
            let entry = entry.clone();
            move |button| {
                if !button.is_active() {
                    return;
                }
                let minimum = entry.text().parse().unwrap_or(minimum);
                answer_petition(&shell, id, choice, minimum);
            }
        });
    };
    wire(&group, CourseNumberChoice::SameAsRequirement, &entry);
    wire(&any, CourseNumberChoice::AnyNumber, &entry);
    wire(&least, CourseNumberChoice::AtLeast, &entry);
    entry.connect_activate({
        let shell = shell.clone();
        let least = least.clone();
        move |entry| {
            if !least.is_active() {
                return;
            }
            let minimum = entry.text().parse().unwrap_or(0);
            answer_petition(&shell, id, CourseNumberChoice::AtLeast, minimum);
        }
    });
    card.append(&group);
    card.append(&dim_label(
        &CourseNumberChoice::SameAsRequirement.detail(&question.ranges, minimum),
    ));
    card.append(&any);
    card.append(&least);
    card.append(&entry);
    card.upcast()
}

fn answer_petition(shell: &Rc<RefCell<Shell>>, id: Uuid, choice: CourseNumberChoice, minimum: i32) {
    let limit = choice.limit(minimum);
    if choice == CourseNumberChoice::AtLeast && limit.is_none() {
        toast(shell, "Enter a course number from 1 to 9999.");
        return;
    }
    {
        let shell_ref = shell.borrow();
        let mut state = shell_ref.state.borrow_mut();
        let Some(plan_id) = state
            .degree
            .or_else(|| state.data.degree_plans.first().map(|plan| plan.id))
        else {
            return;
        };
        let Some(plan) = state
            .data
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == plan_id)
        else {
            return;
        };
        plan.set_course_numbers(limit, id);
        plan.updated_at = Some(now_secs().to_string());
        persist(&mut state);
    }
    refresh(shell);
}

pub fn preference_survey(shell: &Rc<RefCell<Shell>>) -> gtk::Widget {
    let prefs = {
        let shell_ref = shell.borrow();
        let state = shell_ref.state.borrow();
        current_plan_id(&state)
            .and_then(|id| state.data.plans.iter().find(|plan| plan.id == id))
            .and_then(|plan| plan.preferences.clone())
            .unwrap_or_default()
    };
    let page = gtk::Box::new(gtk::Orientation::Vertical, 18);

    let words = adw::PreferencesGroup::new();
    words.set_title("In your own words");
    words.set_description(Some("The description and the rows below feed the same generator. Required wishes drop sections. Preferred wishes only change the ranking."));
    let nl_text = shell.borrow().state.borrow().nl.clone();
    let nl = entry_row("Description", &nl_text);
    nl.connect_apply({
        let shell = shell.clone();
        move |row| apply_nl(&shell, &row.text())
    });
    let apply_row = adw::ActionRow::new();
    apply_row.set_title("Apply description");
    apply_row.set_subtitle("Or press Enter in the description");
    let apply = gtk::Button::with_label("Apply");
    apply.add_css_class("suggested-action");
    apply.set_valign(gtk::Align::Center);
    apply_row.add_suffix(&apply);
    apply.connect_clicked({
        let shell = shell.clone();
        let nl = nl.clone();
        move |_| apply_nl(&shell, &nl.text())
    });
    words.add(&nl);
    words.add(&apply_row);
    page.append(&words);

    let time = adw::PreferencesGroup::new();
    time.set_title("Time of day");
    time.set_description(Some("Required wishes drop sections. Preferred wishes only change the ranking. Press Enter in a text field to apply it."));
    for band in TimeBand::ALL {
        time.add(&band_row(shell, band, &prefs));
    }
    page.append(&time);

    let days = adw::PreferencesGroup::new();
    days.set_title("Days off");
    days.set_description(Some("Selected days have no classes."));
    let (picker, _) = day_picker(
        "Days",
        &[
            ("Mon", DaySet::MONDAY),
            ("Tue", DaySet::TUESDAY),
            ("Wed", DaySet::WEDNESDAY),
            ("Thu", DaySet::THURSDAY),
            ("Fri", DaySet::FRIDAY),
            ("Sat", DaySet::SATURDAY),
            ("Sun", DaySet::SUNDAY),
        ],
        |bit| prefs.days_off.contains(bit),
        {
            let shell = shell.clone();
            move |bit, on| {
                update_prefs(&shell, |prefs| {
                    if on {
                        prefs.days_off.insert(bit);
                    } else {
                        prefs.days_off.remove(bit);
                    }
                });
            }
        },
    );
    days.add(&picker);
    days.add(&switch_row(
        "Required",
        Some("Drop sections that meet on a day off"),
        prefs.days_off_strength == PreferenceStrength::Required,
        {
            let shell = shell.clone();
            move |on| {
                let strength = if on {
                    PreferenceStrength::Required
                } else {
                    PreferenceStrength::Preferred
                };
                update_prefs(&shell, |prefs| prefs.days_off_strength = strength);
            }
        },
    ));
    page.append(&days);

    let limits = adw::PreferencesGroup::new();
    limits.set_title("Start and end");
    limits.set_description(Some("Leave a time blank to clear it."));
    let earliest = entry_row(
        "Nothing before",
        prefs
            .earliest_start
            .as_ref()
            .map(|limit| clock_label(limit.minutes))
            .unwrap_or_default(),
    );
    earliest.connect_apply({
        let shell = shell.clone();
        move |row| apply_clock(&shell, &row.text(), true)
    });
    limits.add(&earliest);
    limits.add(&switch_row(
        "Earliest start is required",
        None,
        prefs.earliest_start.as_ref().map(|limit| limit.strength)
            == Some(PreferenceStrength::Required),
        {
            let shell = shell.clone();
            move |on| {
                let strength = if on {
                    PreferenceStrength::Required
                } else {
                    PreferenceStrength::Preferred
                };
                update_prefs(&shell, |prefs| {
                    if let Some(limit) = &mut prefs.earliest_start {
                        limit.strength = strength;
                    }
                });
            }
        },
    ));
    let latest = entry_row(
        "Nothing after",
        prefs
            .latest_end
            .as_ref()
            .map(|limit| clock_label(limit.minutes))
            .unwrap_or_default(),
    );
    latest.connect_apply({
        let shell = shell.clone();
        move |row| apply_clock(&shell, &row.text(), false)
    });
    limits.add(&latest);
    limits.add(&switch_row(
        "Latest end is required",
        None,
        prefs.latest_end.as_ref().map(|limit| limit.strength) == Some(PreferenceStrength::Required),
        {
            let shell = shell.clone();
            move |on| {
                let strength = if on {
                    PreferenceStrength::Required
                } else {
                    PreferenceStrength::Preferred
                };
                update_prefs(&shell, |prefs| {
                    if let Some(limit) = &mut prefs.latest_end {
                        limit.strength = strength;
                    }
                });
            }
        },
    ));
    page.append(&limits);

    let shape = adw::PreferencesGroup::new();
    shape.set_title("Shape of the week");
    shape.add(&combo_row(
        "Day layout",
        None,
        &["No preference", "Fewer days", "Spread out"],
        match prefs.day_layout {
            DayLayout::NoPreference => 0,
            DayLayout::FewerDays => 1,
            DayLayout::SpreadOut => 2,
        },
        {
            let shell = shell.clone();
            move |index| {
                update_prefs(&shell, |prefs| {
                    prefs.day_layout = match index {
                        1 => DayLayout::FewerDays,
                        2 => DayLayout::SpreadOut,
                        _ => DayLayout::NoPreference,
                    };
                });
            }
        },
    ));
    shape.add(&combo_row(
        "Gaps",
        None,
        &["Compact", "No preference", "Gaps are fine"],
        match prefs.gaps {
            GapPreference::Compact => 0,
            GapPreference::NoPreference => 1,
            GapPreference::Fine => 2,
        },
        {
            let shell = shell.clone();
            move |index| {
                update_prefs(&shell, |prefs| {
                    prefs.gaps = match index {
                        0 => GapPreference::Compact,
                        2 => GapPreference::Fine,
                        _ => GapPreference::NoPreference,
                    };
                });
            }
        },
    ));
    shape.add(&combo_row(
        "Breaks",
        None,
        &[
            "Back-to-back is fine",
            "Avoid back-to-back",
            "At least a break",
        ],
        match prefs.breaks {
            BreakPreference::Fine => 0,
            BreakPreference::AvoidBackToBack => 1,
            BreakPreference::AtLeast => 2,
        },
        {
            let shell = shell.clone();
            move |index| {
                update_prefs(&shell, |prefs| {
                    prefs.breaks = match index {
                        1 => BreakPreference::AvoidBackToBack,
                        2 => BreakPreference::AtLeast,
                        _ => BreakPreference::Fine,
                    };
                });
            }
        },
    ));
    let max_classes = entry_row(
        "Max classes per day",
        prefs
            .max_classes_per_day
            .map(|n| n.to_string())
            .unwrap_or_default(),
    );
    max_classes.connect_apply({
        let shell = shell.clone();
        move |row| {
            let value = row.text().trim().parse::<i32>().ok();
            update_prefs(&shell, |prefs| prefs.max_classes_per_day = value);
        }
    });
    shape.add(&max_classes);
    let max_minutes = entry_row(
        "Max minutes per day",
        prefs
            .max_minutes_per_day
            .map(|n| n.to_string())
            .unwrap_or_default(),
    );
    max_minutes.connect_apply({
        let shell = shell.clone();
        move |row| {
            let value = row.text().trim().parse::<i32>().ok();
            update_prefs(&shell, |prefs| prefs.max_minutes_per_day = value);
        }
    });
    shape.add(&max_minutes);
    let minimum_break = entry_row(
        "Minimum break, minutes",
        prefs.minimum_break_minutes.to_string(),
    );
    minimum_break.connect_apply({
        let shell = shell.clone();
        move |row| {
            if let Ok(value) = row.text().trim().parse::<i32>() {
                update_prefs(&shell, |prefs| prefs.minimum_break_minutes = value);
            }
        }
    });
    shape.add(&minimum_break);
    shape.add(&switch_row(
        "Minimum break is required",
        None,
        prefs.minimum_break_strength == PreferenceStrength::Required,
        {
            let shell = shell.clone();
            move |on| {
                let strength = if on {
                    PreferenceStrength::Required
                } else {
                    PreferenceStrength::Preferred
                };
                update_prefs(&shell, |prefs| prefs.minimum_break_strength = strength);
            }
        },
    ));
    shape.add(&switch_row(
        "Keep a lunch break",
        Some("Leave a gap around noon"),
        prefs.lunch.is_some(),
        {
            let shell = shell.clone();
            move |on| {
                update_prefs(&shell, |prefs| {
                    prefs.lunch = if on {
                        Some(LunchBreak::default())
                    } else {
                        None
                    }
                })
            }
        },
    ));
    page.append(&shape);

    let blocked = adw::PreferencesGroup::new();
    blocked.set_title("Blocked times");
    blocked.set_description(Some("A required block drops sections that overlap it."));
    for block in &prefs.blocked_times {
        blocked.add(&blocked_row(shell, block));
    }
    let label = entry_row("Label", "");
    let (block_days, day_buttons) = day_picker(
        "Days",
        &[
            ("Mon", DaySet::MONDAY),
            ("Tue", DaySet::TUESDAY),
            ("Wed", DaySet::WEDNESDAY),
            ("Thu", DaySet::THURSDAY),
            ("Fri", DaySet::FRIDAY),
        ],
        |_| false,
        |_, _| {},
    );
    let start = entry_row("Starts", "9:00");
    let end = entry_row("Ends", "12:00");
    let required = adw::SwitchRow::new();
    required.set_title("Required");
    required.set_subtitle("Drop overlapping sections");
    required.set_active(true);
    let add_row = adw::ActionRow::new();
    add_row.set_title("Add this block");
    let add = gtk::Button::with_label("Add");
    add.add_css_class("suggested-action");
    add.set_valign(gtk::Align::Center);
    add_row.add_suffix(&add);
    blocked.add(&label);
    blocked.add(&block_days);
    blocked.add(&start);
    blocked.add(&end);
    blocked.add(&required);
    blocked.add(&add_row);
    add.connect_clicked({
        let shell = shell.clone();
        let day_buttons = day_buttons.clone();
        let required = required.clone();
        move |_| {
            let mut dayset = DaySet(0);
            for (button, bit) in day_buttons.iter() {
                if button.is_active() {
                    dayset.insert(*bit);
                }
            }
            let Some(start_m) = parse_clock(&start.text()) else {
                toast(&shell, "Enter a start time, like 9:00.");
                return;
            };
            let Some(end_m) = parse_clock(&end.text()) else {
                toast(&shell, "Enter an end time, like 12:00.");
                return;
            };
            let name = label.text().trim().to_string();
            let block = BlockedTime {
                id: Uuid::new_v4(),
                label: if name.is_empty() {
                    "Blocked time".into()
                } else {
                    name
                },
                days: dayset,
                start: start_m,
                end: end_m,
                strength: if required.is_active() {
                    PreferenceStrength::Required
                } else {
                    PreferenceStrength::Preferred
                },
                is_enabled: true,
            };
            if !block.is_valid() {
                toast(
                    &shell,
                    "Pick at least one day, and make the end later than the start.",
                );
                return;
            }
            update_prefs(&shell, |prefs| prefs.blocked_times.push(block));
        }
    });
    page.append(&blocked);

    let format = adw::PreferencesGroup::new();
    format.set_title("Format, campus, and seats");
    format.add(&combo_row(
        "Format",
        None,
        &["No format preference", "In person", "Hybrid", "Online"],
        match prefs.format {
            FormatPreference::NoPreference => 0,
            FormatPreference::InPerson => 1,
            FormatPreference::Hybrid => 2,
            FormatPreference::Online => 3,
        },
        {
            let shell = shell.clone();
            move |index| {
                update_prefs(&shell, |prefs| {
                    prefs.format = match index {
                        1 => FormatPreference::InPerson,
                        2 => FormatPreference::Hybrid,
                        3 => FormatPreference::Online,
                        _ => FormatPreference::NoPreference,
                    };
                });
            }
        },
    ));
    format.add(&switch_row(
        "Format is required",
        None,
        prefs.format_strength == PreferenceStrength::Required,
        {
            let shell = shell.clone();
            move |on| {
                let strength = if on {
                    PreferenceStrength::Required
                } else {
                    PreferenceStrength::Preferred
                };
                update_prefs(&shell, |prefs| prefs.format_strength = strength);
            }
        },
    ));
    let campus = entry_row("Campus", prefs.campus.clone().unwrap_or_default());
    campus.connect_apply({
        let shell = shell.clone();
        move |row| {
            let text = row.text().trim().to_string();
            update_prefs(&shell, |prefs| {
                prefs.campus = if text.is_empty() { None } else { Some(text) }
            });
        }
    });
    format.add(&campus);
    format.add(&switch_row(
        "Campus is required",
        None,
        prefs.campus_strength == PreferenceStrength::Required,
        {
            let shell = shell.clone();
            move |on| {
                let strength = if on {
                    PreferenceStrength::Required
                } else {
                    PreferenceStrength::Preferred
                };
                update_prefs(&shell, |prefs| prefs.campus_strength = strength);
            }
        },
    ));
    format.add(&combo_row(
        "Seats",
        None,
        &["Any seats", "Waitlist is fine", "Open seats only"],
        match prefs.seats {
            SeatPolicy::Any => 0,
            SeatPolicy::WaitlistOk => 1,
            SeatPolicy::OpenOnly => 2,
        },
        {
            let shell = shell.clone();
            move |index| {
                update_prefs(&shell, |prefs| {
                    prefs.seats = match index {
                        1 => SeatPolicy::WaitlistOk,
                        2 => SeatPolicy::OpenOnly,
                        _ => SeatPolicy::Any,
                    };
                });
            }
        },
    ));
    page.append(&format);

    let people = adw::PreferencesGroup::new();
    people.set_title("Instructors and credits");
    let preferred = entry_row(
        "Preferred instructors",
        prefs.preferred_instructors.join(", "),
    );
    preferred.connect_apply({
        let shell = shell.clone();
        move |row| {
            let names = split_names(&row.text());
            update_prefs(&shell, |prefs| prefs.preferred_instructors = names);
        }
    });
    let avoided = entry_row("Avoided instructors", prefs.avoided_instructors.join(", "));
    avoided.connect_apply({
        let shell = shell.clone();
        move |row| {
            let names = split_names(&row.text());
            update_prefs(&shell, |prefs| prefs.avoided_instructors = names);
        }
    });
    people.add(&preferred);
    people.add(&avoided);
    let lower = entry_row(
        "Minimum credits",
        prefs
            .credit_target
            .as_ref()
            .map(|t| t.lower.to_string())
            .unwrap_or_default(),
    );
    let upper = entry_row(
        "Maximum credits",
        prefs
            .credit_target
            .as_ref()
            .map(|t| t.upper.to_string())
            .unwrap_or_default(),
    );
    let apply_credits = Rc::new({
        let shell = shell.clone();
        let lower = lower.clone();
        let upper = upper.clone();
        move || {
            let lo = lower.text().trim().parse::<i32>().ok();
            let hi = upper.text().trim().parse::<i32>().ok();
            update_prefs(&shell, |prefs| {
                prefs.credit_target = match (lo, hi) {
                    (Some(lo), Some(hi)) => Some(CreditTarget::new(lo, hi)),
                    (Some(lo), None) => Some(CreditTarget::new(lo, lo)),
                    (None, Some(hi)) => Some(CreditTarget::new(hi, hi)),
                    (None, None) => None,
                };
            });
        }
    });
    lower.connect_apply({
        let apply_credits = apply_credits.clone();
        move |_| apply_credits()
    });
    upper.connect_apply({
        let apply_credits = apply_credits.clone();
        move |_| apply_credits()
    });
    people.add(&lower);
    people.add(&upper);
    page.append(&people);

    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(720);
    clamp.set_tightening_threshold(480);
    clamp.set_margin_top(6);
    clamp.set_margin_bottom(12);
    clamp.set_child(Some(&page));
    clamp.upcast()
}

fn band_row(
    shell: &Rc<RefCell<Shell>>,
    band: TimeBand,
    prefs: &SchedulePreferences,
) -> adw::ComboRow {
    let selected = match prefs.band(band) {
        TimePreference::Avoid => 0,
        TimePreference::Okay => 1,
        TimePreference::Prefer => 2,
    };
    let shell = shell.clone();
    combo_row(
        band.title(),
        Some(band.detail()),
        &["Avoid", "Okay", "Prefer"],
        selected,
        move |index| {
            let pref = match index {
                0 => TimePreference::Avoid,
                2 => TimePreference::Prefer,
                _ => TimePreference::Okay,
            };
            update_prefs(&shell, |prefs| prefs.set_band(band, pref));
        },
    )
}

fn combo_row(
    title: &str,
    subtitle: Option<&str>,
    labels: &[&str],
    selected: u32,
    apply: impl Fn(u32) + 'static,
) -> adw::ComboRow {
    let row = adw::ComboRow::new();
    row.set_title(title);
    if let Some(subtitle) = subtitle {
        row.set_subtitle(subtitle);
    }
    row.set_model(Some(&gtk::StringList::new(labels)));
    row.set_selected(selected);
    row.connect_selected_notify(move |row| apply(row.selected()));
    row
}

fn switch_row(
    title: &str,
    subtitle: Option<&str>,
    active: bool,
    apply: impl Fn(bool) + 'static,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    row.set_title(title);
    if let Some(subtitle) = subtitle {
        row.set_subtitle(subtitle);
    }
    row.set_active(active);
    row.connect_active_notify(move |row| apply(row.is_active()));
    row
}

fn entry_row(title: &str, text: impl AsRef<str>) -> adw::EntryRow {
    let row = adw::EntryRow::new();
    row.set_title(title);
    row.set_text(text.as_ref());
    row
}

fn apply_clock(shell: &Rc<RefCell<Shell>>, text: &str, earliest: bool) {
    let minutes = parse_clock(text);
    update_prefs(shell, |prefs| {
        let limit = minutes.map(|minutes| TimeLimit {
            minutes,
            strength: PreferenceStrength::Required,
        });
        if earliest {
            if let (Some(next), Some(prev)) = (&limit, &prefs.earliest_start) {
                let mut next = next.clone();
                next.strength = prev.strength;
                prefs.earliest_start = Some(next);
            } else {
                prefs.earliest_start = limit;
            }
        } else if let (Some(next), Some(prev)) = (&limit, &prefs.latest_end) {
            let mut next = next.clone();
            next.strength = prev.strength;
            prefs.latest_end = Some(next);
        } else {
            prefs.latest_end = limit;
        }
    });
}

fn day_picker(
    title: &str,
    days: &[(&str, DaySet)],
    is_on: impl Fn(DaySet) -> bool,
    toggle: impl Fn(DaySet, bool) + 'static,
) -> (adw::PreferencesRow, Rc<Vec<(gtk::ToggleButton, DaySet)>>) {
    let toggle = Rc::new(toggle);
    let row = adw::PreferencesRow::new();
    row.set_activatable(false);
    row.set_selectable(false);
    let inner = gtk::Box::new(gtk::Orientation::Vertical, 8);
    inner.set_margin_top(12);
    inner.set_margin_bottom(12);
    inner.set_margin_start(12);
    inner.set_margin_end(12);
    let label = gtk::Label::new(Some(title));
    label.add_css_class("heading");
    label.set_xalign(0.0);
    label.set_wrap(true);
    inner.append(&label);
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_homogeneous(true);
    flow.set_column_spacing(6);
    flow.set_row_spacing(6);
    flow.set_min_children_per_line(2);
    flow.set_max_children_per_line(7);
    flow.set_hexpand(true);
    let mut buttons: Vec<(gtk::ToggleButton, DaySet)> = Vec::new();
    for (name, bit) in days {
        let button = gtk::ToggleButton::with_label(name);
        button.add_css_class("day-toggle");
        button.set_active(is_on(*bit));
        button.set_hexpand(true);
        let bit = *bit;
        let toggle = toggle.clone();
        button.connect_toggled(move |button| toggle(bit, button.is_active()));
        buttons.push((button.clone(), bit));
        flow.append(&button);
    }
    inner.append(&flow);
    row.set_child(Some(&inner));
    (row, Rc::new(buttons))
}

fn blocked_row(shell: &Rc<RefCell<Shell>>, block: &BlockedTime) -> adw::SwitchRow {
    let id = block.id;
    let row = adw::SwitchRow::new();
    row.set_title(&block.label);
    row.set_subtitle(&block.list_detail());
    row.set_active(block.is_enabled);
    row.connect_active_notify({
        let shell = shell.clone();
        move |row| {
            let on = row.is_active();
            update_prefs(&shell, |prefs| {
                if let Some(block) = prefs.blocked_times.iter_mut().find(|block| block.id == id) {
                    block.is_enabled = on;
                }
            });
        }
    });
    let strength = gtk::DropDown::from_strings(&["If possible", "Always"]);
    strength.set_selected(if block.strength == PreferenceStrength::Required {
        1
    } else {
        0
    });
    strength.set_valign(gtk::Align::Center);
    strength.connect_selected_notify({
        let shell = shell.clone();
        move |menu| {
            let value = if menu.selected() == 1 {
                PreferenceStrength::Required
            } else {
                PreferenceStrength::Preferred
            };
            update_prefs(&shell, |prefs| {
                if let Some(block) = prefs.blocked_times.iter_mut().find(|block| block.id == id) {
                    block.strength = value;
                }
            });
        }
    });
    let remove = gtk::Button::with_label("Remove");
    remove.add_css_class("flat");
    remove.set_valign(gtk::Align::Center);
    remove.connect_clicked({
        let shell = shell.clone();
        move |_| {
            update_prefs(&shell, |prefs| {
                prefs.blocked_times.retain(|block| block.id != id)
            })
        }
    });
    row.add_suffix(&strength);
    row.add_suffix(&remove);
    row
}

fn split_names(text: &str) -> Vec<String> {
    text.split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

pub fn load_dismissed() -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(dismissed_path()) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| line.to_string())
        .collect()
}

fn dismissed_path() -> std::path::PathBuf {
    store::data_dir().join("dismissed-equivalences.txt")
}

fn save_dismissed(pairs: &[String]) {
    let path = dismissed_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, pairs.join("\n"));
}

fn pair_id(a: &CourseKey, b: &CourseKey) -> String {
    if a < b {
        format!("{a}|{b}")
    } else {
        format!("{b}|{a}")
    }
}

fn unbroken(key: &CourseKey) -> String {
    format!("{}\u{00A0}{}", key.subject, key.number)
}

pub fn equivalence_section(shell: &Rc<RefCell<Shell>>) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let prompts = equivalence_prompts(shell);
    if prompts.is_empty() {
        return root.upcast();
    }
    root.append(&heading_label("Did this count?"));
    root.append(&dim_label("A retired course may be the same class under a new number. Saying yes counts it everywhere, including prerequisites."));
    for (taken, counts_as, evidence) in prompts {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card.add_css_class("card");
        card.add_css_class("semester-card");
        card.append(&heading_label(&format!(
            "Does {} count as {}?",
            unbroken(&taken),
            unbroken(&counts_as)
        )));
        if !evidence.is_empty() {
            card.append(&selectable(&evidence));
        }
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let yes = gtk::Button::with_label("Yes, it counts");
        let no = gtk::Button::with_label("No");
        yes.connect_clicked({
            let shell = shell.clone();
            let taken = taken.clone();
            let counts_as = counts_as.clone();
            move |_| declare_equivalence(&shell, &taken, &counts_as)
        });
        no.connect_clicked({
            let shell = shell.clone();
            let taken = taken.clone();
            let counts_as = counts_as.clone();
            move |_| dismiss_equivalence(&shell, &taken, &counts_as)
        });
        actions.append(&yes);
        actions.append(&no);
        card.append(&actions);
        root.append(&card);
    }
    root.upcast()
}

fn equivalence_prompts(shell: &Rc<RefCell<Shell>>) -> Vec<(CourseKey, CourseKey, String)> {
    let shell_ref = shell.borrow();
    let state = shell_ref.state.borrow();
    let Some(plan_id) = state
        .degree
        .or_else(|| state.data.degree_plans.first().map(|plan| plan.id))
    else {
        return vec![];
    };
    let Some(plan) = state
        .data
        .degree_plans
        .iter()
        .find(|plan| plan.id == plan_id)
    else {
        return vec![];
    };
    let known = CourseEquivalences::from_cross_listed(&state.index).merging(
        &CourseEquivalences::from_declarations(&plan.course_equivalences),
    );
    let dismissed: HashSet<String> = state.dismissed_pairs.iter().cloned().collect();
    let mut plan_titles = HashMap::new();
    let mut retired = Vec::new();
    for course in plan.terms.iter().flat_map(|term| term.courses.iter()) {
        let Some(key) = course.key.clone() else {
            continue;
        };
        plan_titles.insert(key.clone(), course.title.clone());
        if state.index.course(&key).is_none() && !retired.contains(&key) {
            retired.push(key);
        }
    }
    let title_candidates: Vec<CourseKey> = state
        .index
        .courses
        .iter()
        .map(|course| course.key())
        .collect();
    let mut prompts = Vec::new();
    for key in retired {
        let pairs: Vec<(CourseKey, Requisite)> = state
            .index
            .courses
            .iter()
            .filter_map(|course| {
                course
                    .prereqs
                    .clone()
                    .map(|requisite| (course.key(), requisite))
            })
            .filter(|(_, requisite)| {
                requisite
                    .referenced_courses()
                    .iter()
                    .any(|named| named == &key)
            })
            .collect();
        let found = suggestions::suggestions(
            &key,
            &pairs,
            |candidate| state.index.course(candidate).is_some(),
            &known,
            2,
            0.5,
            1,
            |candidate| {
                state
                    .index
                    .course(candidate)
                    .map(|course| course.title.clone())
                    .or_else(|| plan_titles.get(candidate).cloned())
                    .or_else(|| {
                        state
                            .course_notes
                            .get(candidate)
                            .map(|info| info.title.clone())
                    })
            },
            &title_candidates,
            titles_minimum(),
        );
        if let Some(best) = found.into_iter().find(|item| {
            !dismissed.contains(&pair_id(&key, &item.candidate))
                && !known.are_equivalent(&key, &item.candidate)
        }) {
            let evidence = best.evidence();
            prompts.push((key, best.candidate, evidence));
        }
        if prompts.len() == 3 {
            break;
        }
    }
    prompts
}

fn titles_minimum() -> f64 {
    termorganize_core::titles::MINIMUM_SIMILARITY
}

fn declare_equivalence(shell: &Rc<RefCell<Shell>>, taken: &CourseKey, counts_as: &CourseKey) {
    {
        let shell_ref = shell.borrow();
        let mut state = shell_ref.state.borrow_mut();
        let Some(plan_id) = state
            .degree
            .or_else(|| state.data.degree_plans.first().map(|plan| plan.id))
        else {
            return;
        };
        let Some(plan) = state
            .data
            .degree_plans
            .iter_mut()
            .find(|plan| plan.id == plan_id)
        else {
            return;
        };
        let known = CourseEquivalences::from_declarations(&plan.course_equivalences);
        if taken != counts_as && !known.are_equivalent(taken, counts_as) {
            plan.course_equivalences.push(CourseEquivalence {
                id: Uuid::new_v4(),
                course: taken.clone(),
                counts_as: counts_as.clone(),
                note: String::new(),
            });
            plan.updated_at = Some(now_secs().to_string());
            persist(&mut state);
        }
    }
    refresh(shell);
}

fn dismiss_equivalence(shell: &Rc<RefCell<Shell>>, taken: &CourseKey, counts_as: &CourseKey) {
    let id = pair_id(taken, counts_as);
    let shell_ref = shell.borrow();
    let mut state = shell_ref.state.borrow_mut();
    state.dismissed_pairs.retain(|pair| pair != &id);
    state.dismissed_pairs.push(id);
    if state.dismissed_pairs.len() > 200 {
        let extra = state.dismissed_pairs.len() - 200;
        state.dismissed_pairs.drain(0..extra);
    }
    save_dismissed(&state.dismissed_pairs);
    drop(state);
    drop(shell_ref);
    refresh(shell);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descendants(root: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut widgets = Vec::new();
        let mut child = root.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            widgets.extend(descendants(&widget));
            widgets.push(widget);
        }
        widgets
    }

    fn watch_controls_name_the_course_term_and_crn(shell: &Rc<RefCell<Shell>>) {
        let page = watch_page(shell);
        let controls: Vec<_> = descendants(&page)
            .into_iter()
            .filter(|widget| {
                widget.is::<gtk::CheckButton>()
                    || widget
                        .downcast_ref::<gtk::Button>()
                        .is_some_and(|button| button.label().as_deref() == Some("Remove"))
            })
            .collect();
        assert_eq!(controls.len(), 4);
        for (row, term) in controls.as_chunks::<2>().0.iter().zip(["202710", "202730"]) {
            for (control, action) in row.iter().zip(["Waitlist", "Remove"]) {
                let expected =
                    std::ffi::CString::new(format!("{action}, CS 3000, term {term}, CRN 1"))
                        .unwrap();
                // GTK's variadic test helper has no safe Rust wrapper. Label takes
                // one string, live for the call. GTK owns no part of the input.
                let mismatch: Option<glib::GString> = unsafe {
                    glib::translate::from_glib_full(gtk::ffi::gtk_test_accessible_check_property(
                        control.upcast_ref::<gtk::Accessible>().as_ptr(),
                        gtk::ffi::GTK_ACCESSIBLE_PROPERTY_LABEL,
                        expected.as_ptr(),
                    ))
                };
                assert_eq!(mismatch, None, "expected {expected:?}");
            }
        }
    }

    fn mismatched_watch_cache_leaves_the_schedule_alone(shell: &Rc<RefCell<Shell>>) {
        let wrong = catalog::cache_path("209910");
        std::fs::copy(catalog::cache_path("202710"), &wrong).unwrap();
        let before = store::load();
        let windows = shell.borrow().windows.borrow().len();
        let plan = schedule_snapshot(shell).plan;
        let watch = WatchItem {
            term_code: "209910".into(),
            ..WatchItem::seed(&crate::ui::watch_tests::index("209910", 1).catalog.sections[0])
        };
        open_watch(shell, &watch);
        assert!(index_for_code("209910").is_none());
        assert_eq!(shell.borrow().windows.borrow().len(), windows);
        assert_eq!(
            shell.borrow().state.borrow().index.catalog.term.code,
            "202730"
        );
        assert_eq!(schedule_snapshot(shell).plan, plan);
        assert_eq!(store::load(), before);
        std::fs::remove_file(wrong).unwrap();
    }

    fn fall_requisites_use_the_window_catalog(shell: &Rc<RefCell<Shell>>, window: &adw::Window) {
        let widgets = descendants(window.upcast_ref());
        let chip = |text: &str| {
            widgets
                .iter()
                .filter_map(|widget| widget.downcast_ref::<gtk::Button>())
                .find(|button| {
                    button.has_css_class("req-chip") && button.label().as_deref() == Some(text)
                })
                .unwrap()
        };
        assert!(!chip("CS 2000").has_css_class("req-grey"));
        assert!(chip("CS 2999").has_css_class("req-grey"));
        assert!(chip("CS 2100 via DS 2100").has_css_class("suggested-action"));
        for spoken in [
            "Prerequisites: one of CS 2000 or CS 2999.",
            "Corequisites: CS 2100 (completed via DS 2100).",
        ] {
            assert!(
                widgets
                    .iter()
                    .filter_map(|widget| widget.downcast_ref::<gtk::Label>())
                    .any(|label| label.text().as_str() == spoken),
                "{spoken}"
            );
        }
        let plan = schedule_snapshot(shell).plan;
        for (label, code) in [("CS 2000", "CS 2000"), ("CS 2100 via DS 2100", "CS 2100")] {
            chip(label).emit_clicked();
            let key = CourseKey::parse(code).unwrap();
            let opened = shell.borrow().windows.borrow().last().unwrap().clone();
            assert_eq!(
                opened.widget_name().as_str(),
                course_window_name("202710", &key)
            );
            assert!(find_named(opened.upcast_ref(), "watch-section").is_some());
            let saved = store::load();
            assert_eq!(saved.recents[0].term_code, "202710");
            assert_eq!(saved.recents[0].key, key);
            assert_eq!(
                shell.borrow().state.borrow().index.catalog.term.code,
                "202730"
            );
            assert_eq!(schedule_snapshot(shell).plan, plan);
            opened.close();
        }
    }

    #[test]
    fn course_windows_keep_their_term_through_refresh_and_close() {
        // GTK owns the process main context. Isolate it and the two test
        // catalogs from the desktop and the rest of the test suite.
        let Ok(id) = std::env::var("TERMORGANIZE_WINDOW_TEST") else {
            let id = Uuid::new_v4().to_string();
            let dir = std::env::temp_dir().join(&id);
            let status = std::process::Command::new("xvfb-run")
                .arg("-a")
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ui::gap::tests::course_windows_keep_their_term_through_refresh_and_close",
                ])
                .env("TERMORGANIZE_DATA", &dir)
                .env("TERMORGANIZE_WINDOW_TEST", id)
                .env("GDK_BACKEND", "x11")
                .env("GSK_RENDERER", "cairo")
                .env("GTK_A11Y", "test")
                .status();
            if matches!(&status, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
                eprintln!("Install xvfb to run the course window test");
                return;
            }
            assert!(status.unwrap().success());
            std::fs::remove_dir_all(dir).unwrap();
            return;
        };
        let dir = std::env::temp_dir().join(Uuid::parse_str(&id).unwrap().to_string());
        assert_eq!(store::data_dir(), dir);
        std::fs::create_dir(&dir).unwrap();
        use crate::ui::watch_tests::index;
        let (a, b) = ("202710", "202730");
        let key = CourseKey::parse("CS 3000").unwrap();
        let mut fall = index(a, 1).catalog;
        for (subject, number, crn) in [
            ("CS", "2000", "2"),
            ("CS", "2100", "3"),
            ("DS", "2100", "4"),
        ] {
            let mut course = fall.courses[0].clone();
            course.subject = subject.into();
            course.number = number.into();
            fall.courses.push(course);
            let mut section = fall.sections[0].clone();
            section.crn = crn.into();
            section.subject = subject.into();
            section.number = number.into();
            if crn == "3" {
                section.cross_list_crns.push("4".into());
            }
            fall.sections.push(section);
        }
        catalog::save_cached(&fall).unwrap();
        catalog::save_cached(&index(b, 2).catalog).unwrap();
        let mut data = UserData::default();
        data.add_degree_plan(DegreePlan {
            completed: vec![DegreePlanCourse::catalog(
                CourseKey::parse("DS 2100").unwrap(),
                "Example",
                4.,
            )],
            ..DegreePlan::default()
        });
        let plan_b = data.create_plan("Spring", b);
        let plan_a = data.create_plan("Fall", a);
        data.preferences.selected_term_code = Some(a.into());
        data.preferences.has_completed_onboarding = true;
        store::save(&data).unwrap();
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        let shell = present(&app, None, true).unwrap();
        open_course_window(&shell, &key);
        switch_term(&shell, b);
        open_course_window(&shell, &key);
        let windows = shell.borrow().windows.borrow().clone();
        assert_eq!(windows.len(), 2);
        let watch_both = |counts: [i32; 2]| {
            for window in &windows {
                find_named(window.upcast_ref(), "watch-section")
                    .unwrap()
                    .downcast::<gtk::Button>()
                    .unwrap()
                    .emit_clicked();
            }
            let saved = store::load();
            let watches: Vec<_> = saved
                .watchlist
                .iter()
                .map(|w| (w.id(), w.last_seats_remaining))
                .collect();
            assert_eq!(
                watches,
                [
                    ("202710|1".into(), counts[0]),
                    ("202730|1".into(), counts[1])
                ]
            );
            watch_controls_name_the_course_term_and_crn(&shell);
            for watch in saved.watchlist {
                remove_watch(&shell, &watch.id());
            }
        };
        mismatched_watch_cache_leaves_the_schedule_alone(&shell);
        watch_both([1, 2]);
        install_course_refresh(&shell, b, &key, index(b, 3).catalog)
            .unwrap()
            .unwrap();
        watch_both([1, 3]);
        {
            let shell_ref = shell.borrow();
            let state = shell_ref.state.borrow();
            let source = course_index(&state.index, a).unwrap();
            assert_eq!(source.catalog.term.code, a);
            assert!(course_index(&state.index, "209910").is_none());
        }
        let mut refreshed = index(a, 4).catalog;
        refreshed.courses[0].prereqs = Some(Requisite::Or(vec![
            Requisite::Course(CourseKey::parse("CS 2999").unwrap()),
            Requisite::Course(CourseKey::parse("CS 2000").unwrap()),
        ]));
        refreshed.courses[0].coreqs = Some(Requisite::Course(CourseKey::parse("CS 2100").unwrap()));
        refreshed.courses[0].min_credits = 1.;
        refreshed.courses[0].max_credits = 3.;
        refreshed.courses[0].credit_hours = Some(2.);
        install_course_refresh(&shell, a, &key, refreshed)
            .unwrap()
            .unwrap();
        watch_both([4, 3]);
        fall_requisites_use_the_window_catalog(&shell, &windows[0]);
        assert_eq!(shell.borrow().state.borrow().index.catalog.term.code, b);
        assert_eq!(shell.borrow().state.borrow().plan, Some(plan_b.id));
        for action in ["save-course", "add-to-schedule"] {
            find_named(windows[0].upcast_ref(), action)
                .unwrap()
                .downcast::<gtk::Button>()
                .unwrap()
                .emit_clicked();
        }
        let saved = store::load_user_checked(&dir).unwrap();
        assert_eq!(saved.saved.len(), 1);
        assert_eq!(saved.saved[0].term_code, a);
        assert_eq!(saved.saved[0].key, key);
        assert_eq!(saved.plans.len(), 2);
        assert_eq!(saved.plans[0], plan_b);
        assert_eq!(saved.plans[1].id, plan_a.id);
        assert_eq!(saved.plans[1].courses.len(), 1);
        assert_eq!(saved.plans[1].courses[0].key, key);
        assert_eq!(saved.plans[1].courses[0].credits, Some(2.));
        assert_eq!(schedule_snapshot(&shell).plan.unwrap(), plan_b);
        let first = shell.borrow().lookups.borrow_mut().begin(a, &key).unwrap();
        let second = shell.borrow().lookups.borrow_mut().begin(b, &key).unwrap();
        windows[0].close();
        assert!(!first.wanted());
        assert!(second.wanted());
        windows[1].close();
        assert!(!second.wanted());

        let watch = WatchItem {
            term_code: a.into(),
            ..WatchItem::seed(&index(a, 4).catalog.sections[0])
        };
        open_watch(&shell, &watch);
        assert_eq!(shell.borrow().state.borrow().index.catalog.term.code, a);
        assert_eq!(
            current_plan_id(&shell.borrow().state.borrow()),
            Some(plan_a.id)
        );
        assert_eq!(schedule_snapshot(&shell).plan.unwrap().id, plan_a.id);

        // A second click names the course already there and adds nothing.
        let course = index(a, 4).catalog.courses[0].clone();
        let before = std::fs::read(dir.join("user.json")).unwrap();
        let message = insert_course(&mut shell.borrow().state.borrow_mut(), a, &course, None);
        assert_eq!(
            message.unwrap(),
            format!("CS 3000 is already in Fall for term {a}")
        );
        assert_eq!(std::fs::read(dir.join("user.json")).unwrap(), before);

        watch_edits_are_undone_while_another_writer_holds_the_lock(&shell, &dir);
        pending_lookup_fills_its_window_after_a_term_change(&shell);
        shell.borrow().window.close();
        damaged_file_opens_read_only_until_repaired(&app, &dir);
        unreadable_folder_copy_is_kept_until_resolved(&app, &dir);
        a_refused_catalog_address_is_not_called_unreachable(&app);
    }

    fn pending_lookup_fills_its_window_after_a_term_change(shell: &Rc<RefCell<Shell>>) {
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = std::sync::Mutex::new(gate);
        // Stands in for Banner and answers after the term has changed.
        shell.borrow_mut().lookup_queue = course_page::LookupQueue::spawn(
            1,
            |job: &LookupJob| job.ticket.wanted(),
            move |job| {
                let _ = gate.lock().unwrap().recv();
                let _ = job.reply.send(Err("offline".into()));
            },
        );
        switch_term(shell, "202710");
        let key = CourseKey::parse("ZZ 9999").unwrap();
        open_course_window(shell, &key);
        let window = shell.borrow().windows.borrow().last().unwrap().clone();
        let retry = || {
            descendants(window.upcast_ref())
                .iter()
                .filter_map(|widget| widget.downcast_ref::<gtk::Button>())
                .any(|button| button.label().as_deref() == Some("Try again"))
        };
        assert!(!retry());
        switch_term(shell, "202730");
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !retry() && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(retry(), "the window kept its spinner");
        assert_eq!(
            window.widget_name().as_str(),
            course_window_name("202710", &key)
        );
        assert_eq!(
            shell.borrow().state.borrow().index.catalog.term.code,
            "202730"
        );
        window.close();
    }

    fn unreadable_folder_copy_is_kept_until_resolved(
        app: &adw::Application,
        dir: &std::path::Path,
    ) {
        let folder = dir.join("shared");
        let remote = folder.join("user.json");
        std::fs::create_dir(&folder).unwrap();
        for (reason, course) in [
            ("invalid degreePlans", "CS 4000"),
            ("unknown newer version", "CS 4100"),
            ("invalid saved", "CS 4200"),
        ] {
            let mut data = store::load_user_checked(dir).unwrap();
            data.preferences.folder_sync_enabled = true;
            data.preferences.folder_sync_path = Some(folder.display().to_string());
            data.watchlist = vec![WatchItem {
                term_code: "202710".into(),
                ..WatchItem::seed(&crate::ui::watch_tests::index("202710", 4).catalog.sections[0])
            }];
            store::save_user(dir, &data).unwrap();
            let mut other = data.clone();
            let plan = other.create_plan("From the other computer", "202710");
            let repaired = store::export_json(&other);
            let mut file: serde_json::Value = serde_json::from_str(&repaired).unwrap();
            if reason.contains("version") {
                file["version"] = serde_json::json!(99);
            } else if reason.contains("saved") {
                let saved = file["saved"].as_array_mut().unwrap();
                saved.push(serde_json::json!({"key": {"subject": "CS", "number": "3000"}}));
            } else {
                let plans = file["degreePlans"].as_array_mut().unwrap();
                plans.push(serde_json::json!({"id": "broken"}));
            }
            let kept = serde_json::to_vec(&file).unwrap();
            std::fs::write(&remote, &kept).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&remote)
                .unwrap()
                .set_modified(std::time::SystemTime::now() + Duration::from_secs(60))
                .unwrap();

            let shell = present(app, None, true).unwrap();
            let banner = shell.borrow().folder_paused.clone();
            assert!(banner.is_revealed());
            assert!(banner.title().contains(reason));
            assert!(!banner.title().contains("shared"));

            let key = CourseKey::parse(course).unwrap();
            save_course(&shell, "202710", &key);
            open_course_window(&shell, &CourseKey::parse("CS 3000").unwrap());
            let requested = data.watchlist.clone();
            let result = watchlist::fetch(&requested, "", &[], |_, _| Ok(vec![]));
            commit_seat_check(
                dir,
                &mut shell.borrow().state.borrow_mut(),
                &requested,
                &result,
            )
            .unwrap();
            let saved = store::load_user_checked(dir).unwrap();
            assert!(saved.saved.iter().any(|item| item.key == key));
            assert!(saved.watchlist[0].is_missing);
            assert!(!saved.plans.iter().any(|item| item.id == plan.id));
            assert_eq!(std::fs::read(&remote).unwrap(), kept);

            load_paused_folder(&shell);
            assert!(banner.is_revealed());
            assert_eq!(std::fs::read(&remote).unwrap(), kept);
            resolving_warns_before_either_copy_is_lost(&shell);

            let replace = reason.contains("version");
            if replace {
                replace_paused_folder(&shell);
            } else {
                std::fs::write(&remote, &repaired).unwrap();
                load_paused_folder(&shell);
            }
            assert!(!banner.is_revealed());
            let local = store::load_user_checked(dir).unwrap();
            let shared = store::load_user_checked(&folder).unwrap();
            assert_eq!(shared.plans, local.plans);
            assert_eq!(shared.saved, local.saved);
            assert_eq!(local.plans.iter().any(|item| item.id == plan.id), !replace);

            // Later saves reach the folder again.
            let later = CourseKey::parse("CS 4999").unwrap();
            save_course(&shell, "202710", &later);
            let shared = store::load_user_checked(&folder).unwrap();
            assert!(shared.saved.iter().any(|item| item.key == later));
            shell.borrow().window.close();
        }
    }

    fn resolving_warns_before_either_copy_is_lost(shell: &Rc<RefCell<Shell>>) {
        resolve_folder_pause(shell);
        let window = shell.borrow().window.clone();
        let dialog = window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>()
            .unwrap();
        for response in ["read", "replace"] {
            assert_eq!(
                dialog.response_appearance(response),
                adw::ResponseAppearance::Destructive,
                "{response}"
            );
        }
        assert!(dialog
            .body()
            .contains("changes made on this computer since the pause are lost"));
        dialog.force_close();
    }

    fn a_refused_catalog_address_is_not_called_unreachable(app: &adw::Application) {
        let shell = present(app, None, true).unwrap();
        shell.borrow().state.borrow_mut().catalog_path = "https://example.com/bscs/".into();
        load_requirements(&shell);
        let overlay = shell.borrow().toast.clone();
        let titles = || {
            descendants(overlay.upcast_ref())
                .iter()
                .filter_map(|widget| widget.downcast_ref::<gtk::Label>())
                .map(|label| label.text().to_string())
                .collect::<Vec<_>>()
        };
        let refusal = "Only pages on catalog.northeastern.edu can be loaded. \
                       Open a saved HTML file instead.";
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !titles().iter().any(|text| text == refusal) && std::time::Instant::now() < deadline {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        let shown = titles();
        assert!(shown.iter().any(|text| text == refusal), "{shown:?}");
        shell.borrow().window.close();
    }

    fn watch_edits_are_undone_while_another_writer_holds_the_lock(
        shell: &Rc<RefCell<Shell>>,
        dir: &std::path::Path,
    ) {
        let watches = || shell.borrow().state.borrow().data.watchlist.clone();
        let on_disk = || store::load_user_checked(dir).unwrap().watchlist;
        let errors = Rc::new(RefCell::new(Vec::new()));
        shell.borrow().state.borrow_mut().on_save_error = Some(Rc::new({
            let errors = errors.clone();
            move |error| errors.borrow_mut().push(error)
        }));
        let lock = std::fs::File::options()
            .write(true)
            .open(dir.join("user.json.lock"))
            .unwrap();
        let catalog = crate::ui::watch_tests::index("202710", 4).catalog;
        let add = || watch_section(shell, "202710", &catalog.sections[0], "Example");

        lock.lock().unwrap();
        add();
        assert!(watches().is_empty());
        lock.unlock().unwrap();
        add();
        let id = watches()[0].id();
        set_waitlist(shell, &id, true);
        assert_eq!(errors.borrow().len(), 1);
        let watched = watches();
        assert!(watched[0].notify_on_waitlist);
        assert_eq!(on_disk(), watched);

        lock.lock().unwrap();
        set_waitlist(shell, &id, false);
        assert_eq!(watches(), watched);
        remove_watch(shell, &id);
        assert_eq!(watches(), watched);
        lock.unlock().unwrap();
        assert_eq!(on_disk(), watched);
        assert_eq!(errors.borrow().len(), 3);
        assert!(errors.borrow().iter().all(|e| e.contains("Timed out")));

        remove_watch(shell, &id);
        assert!(watches().is_empty());
        assert!(on_disk().is_empty());
        assert_eq!(errors.borrow().len(), 3);
    }

    fn damaged_file_opens_read_only_until_repaired(app: &adw::Application, dir: &std::path::Path) {
        let path = dir.join("user.json");
        let mut data = store::load_user_checked(dir).unwrap();
        data.watchlist.push(WatchItem {
            term_code: "202710".into(),
            ..WatchItem::seed(&crate::ui::watch_tests::index("202710", 4).catalog.sections[0])
        });
        let mut file = serde_json::to_value(&data).unwrap();
        let repaired = serde_json::to_vec_pretty(&file).unwrap();
        file["watchlist"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({}));
        let damaged = serde_json::to_vec_pretty(&file).unwrap();
        std::fs::write(&path, &damaged).unwrap();

        let shell = present(app, None, true).unwrap();
        let shown = || shell.borrow().state.borrow().data.clone();
        let banner = shell.borrow().recovery.clone();
        assert!(banner.is_revealed());
        assert!(banner.title().contains("invalid watchlist"));
        assert_eq!(shown().plans, data.plans);
        assert_eq!(shown().watchlist, data.watchlist);
        let key = CourseKey::parse("CS 3500").unwrap();
        remove_watch(&shell, &data.watchlist[0].id());
        save_course(&shell, "202710", &key);
        // Opening a listed course records a recent, which is skipped here.
        open_course_window(&shell, &CourseKey::parse("CS 3000").unwrap());
        assert_eq!(shown().recents, data.recents);
        assert_eq!(shown().watchlist, data.watchlist);
        assert_eq!(shown().saved, data.saved);
        assert_eq!(std::fs::read(&path).unwrap(), damaged);

        std::fs::write(&path, repaired).unwrap();
        banner.emit_by_name::<()>("button-clicked", &[]);
        assert!(!banner.is_revealed());
        remove_watch(&shell, &data.watchlist[0].id());
        assert!(store::load_user_checked(dir).unwrap().watchlist.is_empty());
    }

    #[test]
    fn lost_worker_reply_ends_loading_and_allows_retry() {
        let mut book = course_page::LookupBook::new();
        let key = CourseKey::parse("CS 3500").unwrap();
        let term = "202710";
        let ticket = book.begin(term, &key).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(poll_lookup(&rx).is_none());

        // Unwinding a lookup drops the job's only sender.
        drop(tx);
        let result = poll_lookup(&rx).expect("a disconnected channel must stop the timer");
        book.finish(&ticket, term, true, result);
        assert_eq!(
            book.state(term, &key),
            Some(&course_page::PageState::Failed(
                course_page::LOOKUP_LOST_MESSAGE.into()
            ))
        );

        assert!(book.forget_failed(term, &key));
        let retry = book.begin(term, &key).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(None)).unwrap();
        book.finish(&retry, term, true, poll_lookup(&rx).unwrap());
        assert_eq!(
            book.state(term, &key),
            Some(&course_page::PageState::NotListed)
        );
    }
}
