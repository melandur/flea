// The clipboard's file half, over dnd.rs's data device. Ctrl+C and Ctrl+X offer the rows to every
// client in the types file managers read: GNOME's x-special/gnome-copied-files (the only one that
// says cut), KDE's cut mark beside the uri-list, and the plain paths a terminal or editor takes. A
// Ctrl+V with nothing of the window's own reads whatever another client, or another Flea, offers.
// Before 2026-12-02 a copy lived only in the window that made it, so a second Flea window, or any
// other file manager, had nothing to paste. iced's own text clipboard rides the same device (TextClip).
use super::{read_offer, Dnd, Event, Mimes, Shared, Wl, URI_MIME};
use iced::futures::channel::mpsc::UnboundedSender;
use std::io::Write;
use std::sync::{Arc, Mutex};
use wayland_client::protocol::{wl_data_offer, wl_data_source, wl_keyboard};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

pub const GNOME_MIME: &str = "x-special/gnome-copied-files";
pub const KDE_CUT_MIME: &str = "application/x-kde-cutselection";
// The types text is offered as and read back from, most specific first: smithay-clipboard's three.
// X11's STRING is Latin-1, so UTF-8 bytes offered under it would reach an X client as mojibake.
pub const TEXT_MIMES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

// One offer's types and their bytes, the shape a drag's payload has.
pub struct Clip(Vec<(String, Vec<u8>)>);

impl Clip {
    // Files rather than text: only a copy or a cut of rows carries GNOME's type.
    fn files(&self) -> bool {
        self.0.iter().any(|(m, _)| m == GNOME_MIME)
    }
}

// The types a copy or a cut of `paths` is offered as. Sample, a cut of "/t/a b":
// gnome "cut\nfile:///t/a%20b", uri-list "file:///t/a%20b\r\n", kde "1", text "/t/a b".
pub fn payload(paths: &[String], cut: bool) -> Vec<(String, Vec<u8>)> {
    let uris: Vec<String> = paths.iter().map(|p| crate::dragdrop::uri_for(p)).collect();
    let verb = if cut { "cut" } else { "copy" };
    let text = paths.join("\n").into_bytes();
    let mut out = vec![
        (GNOME_MIME.to_string(), format!("{verb}\n{}", uris.join("\n")).into_bytes()),
        (URI_MIME.to_string(), uris.iter().map(|u| format!("{u}\r\n")).collect::<String>().into_bytes()),
        ("text/plain;charset=utf-8".to_string(), text.clone()),
        ("text/plain".to_string(), text),
    ];
    if cut {
        out.push((KDE_CUT_MIME.to_string(), b"1".to_vec()));
    }
    out
}

// An offer's files and whether they were cut: GNOME's type first, since it alone carries the verb;
// the uri-list otherwise, cut only where KDE's mark says so. Comments and blank lines are skipped,
// and an offer that names no file is None. Sample: "copy\nfile:///a" is (false, ["file:///a"]).
pub fn parse(gnome: Option<&str>, uris: Option<&str>, kde: Option<&str>) -> Option<(bool, Vec<String>)> {
    let lines = |t: &str| -> Vec<String> {
        t.lines().map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\0')).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
    };
    if let Some(text) = gnome {
        let mut all = lines(text).into_iter();
        let cut = match all.next()?.as_str() {
            "cut" => true,
            "copy" => false,
            _ => return None,
        };
        let list: Vec<String> = all.collect();
        return (!list.is_empty()).then_some((cut, list));
    }
    let list = lines(uris?);
    (!list.is_empty()).then_some((kde.map(str::trim) == Some("1"), list))
}

// Some text, the same bytes under every text type.
pub fn text_payload(text: &str) -> Vec<(String, Vec<u8>)> {
    TEXT_MIMES.iter().map(|m| (m.to_string(), text.as_bytes().to_vec())).collect()
}

// The text type an offer would be read as, or None when it carries no text.
pub fn text_type(mimes: &[String]) -> Option<&'static str> {
    TEXT_MIMES.into_iter().find(|t| mimes.iter().any(|m| m == t))
}

// The seat's selection becomes `clip`, named by the latest input. Answers whether the offer it
// replaced was this window's files, or None when nothing was set.
fn set(conn: &Connection, qh: &QueueHandle<Wl>, shared: &Mutex<Shared>, clip: Clip) -> Option<bool> {
    let mut s = shared.lock().ok()?;
    let (Some(manager), Some(device)) = (s.manager.clone(), s.device.clone()) else { return None };
    if s.last == 0 || clip.0.is_empty() {
        return None;
    }
    let mimes: Vec<String> = clip.0.iter().map(|(m, _)| m.clone()).collect();
    let source = manager.create_data_source(qh, clip);
    for mime in mimes {
        source.offer(mime);
    }
    device.set_selection(Some(&source), s.last);
    let files = s.clip.replace(source).is_some_and(|old| {
        let files = old.data::<Clip>().is_some_and(Clip::files);
        old.destroy();
        files
    });
    drop(s);
    // The requests are queued and the old offer is gone whether or not this flush goes through: a
    // full socket is flushed by dnd.rs's next loop, so the answer must not hang on it.
    let _ = conn.flush();
    Some(files)
}

