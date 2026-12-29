//! Menus and the Media Library by keyboard alone: arrows, Enter and Esc in a
//! menu; Tab, arrows, Enter and Space in the library.

use std::collections::BTreeSet;

use gamp_ui::library_window::{self as lw, Hot, W};
use gamp_ui::menu::{self, Item};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use crate::app::{App, Kind};
use crate::library::Page;

/// The row a menu goes to: not a line, not something that can't be chosen.
fn selectable(i: &Item) -> bool {
    match i {
        Item::Action { enabled, .. } => *enabled,
        Item::Submenu { items, .. } => !items.is_empty(),
        Item::Separator => false,
    }
}

/// The next row from `from` in direction `d`, round the ends; `ok` says which count.
fn next(n: usize, from: Option<usize>, d: isize, ok: impl Fn(usize) -> bool) -> Option<usize> {
    let start = from.map_or(if d > 0 { -1 } else { n as isize }, |f| f as isize);
    (1..=n as isize).map(|k| (start + d * k).rem_euclid(n as isize) as usize).find(|&i| ok(i))
}

/// Where Tab stops in a settings form: its fields, buttons and checks, in order.
fn stops(form: &[W]) -> Vec<String> {
    form.iter()
        .flat_map(|w| if let W::Row(r) = w { r.as_slice() } else { std::slice::from_ref(w) })
        .filter_map(|w| match w {
            W::Field(id, _) | W::Button { id, enabled: true, .. } | W::Check { id, .. } | W::Item { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

impl App {
    /// A key in window `k`, as the system sends it: menus come first.
    pub fn key_in(&mut self, k: Kind, key: &Key, text: Option<&str>, el: Option<&ActiveEventLoop>) {
        if self.key_capture.is_some() {
            return self.key(k, key, text);
        }
        let bare = self.bare_key.clone();
        let combo = crate::keys::combo(self.modifiers, bare.as_ref().unwrap_or(key));
        let main = combo.is_some() && combo.as_deref().and_then(|c| self.keys.command(c)) == Some("menu");
        let main = main && (self.typing_in(k).is_none() || !self.modifiers.alt_key());
        let row = matches!(key, Key::Named(NamedKey::ContextMenu)) || combo.as_deref() == Some("Shift+F10");
        if !self.menus.is_empty() {
            if main || row {
                return self.close_menus();
            }
            if self.modifiers.control_key() || self.modifiers.super_key() {
                self.close_menus();
                return self.key(if let Kind::Menu(_) = k { Kind::Main } else { k }, key, text);
            }
            self.bare_key = None;
            return self.menu_key(key, el);
        }
        if main || row {
            self.bare_key = None;
            return self.menu_by_key(k, main, el);
        }
        // Winamp's Ctrl+Tab: the next of Gamp's windows.
        if self.modifiers.control_key() && matches!(key, Key::Named(NamedKey::Tab)) {
            return self.next_window(k);
        }
        self.key(k, key, text);
    }

    fn next_window(&mut self, k: Kind) {
        let open: Vec<Kind> = [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis].into_iter().filter(|k| self.wins.get(k).is_some_and(|w| w.visible)).collect();
        let d = if self.modifiers.shift_key() { -1 } else { 1 };
        let Some(i) = next(open.len(), open.iter().position(|o| *o == k), d, |_| true) else { return };
        if let Some(w) = self.win(open[i]).and_then(|w| w.window.as_ref()) {
            w.focus_window();
        }
    }

    /// The menu a right-click opens here (`main`: the main menu), by key.
    fn menu_by_key(&mut self, k: Kind, main: bool, el: Option<&ActiveEventLoop>) {
        // At the row it is about, or where the main window's own button opens it.
        let (mut items, mut at) = (None, (6, 14));
        if !main {
            match k {
                Kind::Library => {
                    if let Some(i) = self.lib.view.table.selected.first().copied() {
                        items = self.lib_menu_for(i);
                        let r = self.lib.hots.iter().find(|(h, _)| *h == Hot::Row(i)).map_or(self.lib.view.table_rect(), |(_, r)| *r);
                        at = (r.0 + 12, r.1 + 12);
                    }
                }
                Kind::Playlist => {
                    if let Some(i) = self.pl.selected.first().copied() {
                        items = Some(self.pl_menu_for(i));
                        at = (20, 23 + i.saturating_sub(self.pl.top).min(self.pl.visible_rows()) as i32 * gamp_ui::playlist_window::ROW + 8);
                    }
                }
                Kind::Vis => items = Some(self.drop_menu()),
                _ => {}
            }
        }
        let items = items.unwrap_or_else(|| self.main_menu());
        let at = self.win(k).map(|w| (w.pos.0 + (at.0 as f64 * w.scale() * self.size) as i32, w.pos.1 + (at.1 as f64 * w.scale() * self.size) as i32)).unwrap_or_default();
        self.open_menu(items, at, el);
        self.menu_light(0, 1, None);
    }

    /// Lights the next row of menu `level` that can be chosen, and closes what was open beside it.
    fn menu_light(&mut self, level: usize, d: isize, from: Option<usize>) {
        self.menus.truncate(level + 1);
        self.menu_still = Some(None);
        let Some(m) = self.menus.get_mut(level) else { return };
        m.hover = next(m.items.len(), from, d, |i| selectable(&m.items[i])).or(m.hover);
        m.win.dirty = true;
    }

    /// The menu the keys work in: the deepest with a row lit.
    fn menu_level(&self) -> usize {
        self.menus.iter().rposition(|m| m.hover.is_some()).unwrap_or(0)
    }

    pub(crate) fn menu_key(&mut self, key: &Key, el: Option<&ActiveEventLoop>) {
        let level = self.menu_level();
        let Some(m) = self.menus.get(level) else { return };
        let (n, hover) = (m.items.len(), m.hover);
        let into = |app: &mut App, i: usize| {
            if app.menus.len() <= level + 1 || app.menus[level].child_of != Some(i) {
                app.menus.truncate(level + 1);
                app.menu_sub(level, i, el);
            }
            app.menu_light(level + 1, 1, None);
        };
        match key {
            Key::Named(NamedKey::ArrowDown) => self.menu_light(level, 1, hover),
            Key::Named(NamedKey::ArrowUp) => self.menu_light(level, -1, hover),
            Key::Named(NamedKey::Home | NamedKey::PageUp) => self.menu_light(level, 1, None),
            Key::Named(NamedKey::End | NamedKey::PageDown) => self.menu_light(level, -1, None),
            Key::Named(NamedKey::Escape) if level == 0 => self.close_menus(),
            Key::Named(NamedKey::ArrowLeft | NamedKey::Escape) if level > 0 => {
                self.menus.truncate(level);
                self.menu_still = Some(None);
                self.menu_focus(level - 1);
            }
            Key::Named(k @ (NamedKey::ArrowRight | NamedKey::Enter | NamedKey::Space)) => {
                let Some(i) = hover else { return };
                match m.items[i].clone() {
                    Item::Submenu { .. } => into(self, i),
                    Item::Action { id, enabled: true, .. } if *k != NamedKey::ArrowRight => {
                        self.close_menus();
                        self.menu_action(&id, el);
                    }
                    _ => {}
                }
            }
            // A letter: the next row that starts with it.
            Key::Character(c) => {
                let c = c.to_lowercase();
                if let Some(i) = next(n, hover, 1, |i| selectable(&m.items[i]) && menu::label(&m.items[i]).to_lowercase().starts_with(&c)) {
                    self.menus.truncate(level + 1);
                    self.menu_still = Some(None);
                    self.menus[level].hover = Some(i);
                    self.menus[level].win.dirty = true;
                }
            }
            _ => {}
        }
    }

    /// A menu that opens under a resting pointer sends "the pointer is here":
    /// that mustn't take the row the keys lit. True until the pointer moves.
    pub(crate) fn menu_rests(&mut self, level: usize) -> bool {
        let Some(at) = self.menu_still else { return false };
        let Some(p) = self.menus.get(level).map(|m| m.win.global_cursor()) else { return false };
        match at {
            None => self.menu_still = Some(Some(p)),
            Some(a) if (a.0 - p.0).abs() + (a.1 - p.1).abs() > 3.0 => self.menu_still = None,
            _ => {}
        }
        self.menu_still.is_some()
    }

    // ---- the library ------------------------------------------------------------

    /// What Tab goes through, in the order it's on the screen. The table is None.
    fn lib_stops(&self) -> Vec<Option<Hot>> {
        let v = &self.lib.view;
        let mut s = vec![Some(Hot::Tree(0))];
        if v.back {
            s.push(Some(Hot::Back));
        }
        if let Some(f) = &v.form {
            s.extend(stops(f).into_iter().map(|id| Some(Hot::Form(id))));
            return s;
        }
        if v.search_shown {
            s.push(Some(Hot::Search));
        }
        if !v.table.columns.is_empty() {
            s.push(Some(Hot::Header(0)));
        }
        s.push(None);
        s.extend(v.buttons.iter().map(|(id, _)| Some(Hot::Button(id.clone()))));
        s
    }

    /// The stop the keys are at now.
    fn lib_at(&self) -> Option<Hot> {
        match (self.lib.focus.as_deref(), &self.lib.view.focus) {
            (Some("search"), _) => Some(Hot::Search),
            (Some(id), _) => Some(Hot::Form(id.to_owned())),
            (None, f) => f.clone(),
        }
    }

    fn lib_tab(&mut self, d: isize) {
        self.lib.view.keys = true;
        let stops = self.lib_stops();
        let at = self.lib_at();
        let same = |a: &Option<Hot>, b: &Option<Hot>| match (a, b) {
            (Some(Hot::Tree(_)), Some(Hot::Tree(_))) | (Some(Hot::Header(_)), Some(Hot::Header(_))) => true,
            (a, b) => a == b,
        };
        // (A button that is gone, a server removed: on from where it was.)
        let i = match stops.iter().position(|s| same(s, &at)) {
            Some(i) => next(stops.len(), Some(i), d, |_| true).unwrap_or(0),
            None if at.is_none() => if d > 0 { 0 } else { stops.len() - 1 },
            None => self.lib.stop.min(stops.len() - 1),
        };
        self.lib.stop = i;
        self.lib_go(stops[i].clone());
    }

    /// Puts the keys at one stop.
    fn lib_go(&mut self, to: Option<Hot>) {
        let field = match &to {
            Some(Hot::Search) => Some("search".to_owned()),
            Some(Hot::Form(id)) if self.lib.fields.contains_key(id) => Some(id.clone()),
            _ => None,
        };
        self.lib_focus(field.clone());
        match to {
            Some(Hot::Tree(_)) => {
                let i = self.lib.view.tree.iter().position(|t| t.selected).unwrap_or(0);
                self.lib_tree_at(i);
            }
            None if self.lib.view.table.selected.is_empty() && !self.lib.items.is_empty() => self.lib_row(0, false),
            to => self.lib.view.focus = to.clone().filter(|_| field.is_none()),
        }
        if let Some(Hot::Form(id)) = self.lib_at() {
            // Scrolled into view.
            if let Some((top, h, room)) = lw::form_place(&self.skin, &self.lib.view, &id) {
                let s = self.lib.view.form_scroll;
                self.lib.view.form_scroll = if top < s + 6 { (top - 6).max(0) } else if top + h + 6 > s + room { top + h + 6 - room } else { s };
            }
        }
        self.mark(Kind::Library);
    }

    fn lib_tree_at(&mut self, i: usize) {
        let v = &mut self.lib.view;
        let i = i.min(v.tree.len().saturating_sub(1));
        v.focus = Some(Hot::Tree(i));
        v.tree_top = v.tree_top.min(i).max((i + 1).saturating_sub(v.tree_rows()));
        self.mark(Kind::Library);
    }

    /// Row `i` of the table, in view; `extend`: the selection reaches to it.
    fn lib_row(&mut self, i: usize, extend: bool) {
        let from = self.lib.anchor.filter(|_| extend).unwrap_or(i);
        self.lib.view.table.selected = (from.min(i)..=from.max(i)).collect::<BTreeSet<_>>();
        self.lib.anchor = Some(from);
        self.lib.cursor = i;
        let rows = self.lib.view.visible_rows();
        let t = &mut self.lib.view.table;
        t.top = t.top.min(i).max((i + 1).saturating_sub(rows));
        self.mark(Kind::Library);
    }

    /// Tab, and the keys of whatever it went to; true if the key was used.
    pub(crate) fn lib_nav(&mut self, key: &Key) -> bool {
        let Key::Named(key) = key else { return false };
        if self.modifiers.control_key() || self.modifiers.super_key() || self.modifiers.alt_key() {
            return false;
        }
        let shift = self.modifiers.shift_key();
        if *key == NamedKey::Tab {
            self.lib_tab(if shift { -1 } else { 1 });
            return true;
        }
        if self.lib.focus.is_some() {
            // Down from the search box: into the list.
            if *key == NamedKey::ArrowDown && self.lib.focus.as_deref() == Some("search") {
                self.lib_go(None);
                return true;
            }
            return false;
        }
        let press = matches!(key, NamedKey::Enter | NamedKey::Space);
        match self.lib.view.focus.clone() {
            Some(_) if *key == NamedKey::Escape => {
                self.lib.view.focus = None;
                self.mark(Kind::Library);
                return true;
            }
            Some(Hot::Tree(i)) => return self.lib_tree_key(i, key),
            Some(Hot::Header(c)) => {
                let n = self.lib.view.table.columns.len().max(1);
                match key {
                    NamedKey::ArrowLeft => self.lib.view.focus = Some(Hot::Header((c + n - 1) % n)),
                    NamedKey::ArrowRight => self.lib.view.focus = Some(Hot::Header((c + 1) % n)),
                    NamedKey::ArrowDown => self.lib_go(None),
                    _ if press => self.lib_click_header(c),
                    _ => return false,
                }
                self.mark(Kind::Library);
                return true;
            }
            Some(h) if press => {
                match h {
                    Hot::Back => {
                        self.lib.view.focus = None;
                        if let Some(prev) = self.lib.trail.pop() {
                            self.lib_open(prev, false);
                        }
                    }
                    Hot::Button(id) => self.lib_button(&id),
                    Hot::Form(id) => self.lib_form_action(&id),
                    _ => {}
                }
                return true;
            }
            _ => {}
        }
        if self.lib.page == Page::Settings {
            let max = lw::max_form_scroll(&self.skin, &self.lib.view);
            let s = &mut self.lib.view.form_scroll;
            *s = match key {
                NamedKey::ArrowUp => *s - 30,
                NamedKey::ArrowDown => *s + 30,
                NamedKey::PageUp => *s - 200,
                NamedKey::PageDown => *s + 200,
                NamedKey::Home => 0,
                NamedKey::End => max,
                _ => return false,
            }
            .clamp(0, max);
            self.mark(Kind::Library);
            return true;
        }
        let page = self.lib.view.visible_rows() as isize;
        let Some(d) = (match key {
            NamedKey::ArrowUp => Some(-1),
            NamedKey::ArrowDown => Some(1),
            NamedKey::PageUp => Some(-page),
            NamedKey::PageDown => Some(page),
            NamedKey::Home => Some(isize::MIN / 2),
            NamedKey::End => Some(isize::MAX / 2),
            _ => None,
        }) else {
            return false;
        };
        let n = self.lib.items.len() as isize;
        if n > 0 {
            // (Nothing selected: Down starts at the first row, Up at the last.)
            let none = self.lib.view.table.selected.is_empty();
            let at = if none { if d > 0 { -1 } else { n } } else { self.lib.cursor as isize };
            self.lib_row((at + d).clamp(0, n - 1) as usize, shift && !none);
        }
        self.lib.view.focus = None;
        true
    }

    fn lib_tree_key(&mut self, i: usize, key: &NamedKey) -> bool {
        let tree = &self.lib.view.tree;
        let Some(row) = tree.get(i).cloned() else { return false };
        let n = tree.len();
        match key {
            NamedKey::ArrowUp => self.lib_tree_at(i.saturating_sub(1)),
            NamedKey::ArrowDown => self.lib_tree_at(i + 1),
            NamedKey::Home | NamedKey::PageUp => self.lib_tree_at(0),
            NamedKey::End | NamedKey::PageDown => self.lib_tree_at(n),
            NamedKey::ArrowRight if row.group && row.open => self.lib_tree_at(i + 1),
            // Closed: back to the group it's in.
            NamedKey::ArrowLeft if !(row.group && row.open) => {
                let up = tree[..i].iter().rposition(|t| t.depth < row.depth).unwrap_or(i);
                self.lib_tree_at(up);
            }
            NamedKey::ArrowRight if !row.group => {}
            NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::Enter | NamedKey::Space => {
                self.lib_tree_press(i);
                // (A search opens with its box ready to type in.)
                if self.lib.focus.is_none() {
                    self.lib_tree_at(i);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gamp_audio::OutputKind;
    use gamp_core::sources::{Item as Song, Listing};
    use winit::keyboard::ModifiersState;

    fn app() -> App {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.lib_tree();
        app
    }
    fn named(app: &mut App, k: Kind, keys: &[NamedKey]) {
        for n in keys {
            app.key_in(k, &Key::Named(*n), None, None);
        }
    }

    /// Presses `key` until it is so.
    fn until(app: &mut App, k: Kind, key: Key, so: impl Fn(&App) -> bool) {
        for _ in 0..200 {
            if so(app) {
                return;
            }
            app.key_in(k, &key, None, None);
        }
        panic!("{key:?} never got there: {:?}", app.lib_at());
    }

    #[test]
    fn a_menu_goes_by_keyboard() {
        use NamedKey::*;
        let mut app = app();
        app.key_in(Kind::Main, &Key::Named(ContextMenu), None, None);
        assert_eq!(app.menus.len(), 1);
        let first = app.menus[0].hover.expect("a row is lit");
        assert!(selectable(&app.menus[0].items[first]));
        // Every row that can be chosen, once round, never a line.
        let n = app.menus[0].items.iter().filter(|i| selectable(i)).count();
        for _ in 0..n {
            named(&mut app, Kind::Main, &[ArrowDown]);
            assert!(selectable(&app.menus[0].items[app.menus[0].hover.unwrap()]));
        }
        assert_eq!(app.menus[0].hover, Some(first));
        // Options, by its letter; into it and back.
        until(&mut app, Kind::Main, Key::Character("o".into()), |a| matches!(&a.menus[0].items[a.menus[0].hover.unwrap()], Item::Submenu { label, .. } if label == "Options"));
        let opt = app.menus[0].hover;
        named(&mut app, Kind::Main, &[ArrowRight]);
        assert_eq!((app.menus.len(), app.menu_level()), (2, 1));
        named(&mut app, Kind::Main, &[ArrowLeft]);
        assert_eq!((app.menus.len(), app.menus[0].hover), (1, opt));
        // Down to something, chosen with Enter: the menus close and it's done.
        named(&mut app, Kind::Main, &[Enter]);
        until(&mut app, Kind::Menu(1), Key::Named(ArrowDown), |a| matches!(&a.menus[1].items[a.menus[1].hover.unwrap()], Item::Action { id, .. } if id == "opt:top"));
        let before = app.on_top;
        named(&mut app, Kind::Menu(1), &[Enter]);
        assert!(app.menus.is_empty());
        assert_ne!(app.on_top, before);
        // Esc: one level at a time.
        named(&mut app, Kind::Main, &[ContextMenu, End, Escape]);
        assert!(app.menus.is_empty());
    }

    #[test]
    fn the_library_goes_by_keyboard() {
        use NamedKey::*;
        let mut app = app();
        let song = |i: usize| Song { url: Some(format!("/media/local/{i}")), ..Song::track(i.to_string(), format!("Song {i:03}")) };
        let page = Page::List { sid: "local".into(), node: "audio".into(), title: "Audio".into() };
        app.lib.cache.insert(page.key(), Listing { items: (0..100).map(song).collect(), ..Default::default() });
        app.lib_open(page, true);
        let sel = |a: &App| a.lib.view.table.selected.iter().copied().collect::<Vec<_>>();
        named(&mut app, Kind::Library, &[ArrowDown, ArrowDown]);
        assert_eq!(sel(&app), [1]);
        app.modifiers = ModifiersState::SHIFT;
        named(&mut app, Kind::Library, &[ArrowDown, ArrowDown, ArrowUp]);
        assert_eq!(sel(&app), [1, 2]);
        app.modifiers = ModifiersState::empty();
        named(&mut app, Kind::Library, &[End]);
        assert_eq!(sel(&app), [99]);
        assert_eq!(app.lib.view.table.top, app.lib.view.max_top());
        named(&mut app, Kind::Library, &[Home]);
        assert_eq!((sel(&app), app.lib.view.table.top), (vec![0], 0));
        // All the way round with Tab, back at the table; and the other way.
        let n = app.lib_stops().len();
        for shift in [false, true] {
            app.modifiers = if shift { ModifiersState::SHIFT } else { ModifiersState::empty() };
            let mut seen = Vec::new();
            for _ in 0..n {
                named(&mut app, Kind::Library, &[Tab]);
                assert!(!seen.contains(&app.lib_at()), "{:?} twice", app.lib_at());
                seen.push(app.lib_at());
            }
            assert_eq!(app.lib_at(), None);
        }
        app.modifiers = ModifiersState::empty();
        // The headers sort.
        until(&mut app, Kind::Library, Key::Named(Tab), |a| matches!(a.lib.view.focus, Some(Hot::Header(_))));
        named(&mut app, Kind::Library, &[ArrowRight, Enter]);
        assert_eq!(app.lib.sort.map(|s| s.0), Some(1));
        // Up the tree to its first group: closed and open again.
        until(&mut app, Kind::Library, Key::Named(Tab), |a| matches!(a.lib.view.focus, Some(Hot::Tree(_))));
        named(&mut app, Kind::Library, &[Home]);
        until(&mut app, Kind::Library, Key::Named(ArrowDown), |a| matches!(a.lib.view.focus, Some(Hot::Tree(i)) if a.lib.view.tree[i].group));
        let Some(Hot::Tree(g)) = app.lib.view.focus else { unreachable!() };
        let was = app.lib.view.tree[g].open;
        named(&mut app, Kind::Library, &[if was { ArrowLeft } else { ArrowRight }]);
        assert_eq!((app.lib.view.tree[g].open, &app.lib.view.focus), (!was, &Some(Hot::Tree(g))));
        named(&mut app, Kind::Library, &[Space]);
        assert_eq!(app.lib.view.tree[g].open, was);
        // Its last row is Settings.
        named(&mut app, Kind::Library, &[End, Enter]);
        assert_eq!(app.lib.page, Page::Settings);
    }

    /// Option+F is ƒ on a Mac, and Alt types letters in some layouts: in a field they type.
    #[test]
    fn alt_types_in_a_field() {
        let mut app = app();
        let page = Page::List { sid: "local".into(), node: "audio".into(), title: "Audio".into() };
        app.lib_open(page, true);
        app.modifiers = ModifiersState::ALT;
        app.lib_focus(Some("search".into()));
        app.bare_key = Some(Key::Character("f".into()));
        app.key_in(Kind::Library, &Key::Character("ƒ".into()), Some("ƒ"), None);
        assert_eq!((app.lib.view.search.value.as_str(), app.menus.len()), ("ƒ", 0));
        // Anywhere else it's the menu.
        app.lib_focus(None);
        app.bare_key = Some(Key::Character("f".into()));
        app.key_in(Kind::Library, &Key::Character("ƒ".into()), Some("ƒ"), None);
        assert_eq!((app.lib.view.search.value.as_str(), app.menus.len()), ("ƒ", 1));
    }

    /// Every control in Settings, by Tab, in view when it has the keys.
    #[test]
    fn settings_go_by_keyboard() {
        let mut app = app();
        app.lib_open(Page::Settings, true);
        let ids = stops(app.lib.view.form.as_ref().unwrap());
        assert!(ids.len() > 30);
        app.lib_go(Some(Hot::Tree(0)));
        for id in &ids {
            named(&mut app, Kind::Library, &[NamedKey::Tab]);
            assert_eq!(app.lib_at(), Some(Hot::Form(id.clone())));
            app.redraw(Kind::Library);
            assert!(app.lib.hots.iter().any(|(h, _)| *h == Hot::Form(id.clone())), "{id} is out of view");
        }
        // A key taken away again.
        app.lib_go(Some(Hot::Form("keys:set:play:stop".into())));
        named(&mut app, Kind::Library, &[NamedKey::Enter]);
        assert_eq!(app.key_capture.as_deref(), Some("play:stop"));
        app.lib_form_action("keys:clear");
        assert_eq!(app.keys.key("play:stop"), "");
    }
}
