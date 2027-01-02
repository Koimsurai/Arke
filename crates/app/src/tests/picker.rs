// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for the window another program asks for files through (`crate::picker`, #2109): what
//! a click, Enter and Esc do in its three modes, and that it always answers.

use gpui::Modifiers;

use super::kit::{draw, drawn, in_w, key, p, refresh, settle};
use super::screen::Screen;
use super::*;
use crate::picker::{self, Answer, Choice, Filter, Mode, Outcome, Picker, Request};

const OPEN: Mode = Mode::Open { several: false };
const FOLDER: Mode = Mode::Folder {
    several: false,
    names: Vec::new(),
};

fn save(name: &str) -> Mode {
    Mode::Save {
        name: name.into(),
        extension: None,
        confirm_replace: true,
    }
}

pub(super) fn request(mode: Mode) -> Request {
    Request {
        mode,
        app: "org.example.App".into(),
        title: None,
        parent: None,
        folder: Some(p(r"C:\w")),
        filters: Vec::new(),
        filter: 0,
        choices: Vec::new(),
        accept: None,
    }
}

fn filter(name: &str, patterns: &[&str]) -> Filter {
    Filter {
        name: name.into(),
        patterns: patterns.iter().map(|pattern| (*pattern).into()).collect(),
        mime: Vec::new(),
    }
}

/// `C:\w`: a folder with a file in it, a zip, a picture and two texts.
fn files() -> Arc<FakeFs> {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\w",
        vec![
            dir("sub"),
            file("a.txt", 10),
            file("b.txt", 20),
            file("c.png", 30),
            file("d.zip", 40),
        ],
    );
    fs.insert_dir(in_w("sub"), vec![file("inner.txt", 1)]);
    fs
}

pub(super) struct Shown<'a> {
    view: Entity<Explorer>,
    answer: picker::Answers,
    /// The program's end: dropped, it is gone.
    program: Option<flume::Sender<()>>,
    pub(super) cx: &'a mut VisualTestContext,
}

/// Asks for files as a program does.
fn ask(cx: &mut TestAppContext, services: Services, request: Request) -> picker::Asking {
    cx.update(|cx| {
        let queue = picker::serve(services, cx);
        picker::ask(&queue, request, None).expect("Arke isn't quitting")
    })
}

/// Opens a picker for `request` and waits for its list.
pub(super) fn show(cx: &mut TestAppContext, fs: Arc<FakeFs>, request: Request) -> Shown<'_> {
    arke_core::fs::mark_ui_thread();
    rust_i18n::set_locale("en");
    cx.executor().allow_parking();
    cx.update(crate::commands::bind_defaults);
    let services = Services {
        fs,
        shell: Arc::new(FakeShell::default()),
        remotes: crate::remote_shell::test_remotes(),
    };
    let asking = ask(cx, services, request);
    for _ in 0..2000 {
        cx.run_until_parked();
        if !cx.windows().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let window = *cx.windows().first().expect("a picker opens");
    let window = window.downcast::<Picker>().expect("the picker's window");
    let picker = window.root(cx).expect("the picker");
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    let view = picker.read_with(cx, |picker, _| picker.view.clone());
    super::kit::wait(cx, "the folder", |cx| {
        view.read_with(cx, |view, _| {
            view.display_path().is_some() && !names(view).is_empty()
        })
    });
    settle(cx);
    drop(picker);
    super::screen::connect(cx);
    Shown {
        view,
        answer: asking.answers,
        program: Some(asking.wanted),
        cx,
    }
}

