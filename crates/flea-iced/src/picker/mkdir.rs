// New folder in the chooser, the operator's ruling of 2026-11-11: Ctrl+N and the chrome's button send
// the window's own `mkdir`, and the folder the backend names opens its name field once the cursor
// lands on it, ops.rs's Anchor and Rename and the same `rename` request. That is the one write the
// chooser makes: nothing else here renames, and nothing deletes. Recent is a history and takes none.
use crate::opreplies::leaf;
use crate::pane::{Anchor, Rename};
use crate::picker::state::{Chooser, Effect};
use crate::picker::{self, join};
use crate::sentence::sentence;
use crate::wire::{Reply, Request};

pub const RECENT_REFUSED: &str = "Recent is a history, not a folder; open a folder to make one in it.";
const NAME_REFUSED: &str = "A name cannot be empty, . or .., or contain /.";

// The name a listing lands the cursor on, whether its field opens there, the field itself, and the
// watched re-read either of them owes, because a re-read would move the row out from under it.
#[derive(Debug, Default)]
pub struct Making {
    pub(crate) anchor: Option<Anchor>,
    pub(crate) locating: bool,
    pub edit: Option<Rename>,
    pub(crate) owed: bool,
}

impl Chooser {
    pub fn can_make(&self) -> bool {
        !self.backend_unavailable && !self.submitting() && !self.recent() && !self.path.is_empty() && self.making.edit.is_none()
    }
    pub(crate) fn making_busy(&self) -> bool {
        self.making.anchor.is_some() || self.making.edit.is_some()
    }

    pub fn new_folder(&mut self) -> Vec<Effect> {
        if self.recent() && !self.submitting() {
            return self.say(RECENT_REFUSED, false);
        }
        if !self.can_make() {
            return vec![];
        }
        vec![Effect::Send(Request::Mkdir { path: self.path.clone() })]
    }

    // The same folder listed again, landing on `name`: a made folder's opens its field, a renamed
    // one does not. A made folder is drawn whatever the query was, so the query goes with it.
    fn relist_on(&mut self, name: String, rename: bool) -> Vec<Effect> {
        self.making.anchor = (!name.is_empty()).then_some(Anchor { name, fallback: 0, rename, mark: false });
        self.open_without_history(&self.path.clone())
    }

    pub fn op_reply(&mut self, reply: Reply) -> Vec<Effect> {
        match reply {
            Reply::Made { path } => {
                let mut out = self.say(&format!("Created {}", leaf(&path)), false);
                if picker::parent_of(&path) == self.path && !self.submitting() {
                    self.query_close();
                    out.extend(self.relist_on(leaf(&path), true));
                }
                out
            }
            Reply::Renamed { path } => {
                if self.making.edit.as_ref().and_then(|r| r.pending.as_deref()) != Some(path.as_str()) {
                    return vec![];
                }
                self.making.edit = None;
                self.relist_on(leaf(&path), false)
            }
            Reply::Located { directory, path, index } => {
                let wanted = self.making.anchor.as_ref().map(|a| join(&self.path, &a.name));
                if !self.making.locating || directory != self.path || wanted.as_deref() != Some(path.as_str()) {
                    return vec![];
                }
                self.making.locating = false;
                let Ok(index) = usize::try_from(index) else {
                    self.making.anchor = None;
                    return self.pay();
                };
                // The window around the row; the landing happens once those rows are held.
                self.cursor = index;
                vec![Effect::Send(Request::Window { start: index.saturating_sub(self.window_size() / 4), count: self.window_size() })]
            }
            _ => vec![],
        }
    }

    // Where the anchor lands, run on every window of rows: the held rows, then the name arena past
    // them, which is what the window's own anchor asks for a row beyond the first screenful.
    pub(crate) fn land(&mut self) -> Vec<Effect> {
        let Some(anchor) = self.making.anchor.clone() else { return vec![] };
        if self.total == 0 {
            self.making.anchor = None;
            return self.pay();
        }
        let Some(at) = self.rows.iter().position(|r| r.n == anchor.name) else {
            if self.making.locating {
                return vec![];
            }
            self.making.locating = true;
            return vec![Effect::Send(Request::Locate { path: join(&self.path, &anchor.name) })];
        };
        self.making.anchor = None;
        self.cursor = self.held + at;
        if !anchor.rename {
            // A change owed while this listing was in flight is read again, landing on the same name.
            return if self.making.owed { self.relist_on(anchor.name, false) } else { vec![] };
        }
        let source = join(&self.path, &anchor.name);
        self.making.edit = Some(Rename { index: self.cursor, source, draft: anchor.name, error: String::new(), pending: None });
        vec![Effect::FocusEdit]
    }

    // A re-read owed while the anchor stood, paid once it is given up.
    fn pay(&mut self) -> Vec<Effect> {
        if std::mem::take(&mut self.making.owed) { self.open_without_history(&self.path.clone()) } else { vec![] }
    }

    pub fn edit_input(&mut self, draft: String) {
        if let Some(r) = self.making.edit.as_mut().filter(|r| r.pending.is_none()) {
            r.draft = draft;
        }
    }

    // Only success or Escape closes the field; a refusal keeps the draft and says why inside it.
    pub fn commit_edit(&mut self) -> Vec<Effect> {
        let Some(r) = self.making.edit.as_mut().filter(|r| r.pending.is_none()) else { return vec![] };
        if !picker::valid_name(&r.draft) {
            r.error = NAME_REFUSED.into();
            return vec![];
        }
        r.error.clear();
        r.pending = Some(join(&picker::parent_of(&r.source), &r.draft));
        vec![Effect::Send(Request::Rename { path: r.source.clone(), to: r.draft.clone() })]
    }

    // Escape keeps the folder under the name it was made with, and pays a re-read it owed.
    pub fn cancel_edit(&mut self) -> Vec<Effect> {
        let Some(r) = self.making.edit.take() else { return vec![] };
        if self.making.owed { self.relist_on(leaf(&r.source), false) } else { vec![] }
    }

    // Tap.js: a press on another row commits an open name first, as the window's editor does.
    pub fn tap_row(&mut self, index: usize) -> Vec<Effect> {
        let out = if self.making.edit.as_ref().is_some_and(|r| r.index != index) { self.commit_edit() } else { vec![] };
        self.cursor = index;
        out
    }

    // A write's own error: a refused name stays in its field, the rest go to the footer, and none
    // of them empties the listing the way a failed scan does.
    pub fn failed_at(&mut self, place: &str, msg: &str, path: &str) -> Vec<Effect> {
        let said = sentence(place, msg, path);
        match place {
            "mkdir" => self.say(&said, true),
            "rename" => match self.making.edit.as_mut().filter(|r| r.pending.is_some() && (path == r.source || Some(path) == r.pending.as_deref())) {
                Some(r) => {
                    r.pending = None;
                    r.error = said;
                    vec![]
                }
                None => self.say(&said, true),
            },
            // The copy under the new name stays, so the listing is read again to show it.
            "rename-kept" => {
                let name = self.making.edit.take().and_then(|r| r.pending).map(|p| leaf(&p)).unwrap_or_default();
                let mut out = self.say(&said, true);
                out.extend(self.relist_on(name, false));
                out
            }
            _ => self.failed(place, msg),
        }
    }
}

#[cfg(test)]
#[path = "mkdir_tests.rs"]
mod tests;
