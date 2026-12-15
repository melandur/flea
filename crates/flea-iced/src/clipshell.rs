// The clipboard between this window and every other client. ops.rs keeps the window's own copy as
// it always did; this hands a resolved Ctrl+C or Ctrl+X to the seat through selection.rs, so another
// Flea window or another file manager can paste it, and pastes theirs when the window holds none.
use crate::pane::Effect;
use crate::wire::Request;
use crate::{blocking, Flea, Message};
use iced::Task;

impl Flea {
    // After a backend reply: a copy or cut that just resolved its paths goes on the seat, and a cut
    // that was spent (pasted here) leaves nothing behind there either. Off Wayland there is no seat.
    pub(crate) fn clipboard_after(&mut self, had: bool, resolved: bool) {
        let Some(d) = self.dnd.as_ref() else { return };
        match self.pane.ops.clipboard.as_ref() {
            Some(c) if resolved => {
                d.offer_files(&c.paths, c.moving);
            }
            None if had => d.withdraw(),
            _ => {}
        }
    }

    // Ctrl+V and the menu's Paste: the window's own copy first, exactly as before; with none, the
    // files the seat's selection holds, read off the UI thread.
    pub(crate) fn paste(&mut self) -> Task<Message> {
        let own = self.pane.ops.clipboard.as_ref().is_some_and(|c| !c.paths.is_empty());
        if let (false, Some(read)) = (own, self.dnd.as_ref().and_then(|d| d.files_reader())) {
            return Task::perform(blocking(read), Message::SystemPaste);
        }
        let effects = self.pane.paste();
        self.run(effects)
    }

    // Another client's files, pasted here: a copy copies, a cut moves, and the seat is cleared after
    // a cut so the client it came from lets go of it, as Nautilus does. Only local paths travel.
    pub(crate) fn system_pasted(&mut self, files: Option<(bool, Vec<String>)>) -> Task<Message> {
        let (cut, uris) = files.unwrap_or_default();
        let paths = crate::dragdrop::paths_from_uris(&uris);
        if paths.is_empty() {
            return self.say("There is nothing to paste; Ctrl+C copies and Ctrl+X cuts.".into());
        }
        if cut {
            if let Some(d) = self.dnd.as_ref() {
                d.withdraw();
            }
        }
        let dest = self.pane.path.clone();
        self.run(vec![Effect::Send(Request::Transfer { moving: cut, paths, dest })])
    }

    // The selection was replaced, by another client or by a text copy in this window's own fields:
    // this window's copy is no longer what Ctrl+V means. The
    // split's panes share one clipboard, which follows the focus, so both are cleared.
    pub(crate) fn selection_lost(&mut self) -> Task<Message> {
        self.pane.ops.clipboard = None;
        if let Some(o) = self.other.as_mut() {
            o.pane.ops.clipboard = None;
        }
        Task::none()
    }
}
