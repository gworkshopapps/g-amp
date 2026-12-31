//! The system clipboard, for pasting addresses and keys into the library.

pub fn get() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

pub fn set(text: &str) {
    // Kept: on Linux the text belongs to the program it came from, and is gone with this.
    thread_local!(static KEPT: std::cell::RefCell<Option<arboard::Clipboard>> = const { std::cell::RefCell::new(None) });
    KEPT.with_borrow_mut(|kept| {
        if kept.is_none() {
            *kept = arboard::Clipboard::new().ok();
        }
        if let Some(c) = kept {
            if c.set_text(text.to_owned()).is_err() {
                *kept = None; // (a new one the next time)
            }
        }
    });
}