impl Shown<'_> {
    fn row(&mut self, name: &str) -> gpui::Point<gpui::Pixels> {
        let ix = (self.view)
            .read_with(self.cx, |view, _| {
                names(view).iter().position(|n| n == name)
            })
            .unwrap_or_else(|| panic!("{name} is listed"));
        let selector: &'static str = format!("row-{ix}").leak();
        super::kit::bounds(self.cx, selector).center()
    }

    fn click(&mut self, name: &str) {
        self.click_with(name, Modifiers::none());
    }

    fn click_with(&mut self, name: &str, modifiers: Modifiers) {
        let at = self.row(name);
        self.cx.simulate_click(at, modifiers);
        settle(self.cx);
    }

    fn double_click(&mut self, name: &str) {
        let at = self.row(name);
        for click_count in 1..=2 {
            let button = gpui::MouseButton::Left;
            let modifiers = Modifiers::none();
            self.cx.simulate_event(gpui::MouseDownEvent {
                position: at,
                modifiers,
                button,
                click_count,
                first_mouse: false,
            });
            // The window goes with the second one.
            if !self.cx.cx.windows().is_empty() {
                self.cx.simulate_event(gpui::MouseUpEvent {
                    position: at,
                    modifiers,
                    button,
                    click_count,
                });
            }
        }
        self.cx.run_until_parked();
    }

    fn press(&mut self, selector: &'static str) {
        click_drawn(self.cx, selector);
        self.cx.run_until_parked();
    }

    fn folder(&mut self) -> Option<PathBuf> {
        self.view.read_with(self.cx, |view, _| {
            view.display_path().map(Path::to_path_buf)
        })
    }

    fn wait_for_folder(&mut self, path: &Path) {
        let view = self.view.clone();
        super::kit::wait(self.cx, "the folder", |cx| {
            view.read_with(cx, |view, _| view.current_path() == Some(path))
        });
        settle(self.cx);
    }

    fn name(&mut self) -> String {
        let screen = Screen::read(self.cx);
        let field = screen.with_role("TextInput").find(|n| n.label() == "Name");
        let field = field.expect("a name is asked for");
        let runs = field.descendants();
        let text = runs.iter().find(|n| n.role() == "TextRun");
        text.map_or_default(|run| run.value().to_owned())
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        settle(self.cx);
    }

    /// The answer, once it came.
    fn outcome(&mut self) -> Outcome {
        let mut got = None;
        let answer = self.answer.clone();
        super::kit::wait(self.cx, "the answer", |_| {
            got = answer.try_recv().ok().map(|(outcome, _)| outcome);
            got.is_some()
        });
        got.expect("waited for")
    }

    fn paths(&mut self) -> Vec<PathBuf> {
        match self.outcome() {
            Outcome::Chosen(Answer { paths, .. }) => paths,
            other => panic!("{other:?}"),
        }
    }

    fn unanswered(&self) -> bool {
        self.answer.is_empty() && !self.answer.is_disconnected()
    }
}

#[gpui::test]
fn hidden_files_stay_hidden_in_the_first_window(cx: &mut TestAppContext) {
    let fs = files();
    fs.insert_dir(r"C:\w", vec![file(".hidden", 1)]);
    cx.update(|cx| {
        let store = crate::settings::SettingsStore::global(cx);
        store.update(cx, |store, cx| {
            store.update(|s| s.hide_dotfiles = true, cx);
            // As when the file was read: on Linux they are hidden as built, which changes nothing.
            store.mark_loaded(cx);
        });
    });
    let shown = show(cx, fs, request(OPEN));
    let listed = shown.view.read_with(shown.cx, |view, _| names(view));
    assert_eq!(listed, ["sub", "a.txt", "b.txt", "c.png", "d.zip"]);
}

#[gpui::test]
fn a_click_selects_and_the_button_sends(cx: &mut TestAppContext) {
    super::kit::single_click(true, cx);
    let mut shown = show(cx, files(), request(OPEN));
    // Nothing is chosen: the button does nothing.
    shown.press("picker-ok");
    assert!(shown.unanswered());
    // One click selects, whatever "a single click opens" says.
    shown.click("b.txt");
    assert!(shown.unanswered());
    shown.press("picker-ok");
    assert_eq!(shown.paths(), [in_w("b.txt")]);
}

