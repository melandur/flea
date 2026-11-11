// The chooser's filter, the operator's ruling of 2026-11-11: typing in the list narrows the rows the
// window already holds, case-insensitive, by crate::filter's own match and summary, with no walk and
// no round trip. The caller's type chips are the other filter here (`filter_index`), the portal's
// own word for them; this one is the query. As in filter.rs the cursor stays a listing row, and
// view_of() and at_view() are the only places a drawn position becomes one or back.
use crate::picker::state::Chooser;
use crate::wire::Row;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Query {
    pub text: String,
    // The line is up, typed into or opened empty by the chrome's button.
    pub open: bool,
    pub(crate) shown: Option<Vec<usize>>,
}

impl Chooser {
    // Every listing passes here: arriving in another folder forgets the query and a made folder's
    // landing, while a listing of the same folder (a chip, Ctrl+H, a watched re-read) keeps both.
    pub(crate) fn arrive(&mut self, next: &str) {
        if next != self.path {
            self.query = Query::default();
            self.making.anchor = None;
        }
        // A listing renumbers every row: a name field open on one goes, a locate asked of the last
        // listing is stale, and a watched re-read owed is paid by this one.
        self.making.edit = None;
        self.making.locating = false;
        self.making.owed = false;
        self.path = next.to_string();
        // The rows are about to go, and a standing query shows none of them until the new ones land.
        if !self.query.text.is_empty() {
            self.query.shown = Some(vec![]);
        }
    }

    // A Recent row is its whole path under "/", drawn and matched by its own leaf.
    pub fn drawn_name<'a>(&self, r: &'a Row) -> &'a str {
        if self.recent() { r.n.rsplit('/').next().unwrap_or(&r.n) } else { &r.n }
    }

    // Recomputed whenever the rows or the query change; a cursor the query hid takes the first row
    // still standing, so a key never acts on a row nobody can see while another is drawn.
    pub(crate) fn refilter(&mut self) {
        let q = &self.query.text;
        let shown = (!q.is_empty()).then(|| {
            self.rows.iter().enumerate().filter(|(_, r)| crate::filter::matches(self.drawn_name(r), q)).map(|(i, _)| self.held + i).collect()
        });
        self.query.shown = shown;
        if let Some(first) = self.query.shown.as_ref().filter(|s| !s.contains(&self.cursor)).and_then(|s| s.first()) {
            self.cursor = *first;
        }
    }

    pub fn filtering(&self) -> bool {
        self.query.shown.is_some()
    }
    pub fn view_total(&self) -> usize {
        self.query.shown.as_ref().map_or(self.total, Vec::len)
    }
    pub fn view_of(&self, row: usize) -> Option<usize> {
        match &self.query.shown {
            None => Some(row),
            Some(list) => list.iter().position(|r| *r == row),
        }
    }
    pub fn at_view(&self, view: usize) -> Option<usize> {
        match &self.query.shown {
            None => (view < self.total).then_some(view),
            Some(list) => list.get(view).copied(),
        }
    }
    pub fn cursor_view(&self) -> usize {
        self.view_of(self.cursor).unwrap_or(0)
    }

    // Up and Down step through what is drawn, never onto a row the query hid.
    pub fn move_cursor(&mut self, delta: i64) {
        let count = self.view_total() as i64;
        if count == 0 {
            return;
        }
        let here = self.view_of(self.cursor).unwrap_or(0) as i64;
        if let Some(row) = self.at_view((here + delta).clamp(0, count - 1) as usize) {
            self.cursor = row;
        }
    }

    pub fn query_open(&mut self) {
        self.query.open = true;
    }
    pub fn query_typed(&mut self, text: &str) {
        self.query.open = true;
        self.query.text.push_str(text);
        self.refilter();
    }
    pub fn query_backspace(&mut self) {
        self.query.text.pop();
        self.refilter();
    }

    // Escape's first stop: true when there was a line up to take away.
    pub fn query_close(&mut self) -> bool {
        let was = self.query.open || !self.query.text.is_empty();
        self.query = Query::default();
        was
    }

    // Filter.summary: what the query kept out of the rows it could test, and of how many in all.
    pub fn query_summary(&self) -> String {
        if self.filtering() { crate::filter::summary(self.view_total(), self.rows.len(), self.total) } else { String::new() }
    }

    // Escape, in order: the made folder's name field, then the filter, and only then the refusal.
    pub fn escape(&mut self) -> Vec<crate::picker::state::Effect> {
        if self.making.edit.is_some() {
            return self.cancel_edit();
        }
        if self.query_close() {
            return vec![];
        }
        self.cancel()
    }
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
