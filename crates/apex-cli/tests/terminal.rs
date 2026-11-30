use apex_cli::input::{clean, Editor};
use apex_cli::{
    state::{AppState, Menu},
    terminal::{handle_event, Intent},
};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
#[test]
fn paste_and_modified_enter_never_activate_or_send() {
    let mut state = AppState::default();
    assert!(matches!(
        handle_event(
            &mut state,
            Event::Paste("one\ntwo\n/clear\nfour\nfive".into())
        ),
        Intent::None
    ));
    state.menu = Some(Menu {
        title: "test".into(),
        choices: vec![],
        selected: 0,
        completion: true,
    });
    assert!(matches!(
        handle_event(
            &mut state,
            Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT))
        ),
        Intent::None
    ));
    assert!(state.editor.text.ends_with("five\n"));
    assert!(state.menu.is_none());
    assert!(matches!(
        handle_event(
            &mut state,
            Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        ),
        Intent::Submit
    ));
}
#[test]
fn tiny_and_regular_terminal_layouts_do_not_panic() {
    use ratatui::{backend::TestBackend, Terminal};
    for (w, h) in [(1, 1), (10, 4), (80, 24), (120, 40)] {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut state = AppState::default();
        state.editor.insert("界\ne\u{301}\nlong composer");
        terminal
            .draw(|frame| {
                apex_cli::ui::draw(frame, &state, 0);
            })
            .unwrap();
    }
}
#[test]
fn unicode_edit_and_paste_never_submit() {
    let mut e = Editor::default();
    e.insert("a🦀e\u{301}\n/clear\n");
    assert_eq!(e.text, "a🦀e\u{301}\n/clear\n");
    e.home();
    e.right();
    e.delete();
    assert!(e.text.starts_with("ae"));
    e.end();
    e.backspace();
    assert!(e.text.ends_with("/clear"));
}
#[test]
fn terminal_controls_are_inert() {
    assert_eq!(
        clean("one\x1b]52;c;secret\x07two\x1b[2Jthree\x1b]0;title\x1b\\four\x00"),
        "onetwothreefour"
    );
    assert_eq!(clean("wide 界\ne\u{301}\ttext"), "wide 界\ne\u{301}\ttext");
}
#[test]
fn history_keeps_absolute_row_while_new_stream_rows_arrive() {
    let mut scroll = apex_cli::state::HistoryScroll::default();
    assert_eq!(scroll.start(100), 100);
    scroll.up(10);
    assert_eq!(scroll.start(100), 90);
    assert_eq!(scroll.start(105), 90);
    scroll.down(10);
    assert_eq!(scroll.start(105), 100);
    scroll.down(10);
    assert_eq!(scroll.start(105), 105);
    assert_eq!(scroll.start(110), 110);
}
#[test]
fn composer_wrap_and_caret_share_character_boundaries() {
    let (wrapped, position) = apex_cli::ui::editor_layout("hello long world", 10);
    assert_eq!(wrapped, "hello long\n world");
    assert_eq!(position, (6, 1));
    assert_eq!(apex_cli::ui::visual_position("hello long\n", 10), (0, 1));
    assert_eq!(apex_cli::ui::visual_position("\t", 2), (0, 2));
}
#[test]
fn switching_threads_retains_each_draft_and_questions_never_open_command_completion() {
    let mut state = AppState::default();
    state.select("a".into());
    state.editor.insert("unsent\ntext");
    state.select("b".into());
    assert!(state.editor.text.is_empty());
    state.select("a".into());
    assert_eq!(state.editor.text, "unsent\ntext");
    state.editor.take();
    state.answering = true;
    handle_event(&mut state, Event::Paste("/clear".into()));
    assert!(state.menu.is_none());
}
#[test]
fn welcome_logo_fits_each_terminal_size_and_keeps_threads_visible() {
    use ratatui::{backend::TestBackend, Terminal};
    let screen_text = |w: u16, h: u16| {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        let state = AppState::default();
        terminal
            .draw(|frame| {
                apex_cli::ui::draw(frame, &state, 0);
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..h)
            .map(|y| (0..w).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    // Full: pixel mark plus pixel wordmark, tagline beside the mark.
    let full = screen_text(140, 45);
    assert!(full.contains('▄') && full.contains('▀'));
    assert!(full.contains("Your agents. One workspace."));
    assert!(!full.contains("A P E X"));
    assert!(full.contains("Recent threads") && full.contains("/ for commands"));
    // Compact: small mark with the name as text.
    let compact = screen_text(80, 30);
    assert!(compact.contains("A P E X   D E C K"));
    assert!(compact.contains("Recent threads") && compact.contains("/ for commands"));
    // Short or narrow: one line, so the thread list is never pushed off screen.
    for (w, h) in [(80, 24), (40, 30)] {
        let small = screen_text(w, h);
        assert!(small.contains("◆ APEX DECK"));
        assert!(!small.contains('▀'));
        assert!(small.contains("Recent threads") && small.contains("/ for commands"));
    }
}
#[test]
fn esc_closes_an_open_menu_without_stopping_work() {
    // The requests list opens by itself; Esc dismisses it and must never
    // also stop the agent that is waiting on it.
    let mut state = AppState::default();
    state.menu = Some(Menu {
        title: "Pending requests".into(),
        choices: vec![],
        selected: 0,
        completion: false,
    });
    let esc = || Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(matches!(handle_event(&mut state, esc()), Intent::None));
    assert!(state.menu.is_none());
    // With nothing open, Esc still stops current-thread work.
    assert!(matches!(handle_event(&mut state, esc()), Intent::Stop));
}

#[test]
fn arrows_move_between_unicode_lines_before_recalling_history() {
    let mut state = AppState::default();
    state.view = 1;
    state.editor.insert("界ab\n🦀éz\nlast");
    state.editor.cursor = "界ab\n🦀é".len();
    let arrow = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
    assert_eq!(handle_event(&mut state, arrow(KeyCode::Up)), Intent::None);
    assert_eq!(state.editor.cursor, "界a".len());
    assert_eq!(handle_event(&mut state, arrow(KeyCode::Down)), Intent::None);
    assert_eq!(state.editor.cursor, "界ab\n🦀é".len());
    assert_eq!(handle_event(&mut state, arrow(KeyCode::Down)), Intent::None);
    assert_eq!(state.editor.cursor, "界ab\n🦀éz\nla".len());
    assert_eq!(state.editor.text, "界ab\n🦀éz\nlast");
}

#[test]
fn clipboard_shortcut_belongs_only_to_the_unobscured_composer() {
    let paste = || Event::Key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL));
    let mut state = AppState::default();
    state.view = 1;
    assert_eq!(
        format!("{:?}", handle_event(&mut state, paste())),
        "Clipboard"
    );
    for mode in [
        "answer",
        "workspace",
        "setup",
        "wizard",
        "menu",
        "settings",
        "card",
    ] {
        let mut state = AppState::default();
        state.view = 1;
        match mode {
            "answer" => state.answering = true,
            "workspace" => state.workspace_prompt = true,
            "setup" => state.setup = Some("login codex".into()),
            "wizard" => {
                state.agent_wizard = Some(apex_cli::agent_setup::Wizard::new("codex".into(), 0))
            }
            "menu" => {
                state.menu = Some(Menu {
                    title: "test".into(),
                    choices: vec![],
                    selected: 0,
                    completion: true,
                })
            }
            "settings" => state.settings = Some(Default::default()),
            "card" => state.card = Some(Default::default()),
            _ => unreachable!(),
        }
        assert_ne!(
            format!("{:?}", handle_event(&mut state, paste())),
            "Clipboard",
            "{mode}"
        );
        assert!(state.editor.text.is_empty(), "{mode}");
    }
}

#[test]
fn approval_card_owns_modified_enter_without_editing_the_hidden_composer() {
    for (code, modifiers) in [
        (KeyCode::Enter, KeyModifiers::SHIFT),
        (KeyCode::Enter, KeyModifiers::ALT),
        (KeyCode::Char('j'), KeyModifiers::CONTROL),
    ] {
        let mut state = AppState::default();
        state.card = Some(Default::default());
        handle_event(&mut state, Event::Key(KeyEvent::new(code, modifiers)));
        assert!(state.editor.text.is_empty(), "{code:?} {modifiers:?}");
    }
}

#[test]
fn diff_view_renders_empty_state_with_and_without_note() {
    use ratatui::{backend::TestBackend, Terminal};
    use serde_json::json;

    let render = |data: serde_json::Value| -> String {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut state = AppState::default();
        state.select("room-1".into());
        state.diff = Some(apex_cli::state::DiffView { data, scroll: Default::default() });
        terminal
            .draw(|frame| {
                apex_cli::ui::draw(frame, &state, 0);
            })
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        (0..24)
            .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };

    let empty = render(json!({ "files": [], "note": null }));
    assert!(empty.contains("No changes"), "expected empty state:\n{empty}");
    assert!(!empty.contains("Note:"), "unexpected note:\n{empty}");

    let empty_with_note = render(json!({
        "files": [],
        "note": "This folder isn't a git repository."
    }));
    assert!(
        empty_with_note.contains("No changes"),
        "expected empty state with note:\n{empty_with_note}"
    );
    assert!(
        empty_with_note.contains("This folder isn't a git repository."),
        "expected note to be shown:\n{empty_with_note}"
    );
}

#[test]
fn diff_view_renders_patch_scrolls_and_closes_without_leaking_keys() {
    use ratatui::{backend::TestBackend, Terminal};
    use serde_json::json;

    let mut state = AppState::default();
    state.select("room-1".into());
    state.diff = Some(apex_cli::state::DiffView {
        data: json!({
            "files": [
                {
                    "path": "src/lib.rs",
                    "added": 2,
                    "removed": 1,
                    "patch": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -10,2 +10,3 @@\n keep\n-old_line\n+new_line\n+extra_line\n",
                    "by": ["forge"]
                }
            ],
            "note": "Tracked from thread start."
        }),
        scroll: Default::default(),
    });

    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| {
            apex_cli::ui::draw(frame, &state, 0);
        })
        .unwrap();
    let buffer = terminal.backend().buffer().clone();
    let text = (0..24)
        .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("src/lib.rs"), "{text}");
    assert!(text.contains("+2"), "{text}");
    assert!(text.contains("−1"), "{text}");
    assert!(text.contains("Tracked from thread start."), "{text}");
    assert!(text.contains("new_line"), "{text}");
    assert!(text.contains("old_line"), "{text}");

    // At the bottom, a single Up must immediately reveal the preceding row.
    let mut short = Terminal::new(TestBackend::new(80, 3)).unwrap();
    state.diff.as_ref().unwrap().scroll.set(usize::MAX);
    short.draw(|frame| { apex_cli::ui::draw(frame, &state, 0); }).unwrap();
    let bottom = short.backend().buffer().clone();
    assert!(state.diff.as_ref().unwrap().scroll.get() < usize::MAX);
    handle_event(&mut state, Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)));
    short.draw(|frame| { apex_cli::ui::draw(frame, &state, 0); }).unwrap();
    assert_ne!(short.backend().buffer(), &bottom);
    handle_event(&mut state, Event::Key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE)));

    // Scrolling and paste stay inside the read-only diff view.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    assert_eq!(state.diff.as_ref().unwrap().scroll.get(), 1);
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)),
    );
    assert_eq!(state.diff.as_ref().unwrap().scroll.get(), 11);
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
    );
    assert_eq!(state.diff.as_ref().unwrap().scroll.get(), 10);
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE)),
    );
    assert_eq!(state.diff.as_ref().unwrap().scroll.get(), 0);
    handle_event(&mut state, Event::Paste("should not leak".into()));
    assert!(state.editor.text.is_empty());

    // Esc closes the diff view without stopping work.
    assert_eq!(
        handle_event(
            &mut state,
            Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        ),
        Intent::None
    );
    assert!(state.diff.is_none());
}