#[gpui::test]
fn a_double_click_enters_a_folder_and_sends_a_file(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(OPEN));
    shown.double_click("sub");
    shown.wait_for_folder(&in_w("sub"));
    assert!(shown.unanswered());
    shown.double_click("inner.txt");
    assert_eq!(shown.paths(), [in_w("sub").join("inner.txt")]);
}

#[gpui::test]
fn an_archive_is_a_file(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(OPEN));
    shown.double_click("d.zip");
    assert_eq!(shown.paths(), [in_w("d.zip")]);
}

#[gpui::test]
fn several_are_sent_together_only_where_asked_for(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(Mode::Open { several: true }));
    shown.click("a.txt");
    shown.click_with("c.png", Modifiers::control());
    shown.press("picker-ok");
    assert_eq!(shown.paths(), [in_w("a.txt"), in_w("c.png")]);
}

#[gpui::test]
fn one_is_sent_where_one_is_asked_for(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(OPEN));
    shown.click("a.txt");
    shown.click_with("c.png", Modifiers::control());
    shown.press("picker-ok");
    assert_eq!(shown.paths().len(), 1);
}

#[gpui::test]
fn a_folder_is_the_one_selected_or_else_the_one_shown(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(FOLDER));
    // Files are there, but can't be chosen.
    let listed = shown.view.read_with(shown.cx, |view, _| names(view));
    assert!(listed.contains(&"a.txt".to_owned()), "{listed:?}");
    shown.click("a.txt");
    shown.press("picker-ok");
    assert_eq!(shown.paths(), [p(r"C:\w")]);
}

#[gpui::test]
fn a_folder_selected_is_chosen_without_entering_it(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(FOLDER));
    shown.click("sub");
    shown.press("picker-ok");
    assert_eq!(shown.paths(), [in_w("sub")]);
}

#[gpui::test]
fn files_for_a_folder_come_back_in_it_under_free_names(cx: &mut TestAppContext) {
    let names = vec![p("a.txt"), p("new.txt")];
    let mode = Mode::Folder {
        several: false,
        names,
    };
    let mut shown = show(cx, files(), request(mode));
    shown.press("picker-ok");
    assert_eq!(shown.paths(), [in_w("a (2).txt"), in_w("new.txt")]);
}

#[gpui::test]
fn the_types_hide_the_other_files(cx: &mut TestAppContext) {
    let mut wanted = request(OPEN);
    wanted.filters = vec![filter("Texts", &["*.txt"]), filter("All", &["*"])];
    let mut shown = show(cx, files(), wanted);
    let listed = shown.view.read_with(shown.cx, |view, _| names(view));
    assert_eq!(listed, ["sub", "a.txt", "b.txt"]);
    shown.press("picker-type");
    refresh(shown.cx);
    shown.press("picker-option-1");
    let view = shown.view.clone();
    super::kit::wait(shown.cx, "all files", |cx| {
        view.read_with(cx, |view, _| names(view).len() == 5)
    });
    shown.click("c.png");
    shown.press("picker-ok");
    let Outcome::Chosen(answer) = shown.outcome() else {
        panic!("chosen");
    };
    assert_eq!(answer.filter, Some(1));
}

#[gpui::test]
fn a_name_is_typed_and_saved_with_the_types_extension(cx: &mut TestAppContext) {
    let mut wanted = request(save("notes.txt"));
    wanted.filters = vec![filter("Text", &["*.txt"]), filter("Markdown", &["*.md"])];
    let mut shown = show(cx, files(), wanted);
    // The cursor is in the name, with all but the extension selected.
    shown.type_text("plan");
    assert_eq!(shown.name(), "plan.txt");
    // Another type changes it.
    shown.press("picker-type");
    refresh(shown.cx);
    shown.press("picker-option-1");
    assert_eq!(shown.name(), "plan.md");
    shown.press("picker-ok");
    assert_eq!(shown.paths(), [in_w("plan.md")]);
}

