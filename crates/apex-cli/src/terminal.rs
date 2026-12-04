use crate::{
    commands::catalog,
    controller::choice,
    state::mention,
    state::{Action, AppState, Menu},
};
use crossterm::{
    cursor::Show,
    event::{Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::io;
pub struct Guard;
impl Guard {
    pub fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let guard = Self;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            crossterm::event::EnableBracketedPaste,
            crossterm::event::EnableMouseCapture
        )?;
        execute!(
            io::stdout(),
            crossterm::event::PushKeyboardEnhancementFlags(
                crossterm::event::KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
            )
        )?;
        Ok(guard)
    }
    pub fn restore() {
        let _ = execute!(
            io::stdout(),
            crossterm::event::PopKeyboardEnhancementFlags,
            crossterm::event::DisableMouseCapture,
            crossterm::event::DisableBracketedPaste,
            Show,
            LeaveAlternateScreen
        );
        let _ = disable_raw_mode();
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        Self::restore();
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Intent {
    Clipboard,
    None,
    Quit,
    Submit,
    Activate,
    Stop,
    Welcome,
    Threads,
    Requests,
    ProgressSelect(u64),
    WelcomeUp,
    WelcomeDown,
    WelcomeOpen,
    Panel(crate::settings::PanelIntent),
    /// A key on the approval card.
    Card(crate::approval_card::CardIntent),
}
pub fn handle_event(s: &mut AppState, event: Event) -> Intent {
    match event {
        // Never let a paste land behind the card or diff view unseen.
        Event::Paste(_) if s.card.is_some() || s.diff.is_some() => Intent::None,
        Event::Paste(text) => {
            s.menu = None;
            s.editor.insert(&text);
            completion(s);
            Intent::None
        }
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            if s.progress_open {
                match key.code {
                    KeyCode::Esc => { s.progress_request=s.progress_request.wrapping_add(1);s.progress_open=false; s.progress_detail=None; return Intent::None; },
                    KeyCode::Up => { s.progress_selected=s.progress_selected.saturating_sub(1);s.progress_detail_request=s.progress_detail_request.wrapping_add(1);s.progress_detail=None;s.progress_scroll=0; return Intent::None; },
                    KeyCode::Down => { s.progress_selected=(s.progress_selected+1).min(s.progress_rows.len().saturating_sub(1));s.progress_detail_request=s.progress_detail_request.wrapping_add(1);s.progress_detail=None;s.progress_scroll=0; return Intent::None; },
                    KeyCode::PageUp => { s.progress_scroll=s.progress_scroll.saturating_sub(8); return Intent::None; },
                    KeyCode::PageDown => { s.progress_scroll=s.progress_scroll.saturating_add(8); return Intent::None; },
                    KeyCode::Enter => { if s.progress_detail.is_some() { s.progress_tools_expanded=!s.progress_tools_expanded; return Intent::None; } if let Some(row)=s.progress_rows.get(s.progress_selected) { s.progress_detail_request=s.progress_detail_request.wrapping_add(1);s.progress_tools_expanded=false; if row["reply"].is_object() { s.progress_detail=Some(row["reply"].clone()); return Intent::None; } s.progress_detail=Some(row.clone()); return Intent::ProgressSelect(row["seq"].as_u64().unwrap_or(0)); } return Intent::None; },
                    _ => return Intent::None,
                }
            }
            if s.diff.is_some() {
                if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                    return Intent::Quit;
                }
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        s.diff = None;
                        return Intent::None;
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        if let Some(diff) = s.diff.as_mut() {
                            diff.scroll = diff.scroll.saturating_sub(1);
                        }
                        return Intent::None;
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if let Some(diff) = s.diff.as_mut() {
                            diff.scroll = diff.scroll.saturating_add(1);
                        }
                        return Intent::None;
                    }
                    KeyCode::PageUp => {
                        if let Some(diff) = s.diff.as_mut() {
                            diff.scroll = diff.scroll.saturating_sub(10);
                        }
                        return Intent::None;
                    }
                    KeyCode::PageDown => {
                        if let Some(diff) = s.diff.as_mut() {
                            diff.scroll = diff.scroll.saturating_add(10);
                        }
                        return Intent::None;
                    }
                    KeyCode::Home => {
                        if let Some(diff) = s.diff.as_mut() {
                            diff.scroll = 0;
                        }
                        return Intent::None;
                    }
                    _ => return Intent::None,
                }
            }
            // Capture ownership before a settings handler can close itself.
            let composer_context = s.menu.is_none()
                && s.settings.is_none()
                && s.card.is_none()
                && s.diff.is_none()
                && !s.answering
                && s.agent_wizard.is_none()
                && !s.workspace_prompt
                && s.setup.is_none();
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                return Intent::Quit;
            }
            // ⇧Tab comes before the / and @ menus. Some terminals send Tab+Shift.
            if key.code == KeyCode::BackTab
                || (key.code == KeyCode::Tab && key.modifiers.contains(KeyModifiers::SHIFT))
            {
                s.menu = None;
                s.card = None;
                crate::settings::toggle(s);
                return Intent::Panel(crate::settings::PanelIntent::None);
            }
            // While open, the panel owns arrows, Tab, Enter and Esc (Esc never
            // stops agents here). A menu opened from it (the model list) is on top.
            if s.settings.is_some() {
                if s.menu.is_some() {
                    // Esc in the model list goes back to the panel, never stops work.
                    if key.code == KeyCode::Esc {
                        s.menu = None;
                        return Intent::Panel(crate::settings::PanelIntent::None);
                    }
                } else if let Some(intent) = crate::settings::handle_key(s, key.code) {
                    return Intent::Panel(intent);
                }
            }
            // The approval card owns every key except the global ones below
            // it (F-keys, PageUp/PageDown), so typing can't reach the composer
            // and Enter can't approve or reject.
            if s.card.is_some()
                && !matches!(
                    key.code,
                    KeyCode::F(_) | KeyCode::PageUp | KeyCode::PageDown
                )
            {
                return Intent::Card(crate::approval_card::handle_key(s, key.code));
            }
            if (key.code == KeyCode::Enter
                && key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT))
                || (key.code == KeyCode::Char('j') && key.modifiers.contains(KeyModifiers::CONTROL))
            {
                s.menu = None;
                s.editor.insert("\n");
                return Intent::None;
            }
            match key.code {
                KeyCode::Esc => {
                    // An open menu (including the self-opening requests list)
                    // takes Esc first; only a bare Esc stops work.
                    if s.menu.take().is_some() {
                        return Intent::None;
                    }
                    return Intent::Stop;
                }
                KeyCode::F(1) => return Intent::Welcome,
                KeyCode::F(2) => return Intent::Requests,
                KeyCode::F(3) => return Intent::Threads,
                KeyCode::F(4) => {
                    s.view = 3;
                    return Intent::None;
                }
                KeyCode::PageUp => {
                    s.history.borrow_mut().up(10);
                    return Intent::None;
                }
                KeyCode::PageDown => {
                    s.history.borrow_mut().down(10);
                    return Intent::None;
                }
                _ => {}
            }
            if key.code == KeyCode::Char('v') && key.modifiers.contains(KeyModifiers::CONTROL) {
                return if composer_context {
                    Intent::Clipboard
                } else {
                    Intent::None
                };
            }
            if let Some(menu) = s.menu.as_mut() {
                match key.code {
                    KeyCode::Up => {
                        menu.selected = if menu.selected == 0 {
                            menu.choices.len().saturating_sub(1)
                        } else {
                            menu.selected - 1
                        };
                        return Intent::None;
                    }
                    KeyCode::Down => {
                        menu.selected = (menu.selected + 1) % menu.choices.len().max(1);
                        return Intent::None;
                    }
                    KeyCode::Enter | KeyCode::Tab => return Intent::Activate,
                    _ => {
                        if !menu.completion {
                            s.menu = None;
                        }
                    }
                }
            } else if s.view == 0 && s.editor.text.is_empty() {
                match key.code {
                    KeyCode::Up => return Intent::WelcomeUp,
                    KeyCode::Down => return Intent::WelcomeDown,
                    KeyCode::Enter => return Intent::WelcomeOpen,
                    _ => {}
                }
            }
            match key.code {
                KeyCode::Enter => {
                    return if s.editor.text.trim().is_empty()
                        && (!composer_context
                            || s.composition.queue(s.selected.as_deref()).is_empty())
                    {
                        Intent::None
                    } else {
                        Intent::Submit
                    }
                }
                KeyCode::Up => {
                    if !s.editor.up() && composer_context {
                        s.input_history.previous(&mut s.editor);
                    }
                    return Intent::None;
                }
                KeyCode::Down => {
                    if !s.editor.down() && composer_context {
                        s.input_history.next(&mut s.editor);
                    }
                    return Intent::None;
                }
                KeyCode::Left => s.editor.left(),
                KeyCode::Right => s.editor.right(),
                KeyCode::Home => s.editor.home(),
                KeyCode::End => s.editor.end(),
                KeyCode::Backspace => s.editor.backspace(),
                KeyCode::Delete => s.editor.delete(),
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    s.editor.insert(&c.to_string())
                }
                _ => return Intent::None,
            }
            completion(s);
            Intent::None
        }
        _ => Intent::None,
    }
}
pub fn completion(s: &mut AppState) {
    if s.answering || s.agent_wizard.is_some() || s.workspace_prompt {
        s.menu = None;
        return;
    }
    let before = &s.editor.text[..s.editor.cursor];
    let command = before
        .strip_prefix('/')
        .filter(|_| !before.starts_with("//") && !before.contains('\n'));
    if let Some(query) = command {
        let choices = catalog()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.key.starts_with(&query.to_lowercase()))
            .map(|r| {
                let action = if r.argument_mode == "none"
                    || matches!(
                        r.key.as_str(),
                        "threads"
                            | "add"
                            | "remove"
                            | "model"
                            | "access"
                            | "help"
                            | "new"
                            | "login"
                            | "agents create"
                            | "agents saved"
                            | "agents edit"
                            | "agents import"
                    ) {
                    Action::Submit(format!("/{}", r.key))
                } else {
                    Action::Insert(format!("/{} ", r.key))
                };
                choice(r.label, r.detail, action)
            })
            .collect::<Vec<_>>();
        s.menu = if choices.is_empty() {
            None
        } else {
            Some(Menu {
                title: "Commands".into(),
                choices,
                selected: 0,
                completion: true,
            })
        };
        return;
    }
    let word = before.rsplit(char::is_whitespace).next().unwrap_or("");
    if let Some(query) = word.strip_prefix('@') {
        let mut choices = s
            .members()
            .iter()
            .map(|p| {
                (
                    format!("@{}", mention(p)),
                    p["display_name"].as_str().unwrap_or("Agent").to_string(),
                )
            })
            .collect::<Vec<_>>();
        choices.push(("@all".into(), "Everyone answers".into()));
        let choices = choices
            .into_iter()
            .filter(|(label, _)| label[1..].starts_with(&query.to_lowercase()))
            .map(|(label, detail)| {
                choice(label.clone(), detail, Action::Insert(format!("{label} ")))
            })
            .collect::<Vec<_>>();
        s.menu = if choices.is_empty() {
            None
        } else {
            Some(Menu {
                title: "Pick an agent".into(),
                choices,
                selected: 0,
                completion: true,
            })
        };
        return;
    }
    s.menu = None;
}
pub fn insert_completion(s: &mut AppState, text: &str) {
    if text.starts_with('@') {
        let before = &s.editor.text[..s.editor.cursor];
        let start = before
            .rfind(char::is_whitespace)
            .map(|n| n + before[n..].chars().next().unwrap().len_utf8())
            .unwrap_or(0);
        s.editor.text.replace_range(start..s.editor.cursor, text);
        s.editor.cursor = start + text.len();
    } else {
        s.editor.text = text.into();
        s.editor.end();
    }
    s.menu = None;
}
