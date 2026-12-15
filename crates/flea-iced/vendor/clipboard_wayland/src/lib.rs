// Copyright 2017 Avraham Weinstock
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
// Changed for Flea, 2026-12-15 (see ../../README.md): a process that calls `defer` before its window
// opens gets no smithay-clipboard at `connect`, and its text clipboard goes to whatever `install` was
// given, which in Flea is the window's own wl_data_device. Hyprland sends a client's drag and selection
// events to the first wl_data_device that client made and to no other, so a second device started at
// window creation took every drop away from Flea's. A process that never defers, the chooser, starts
// smithay-clipboard at `connect` exactly as upstream does: started later, inside the first copy or
// paste, it has seen no keyboard yet and loses that first request.

use std::error::Error;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// A text clipboard on a data device the application already owns.
pub trait Text: Send + Sync {
    /// The seat's selection as text, or None when it holds none.
    fn read(&self) -> Option<String>;
    fn write(&self, text: String);
}

static DEFERRED: AtomicBool = AtomicBool::new(false);

/// Says a `Text` will be installed once the window exists, so `connect` starts no data device of its
/// own. Call it before the window opens.
pub fn defer() {
    DEFERRED.store(true, Ordering::Relaxed);
}

fn installed() -> &'static Mutex<Option<Arc<dyn Text>>> {
    static TEXT: OnceLock<Mutex<Option<Arc<dyn Text>>>> = OnceLock::new();
    TEXT.get_or_init(|| Mutex::new(None))
}

/// Routes every clipboard of this process through `text`, or back to smithay-clipboard with None.
pub fn install(text: Option<Arc<dyn Text>>) {
    if let Ok(mut t) = installed().lock() {
        *t = text;
    }
}

fn text() -> Option<Arc<dyn Text>> {
    installed().lock().ok().and_then(|t| t.clone())
}

#[derive(Debug)]
struct Empty;

impl std::fmt::Display for Empty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the clipboard holds no text")
    }
}

impl Error for Empty {}

pub struct Clipboard {
    display: *mut c_void,
    // Started at `connect` unless `defer` was called; then on first use, and only when nothing is
    // installed, or for the primary selection.
    fallback: OnceLock<Arc<Mutex<smithay_clipboard::Clipboard>>>,
}

impl Clipboard {
    pub unsafe fn connect(display: *mut c_void) -> Clipboard {
        let clipboard = Clipboard { display, fallback: OnceLock::new() };
        if !DEFERRED.load(Ordering::Relaxed) {
            clipboard.fallback();
        }
        clipboard
    }

    fn fallback(&self) -> &Arc<Mutex<smithay_clipboard::Clipboard>> {
        // SAFETY: `connect`'s caller keeps the display alive for the life of this Clipboard.
        self.fallback.get_or_init(|| Arc::new(Mutex::new(unsafe { smithay_clipboard::Clipboard::new(self.display as *mut _) })))
    }

    pub fn read(&self) -> Result<String, Box<dyn Error>> {
        if let Some(text) = text() {
            return text.read().ok_or_else(|| Box::new(Empty) as Box<dyn Error>);
        }
        Ok(self.fallback().lock().unwrap().load()?)
    }

    pub fn read_primary(&self) -> Result<String, Box<dyn Error>> {
        Ok(self.fallback().lock().unwrap().load_primary()?)
    }

    pub fn write(&mut self, data: String) -> Result<(), Box<dyn Error>> {
        match text() {
            Some(text) => text.write(data),
            None => self.fallback().lock().unwrap().store(data),
        }

        Ok(())
    }

    pub fn write_primary(&mut self, data: String) -> Result<(), Box<dyn Error>> {
        self.fallback().lock().unwrap().store_primary(data);

        Ok(())
    }
}