#[gpui::test]
fn a_taken_name_keeps_both_by_default(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(save("a.txt")));
    super::kit::press(shown.cx, "enter");
    super::kit::draw_until(shown.cx, "the question", |cx| drawn(cx, "picker-question"));
    // The safest answer has the keyboard.
    super::kit::press(shown.cx, "enter");
    assert_eq!(shown.paths(), [in_w("a (2).txt")]);
}

#[gpui::test]
fn esc_leaves_the_question_about_a_taken_name(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(save("a.txt")));
    super::kit::press(shown.cx, "enter");
    super::kit::draw_until(shown.cx, "the question", |cx| drawn(cx, "picker-question"));
    assert!(shown.unanswered());
    // Esc goes back to the name; the window stays.
    super::kit::press(shown.cx, "escape");
    refresh(shown.cx);
    assert!(!drawn(shown.cx, "picker-question"));
    assert!(shown.unanswered());
    super::kit::press(shown.cx, "enter");
    super::kit::draw_until(shown.cx, "the question", |cx| drawn(cx, "picker-question"));
    super::kit::press(shown.cx, "enter");
    assert_eq!(shown.paths(), [in_w("a (2).txt")]);
}

#[gpui::test]
fn a_taken_name_can_be_replaced(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(save("a.txt")));
    key(shown.cx, "enter");
    super::kit::draw_until(shown.cx, "the question", |cx| drawn(cx, "picker-question"));
    shown.press("picker-replace");
    assert_eq!(shown.paths(), [in_w("a.txt")]);
}

#[gpui::test]
fn a_taken_name_is_not_asked_about_where_the_program_does(cx: &mut TestAppContext) {
    let mode = Mode::Save {
        name: "a.txt".into(),
        extension: None,
        confirm_replace: false,
    };
    let mut shown = show(cx, files(), request(mode));
    shown.cx.simulate_keystrokes("enter");
    assert_eq!(shown.paths(), [in_w("a.txt")]);
}

#[gpui::test]
fn a_file_clicked_gives_its_name_and_the_own_one_comes_back(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(save("mine.txt")));
    shown.click("b.txt");
    assert_eq!(shown.name(), "b.txt");
    shown.press("picker-restore");
    assert_eq!(shown.name(), "mine.txt");
}

#[gpui::test]
fn a_folder_selected_is_opened_before_anything_is_saved(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(save("mine.txt")));
    shown.click("sub");
    shown.press("picker-ok");
    shown.wait_for_folder(&in_w("sub"));
    assert!(shown.unanswered());
    // The cursor is in the name again.
    shown.cx.simulate_keystrokes("enter");
    assert_eq!(shown.paths(), [in_w("sub").join("mine.txt")]);
}

#[gpui::test]
fn esc_leaves_the_search_first_and_then_the_window(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(OPEN));
    key(shown.cx, "ctrl-f");
    shown.type_text("b.t");
    key(shown.cx, "escape");
    assert!(shown.unanswered());
    shown.cx.simulate_keystrokes("escape");
    assert_eq!(shown.outcome(), Outcome::Cancelled);
}

#[gpui::test]
fn the_answer_is_cancelled_however_the_window_goes(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(OPEN));
    shown.click("a.txt");
    shown.cx.update(|window, _| window.remove_window());
    assert_eq!(shown.outcome(), Outcome::Cancelled);
}

#[gpui::test]
fn the_window_goes_with_the_program(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(OPEN));
    shown.program = None;
    assert_eq!(shown.outcome(), Outcome::Cancelled);
    assert!(shown.cx.cx.windows().is_empty());
}

