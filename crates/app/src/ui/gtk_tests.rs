//! Widget regressions run in a separate Xvfb session in CI.
use super::*;

#[gtk::test]
#[ignore = "requires a display"]
fn sync_path_only_saves_on_enter_or_leaving_the_row() {
    adw::init().unwrap();
    let saved = Rc::new(RefCell::new(Vec::new()));
    let row = sync_folder_row(None, {
        let saved = saved.clone();
        move |path| saved.borrow_mut().push(path)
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

fn activate(window: &adw::Window) {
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