// iced's text clipboard, its text fields and the search line's Ctrl+C and Ctrl+V, on this device
// rather than smithay-clipboard's: Hyprland sends a client's drag and selection events to the first
// data device the client made and to no other, so a second one, made at window creation, took every
// drop and every selection away from this one (2026-12-15). vendor/clipboard_wayland hands it over.
pub(super) struct TextClip {
    pub(super) conn: Connection,
    pub(super) qh: QueueHandle<Wl>,
    pub(super) shared: Arc<Mutex<Shared>>,
    pub(super) tx: UnboundedSender<Event>,
}

impl clipboard_wayland::Text for TextClip {
    // This window's own offer answers from memory, its paths when it is files; anyone else's is read
    // through a pipe, within READ_LIMIT.
    fn read(&self) -> Option<String> {
        let s = self.shared.lock().ok()?;
        if let Some(own) = s.clip.as_ref() {
            let clip = own.data::<Clip>()?;
            let bytes = TEXT_MIMES.iter().find_map(|t| clip.0.iter().find(|(m, _)| m == t))?;
            return Some(String::from_utf8_lossy(&bytes.1).into_owned());
        }
        let (offer, mimes) = s.held.clone()?;
        drop(s);
        Some(read_offer(&self.conn, &offer, text_type(&mimes)?))
    }

    // Text taking the place of this window's copied rows is the selection lost, as it was when
    // smithay-clipboard's device took it from this one.
    fn write(&self, text: String) {
        if set(&self.conn, &self.qh, &self.shared, Clip(text_payload(&text))) == Some(true) {
            let _ = self.tx.unbounded_send(Event::SelectionLost);
        }
    }
}

// The seat's selection as last shown to this window, kept until the next one replaces it.
pub(super) fn held(state: &mut Wl, offer: Option<wl_data_offer::WlDataOffer>) {
    let mimes = offer.as_ref().and_then(|o| o.data::<Mimes>()).and_then(|m| m.lock().ok().map(|m| m.clone())).unwrap_or_default();
    if let Ok(mut s) = state.shared.lock() {
        if let Some((old, _)) = std::mem::replace(&mut s.held, offer.map(|o| (o, mimes))) {
            old.destroy();
        }
    }
}

impl Dnd {
    // Ctrl+C or Ctrl+X resolved: the rows become the seat's selection, named by the latest input.
    pub fn offer_files(&self, paths: &[String], cut: bool) -> bool {
        !paths.is_empty() && set(&self.conn, &self.qh, &self.shared, Clip(payload(paths, cut))).is_some()
    }

    // A cut was pasted, here or from another client: nothing is left on the seat to paste again,
    // and the client the cut came from lets go of it.
    pub fn withdraw(&self) {
        let Ok(mut s) = self.shared.lock() else { return };
        if let Some(device) = s.device.clone() {
            device.set_selection(None, s.last);
        }
        if let Some(own) = s.clip.take() {
            own.destroy();
        }
        drop(s);
        let _ = self.conn.flush();
    }

    // Whether the seat's selection holds files another client offered, which the menu's Paste reads.
    pub fn foreign_files(&self) -> bool {
        self.shared.lock().is_ok_and(|s| s.clip.is_none() && s.held.as_ref().is_some_and(|(_, m)| m.iter().any(|m| m == GNOME_MIME || m == URI_MIME)))
    }

    // What Ctrl+V reads when the window holds no copy of its own: the selection's files, read off
    // the UI thread because a slow source may take READ_LIMIT a type. None while this window owns it.
    pub fn files_reader(&self) -> Option<impl FnOnce() -> Option<(bool, Vec<String>)> + Send + 'static> {
        let s = self.shared.lock().ok()?;
        if s.clip.is_some() {
            return None;
        }
        let (offer, mimes) = s.held.clone()?;
        let conn = self.conn.clone();
        Some(move || {
            let read = |m: &str| mimes.iter().any(|x| x == m).then(|| read_offer(&conn, &offer, m));
            parse(read(GNOME_MIME).as_deref(), read(URI_MIME).as_deref(), read(KDE_CUT_MIME).as_deref())
        })
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Wl {
    fn event(state: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        // The keymap's descriptor is dropped with its event; only serials are kept.
        let serial = match event {
            wl_keyboard::Event::Key { serial, .. } | wl_keyboard::Event::Enter { serial, .. } => serial,
            _ => return,
        };
        if let Ok(mut s) = state.shared.lock() {
            s.last = serial;
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, Clip> for Wl {
    fn event(state: &mut Self, source: &wl_data_source::WlDataSource, event: wl_data_source::Event, clip: &Clip, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            // Written off this thread, as a drag's are, so a reader slow to drain stalls nothing.
            wl_data_source::Event::Send { mime_type, fd } => {
                let bytes = clip.0.iter().find(|(m, _)| *m == mime_type).map(|(_, b)| b.clone()).unwrap_or_default();
                std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(&bytes);
                });
            }
            // Replaced by another client's selection; one this window replaced itself says nothing.
            wl_data_source::Event::Cancelled => {
                source.destroy();
                let current = state.shared.lock().is_ok_and(|mut s| {
                    let mine = s.clip.as_ref() == Some(source);
                    if mine {
                        s.clip = None;
                    }
                    mine
                });
                if current {
                    let _ = state.tx.unbounded_send(Event::SelectionLost);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