#[gpui::test]
fn a_program_gone_before_the_window_gets_none(cx: &mut TestAppContext) {
    arke_core::fs::mark_ui_thread();
    cx.executor().allow_parking();
    let services = Services {
        fs: files(),
        shell: Arc::new(FakeShell::default()),
        remotes: crate::remote_shell::test_remotes(),
    };
    let picker::Asking {
        answers, wanted, ..
    } = ask(cx, services, request(OPEN));
    drop(wanted);
    for _ in 0..2000 {
        cx.run_until_parked();
        if !answers.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(answers.try_recv().unwrap().0, Outcome::Cancelled);
    assert!(cx.windows().is_empty());
}

#[gpui::test]
fn choices_come_back_as_they_were_left(cx: &mut TestAppContext) {
    let mut wanted = request(OPEN);
    let option = |id: &str| (id.to_owned(), id.to_uppercase());
    wanted.choices = vec![
        Choice {
            id: "enc".into(),
            label: "Encoding".into(),
            value: "utf8".into(),
            options: vec![option("utf8"), option("big5")],
        },
        Choice {
            id: "ro".into(),
            label: "Read only".into(),
            value: "false".into(),
            options: Vec::new(),
        },
    ];
    let mut shown = show(cx, files(), wanted);
    shown.press("picker-choice");
    refresh(shown.cx);
    shown.press("picker-option-1");
    shown.click("a.txt");
    shown.press("picker-ok");
    let Outcome::Chosen(answer) = shown.outcome() else {
        panic!("chosen");
    };
    let left = [("enc", "big5"), ("ro", "false")];
    assert_eq!(
        answer.choices,
        left.map(|(id, value)| (id.to_owned(), value.to_owned()))
    );
}

#[gpui::test]
fn several_files_dropped_in_from_another_folder_are_selected_there(cx: &mut TestAppContext) {
    let fs = files();
    let other = p(r"C:\other");
    fs.insert_dir(
        other.clone(),
        vec![file("x.txt", 1), file("y.txt", 1), file("z.txt", 1)],
    );
    let mut shown = show(cx, fs, request(Mode::Open { several: true }));
    let dropped = vec![other.join("x.txt"), other.join("z.txt")];
    let view = shown.view.clone();
    view.update(shown.cx, |view, cx| view.pick_dropped(dropped.clone(), cx));
    shown.wait_for_folder(&other);
    draw(shown.cx);
    shown.press("picker-ok");
    assert_eq!(shown.paths(), dropped);
}

#[gpui::test]
fn nothing_is_deleted_for_good(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(OPEN));
    shown.click("a.txt");
    key(shown.cx, "shift-delete");
    settle(shown.cx);
    assert!(!drawn(shown.cx, "confirm-ok"));
    let there = shown.view.read_with(shown.cx, |view, _| names(view));
    assert!(there.contains(&"a.txt".to_owned()));
    assert_eq!(shown.folder(), Some(p(r"C:\w")));
}

/// Tab goes from the list over the strip, the search, the sidebar and the path bar back to the
/// list, and Shift+Tab the other way.
#[gpui::test]
fn tab_goes_round_the_window(cx: &mut TestAppContext) {
    let mut shown = show(cx, files(), request(OPEN));
    shown.click("a.txt");
    let walk = |shown: &mut Shown<'_>, keys: &'static str| {
        let mut stops = Vec::new();
        while stops.last().is_none_or(|stop| stop != "ListBox") && stops.len() < 12 {
            super::kit::press(shown.cx, keys);
            let screen = Screen::read(shown.cx);
            let at = screen.focus_holder().expect("something has the keyboard");
            stops.push(match at.role() {
                "Button" => at.label().to_owned(),
                role => role.to_owned(),
            });
        }
        stops
    };
    // The search box, the sidebar and the path bar.
    let there = [
        "Cancel",
        "Open",
        "TextInput",
        "Tree",
        "TextInput",
        "ListBox",
    ];
    assert_eq!(walk(&mut shown, "tab"), there);
    let back = [
        "TextInput",
        "Tree",
        "TextInput",
        "Open",
        "Cancel",
        "ListBox",
    ];
    assert_eq!(walk(&mut shown, "shift-tab"), back);
}
