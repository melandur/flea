// The watched re-read: AGENTS.md "The open directory is watched". The backend says the directory
// changed; the pane decides when it may re-read, because a re-read renumbers every row.
use crate::pane::{Effect, Pane};
use crate::paths::parent;

impl Pane {
    // PaneWire's watchBusy: a re-read renumbers every row, so it waits while anything holds an index.
    pub(crate) fn watch_busy(&self) -> bool {
        // A search listing is not a directory, so a change under it is owed to the folder it left.
        self.in_flight.is_some() || !self.selection.is_empty() || self.renaming.is_some() || self.menu_open || self.band_active() || self.filter_typing || self.search_listed()
    }

    // onWatchBusyChanged: the debt is paid the moment the last thing holding it clears. The shell
    // calls this after every input, so no path that clears a selection has to remember to.
    pub fn pay_debt(&mut self) -> Vec<Effect> {
        if self.watch_debt && !self.watch_busy() {
            self.watch_debt = false;
            return self.watched_reread();
        }
        vec![]
    }

    pub(crate) fn on_changed(&mut self, path: &str) -> Vec<Effect> {
        let listing = self.in_flight.as_ref().map(|f| f.path.as_str());
        // A list in flight for this same directory is busy, and the debt is paid when it lands.
        if listing == Some(path) {
            self.watch_debt = true;
            return vec![];
        }
        if listing.is_some() || path != self.path {
            return vec![];
        }
        // A selection or an open editor holds row indices, so the re-read is owed rather than run.
        if self.watch_busy() {
            self.watch_debt = true;
            return vec![];
        }
        if self.watch_timer {
            return vec![];
        }
        self.watch_timer = true;
        vec![Effect::WatchTimer]
    }

    pub fn watch_fired(&mut self) -> Vec<Effect> {
        self.watch_timer = false;
        if self.watch_busy() {
            self.watch_debt = true;
            return vec![];
        }
        self.watched_reread()
    }

    // Anchor.refreshWatched: the same directory read again, the filter standing over its new rows.
    fn watched_reread(&mut self) -> Vec<Effect> {
        self.keep_filter = true;
        self.reread()
    }

    // The open folder was deleted under the window: its re-read fails, and so does Left when the
    // parent went with it, which left the pane on rows that name nothing with no key that led out.
    // So a listing that is not there, of this folder or of one above it, is answered by asking for
    // the next one up, and the chain ends at the first folder that still lists. A path the operator
    // typed, a tab or a history entry is none of those and still only says so.
    pub(crate) fn retreat(&mut self, r#where: &str, path: &str, msg: &str) -> Option<Vec<Effect>> {
        let asked = self.in_flight.as_ref().is_some_and(|f| f.path == path);
        if r#where != "scan" || !asked || !within(&self.path, path) || !self.listed_once || !msg.contains("not found") {
            return None;
        }
        let (up, _) = parent(path)?;
        let gone = parent(&self.path).map(|(_, leaf)| leaf).unwrap_or_default();
        // Nothing at or under a folder that is gone is somewhere Back or Forward can go, and Left
        // had already pushed the one being left before its parent answered.
        self.history.retain(|h| !within(h, path));
        self.forward.retain(|h| !within(h, path));
        self.without_history = true;
        let mut out = vec![Effect::Alert(format!("{gone} no longer exists, so this is the nearest folder that does."))];
        out.extend(self.open(up, None));
        Some(out)
    }
}

// Whether `path` is `dir` itself or somewhere beneath it; /a/bc is not beneath /a/b.
fn within(path: &str, dir: &str) -> bool {
    path == dir || path.strip_prefix(dir).is_some_and(|rest| dir.ends_with('/') || rest.starts_with('/'))
}
