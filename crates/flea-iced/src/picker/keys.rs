// The chooser's keyboard: Escape unwinds and then refuses, Tab walks the ring ui/picker.qml stepFocus
// builds, and each stop answers its own keys, the list taking what keys.toml binds for the listing,
// Ctrl+N, and every other printable key as the filter's query (2026-11-11).
use super::app::{Focus, PMsg, Picking, SAVE_ID};
use crate::searchkeys::printable;
use iced::keyboard::{self, key::Named, Key};
use iced::widget::operation;
use iced::Task;

impl Picking {
    pub(super) fn key(&mut self, event: keyboard::Event) -> Task<PMsg> {
        let keyboard::Event::KeyPressed { key, modifiers, text, .. } = event else { return Task::none() };
        if self.c.answered {
            return Task::none();
        }
        let named = |n: Named| key == Key::Named(n);
        // The made folder's field, then the filter, and only then the request is refused; a filter
        // cleared from the Filename field hands that field its keyboard back.
        if named(Named::Escape) {
            let effects = self.c.escape();
            let back = if self.focus == Focus::Save && !self.c.answered { operation::focus(iced::widget::Id::new(SAVE_ID)) } else { Task::none() };
            return Task::batch([self.run(effects), back]);
        }
        // The field owns every other key while it is open; Enter reaches it through on_submit.
        if self.c.making.edit.is_some() {
            return Task::none();
        }
        if named(Named::Tab) {
            return self.step_focus(modifiers.shift());
        }
        // The window's own chord for a new folder, from any stop in the ring.
        if modifiers.control() && key == Key::Character("n".into()) {
            return self.tool(super::tools::Tool::NewFolder);
        }
        // QueryLine.printable types into the filter, Space aside, which still marks as it does on
        // the window's results; the Filename field has captured its own keys before this.
        if self.focus == Focus::List {
            if let Some(t) = printable(text.as_deref(), modifiers).filter(|t| t != " ") {
                self.c.query_typed(&t);
                return self.run(vec![]);
            }
            if named(Named::Backspace) && self.c.query.open {
                self.c.query_backspace();
                return self.run(vec![]);
            }
        }
        let effects = match self.focus {
            Focus::Rail => {
                let last = self.places.len().saturating_sub(1);
                if named(Named::ArrowDown) {
                    self.rail_cursor = (self.rail_cursor + 1).min(last);
                } else if named(Named::ArrowUp) {
                    self.rail_cursor = self.rail_cursor.saturating_sub(1);
                } else if named(Named::Enter) || named(Named::ArrowRight) || named(Named::Space) {
                    return self.choose_place(self.rail_cursor);
                }
                vec![]
            }
            Focus::KeepFile if named(Named::Enter) || named(Named::Space) => self.c.cancel(),
            Focus::UseLocation if named(Named::Enter) || named(Named::Space) => self.c.accept(true),
            Focus::List if modifiers.control() && key == Key::Character("h".into()) => self.c.toggle_hidden(),
            Focus::List if modifiers.is_empty() || modifiers == keyboard::Modifiers::SHIFT => {
                let cursor = self.c.cursor;
                // A query that matched nothing leaves the cursor on a row nobody can see.
                let shown = self.c.view_of(cursor).is_some();
                if named(Named::ArrowDown) {
                    self.c.move_cursor(1);
                    vec![]
                } else if named(Named::ArrowUp) {
                    self.c.move_cursor(-1);
                    vec![]
                } else if named(Named::Space) && modifiers.is_empty() && shown {
                    self.c.toggle_mark(cursor)
                } else if named(Named::Enter) {
                    if shown { self.c.activate(cursor) } else { self.c.accept(false) }
                } else if named(Named::ArrowRight) && shown {
                    self.c.enter(cursor)
                } else if named(Named::ArrowLeft) {
                    self.c.go_up()
                } else {
                    vec![]
                }
            }
            _ => vec![],
        };
        self.run(effects)
    }

    fn step_focus(&mut self, back: bool) -> Task<PMsg> {
        let mut ring = vec![Focus::Rail, Focus::List];
        if self.c.req.saving() {
            ring.push(Focus::Save);
            if self.c.save_collision() {
                ring.extend([Focus::KeepFile, Focus::UseLocation]);
            }
        }
        let at = ring.iter().position(|f| *f == self.focus).unwrap_or(1);
        let n = ring.len();
        self.focus = ring[if back { (at + n - 1) % n } else { (at + 1) % n }];
        // Focusing an id nothing carries is how every field gives the keyboard back.
        operation::focus(iced::widget::Id::new(if self.focus == Focus::Save { SAVE_ID } else { "none" }))
    }
}
