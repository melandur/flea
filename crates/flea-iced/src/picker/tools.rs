// The chooser's two tools of 2026-11-11 as the shell carries them: the chrome's filter and new folder
// buttons, the filter's line under the chrome, and the made folder's name field in its row. The rules
// are filter.rs and mkdir.rs; this draws them and routes their messages.
use super::app::{Focus, PMsg, Picking};
use crate::TEXT_PX;
use iced::widget::{column, container, operation, row, text, text_input, Id};
use iced::{Color, Element, Length, Task};

pub const EDIT_ID: &str = "picker-edit";

#[derive(Debug, Clone)]
pub enum Tool {
    // The chrome's filter button opens the line with nothing typed yet.
    Filter,
    // The chrome's folder-plus button, and Ctrl+N.
    NewFolder,
    Draft(String),
    Commit,
}

fn draft(text: String) -> PMsg {
    PMsg::Tool(Tool::Draft(text))
}

impl Picking {
    pub(super) fn tool(&mut self, t: Tool) -> Task<PMsg> {
        let effects = match t {
            // Either takes the keyboard to the list, out of the Filename field, so a typed key reaches
            // the query, or so the made folder's field is the one that holds it when it opens.
            Tool::Filter | Tool::NewFolder if self.c.making.edit.is_none() => {
                self.focus = Focus::List;
                let effects = if matches!(t, Tool::Filter) {
                    self.c.query_open();
                    vec![]
                } else {
                    self.c.new_folder()
                };
                return Task::batch([operation::focus(Id::new("none")), self.run(effects)]);
            }
            Tool::Filter | Tool::NewFolder => vec![],
            Tool::Draft(text) => {
                self.c.edit_input(text);
                vec![]
            }
            Tool::Commit => self.c.commit_edit(),
        };
        self.run(effects)
    }

    pub(super) fn filter_button(&self) -> Element<'_, PMsg> {
        let enabled = !self.c.backend_unavailable && self.c.making.edit.is_none();
        self.icon_button("filter", "Filter this folder · type in the list".into(), None, false, enabled.then_some(PMsg::Tool(Tool::Filter)))
    }

    pub(super) fn folder_button(&self) -> Element<'_, PMsg> {
        self.icon_button("folder-plus", "New folder · Ctrl+N".into(), None, false, self.c.can_make().then_some(PMsg::Tool(Tool::NewFolder)))
    }

    // The window's own filter line (view.rs status_view): the query with its caret while the list holds
    // the keyboard, what it kept, and how it goes.
    pub(super) fn query_line(&self) -> Option<Element<'_, PMsg>> {
        let q = &self.c.query;
        if !q.open && q.text.is_empty() {
            return None;
        }
        let p = self.palette;
        let caret = if self.focus == Focus::List { "▏" } else { "" };
        let mut line = row![text("Filter").color(p.muted), text(format!("{}{caret}", q.text)).color(p.foreground)].spacing(10).align_y(iced::Center);
        let kept = self.c.query_summary();
        if !kept.is_empty() {
            line = line.push(text(kept).color(p.muted));
        }
        Some(line.push(text("esc clears").color(p.muted)).into())
    }

    // StateMessage's nothingMatched, as the window draws it: the query named back, and how many
    // rows it tested. None while the rows of a new listing have not landed yet.
    pub(super) fn nothing_matched(&self) -> Option<Element<'_, PMsg>> {
        if !self.c.filtering() || self.c.view_total() > 0 || self.c.rows.is_empty() {
            return None;
        }
        let p = self.palette;
        let tile = column![
            text(format!("Nothing matched {}", self.c.query.text)).color(p.foreground),
            text(crate::filter::no_match(self.c.rows.len())).size(11.0).color(p.muted),
        ]
        .spacing(6)
        .align_x(iced::Center);
        Some(container(tile).center(Length::Fill).into())
    }

    // A row's name, or the made folder's name field with the one sentence a refusal leaves beside it.
    pub(super) fn name_cell(&self, i: usize, name: String, ink: Color) -> Element<'_, PMsg> {
        match self.c.making.edit.as_ref().filter(|e| e.index == i) {
            Some(e) => {
                let field = text_input("Name", &e.draft)
                    .id(Id::new(EDIT_ID))
                    .on_input_maybe(e.pending.is_none().then_some(draft))
                    .on_submit(PMsg::Tool(Tool::Commit))
                    .size(TEXT_PX)
                    .width(Length::Fill);
                row![field, text(e.error.clone()).color(self.palette.error)].spacing(12).align_y(iced::Center).width(Length::Fill).into()
            }
            None => text(name).color(ink).width(Length::Fill).wrapping(text::Wrapping::None).into(),
        }
    }
}
