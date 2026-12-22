//! Shortcuts: reading "Ctrl+Shift+F10", and finding the action of a key.

use std::collections::BTreeMap;

use egui::{Event, Key, Modifiers};

use crate::ext::Action;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: Key,
}

impl Shortcut {
    pub fn parse(text: &str) -> Option<Self> {
        let mut out = Self {
            ctrl: false,
            shift: false,
            alt: false,
            key: Key::Escape,
        };
        let mut key = None;
        for part in text.split('+') {
            match part.trim() {
                "Ctrl" | "Cmd" => out.ctrl = true,
                "Shift" => out.shift = true,
                "Alt" | "Option" => out.alt = true,
                k => key = Some(Key::from_name(k)?),
            }
        }
        out.key = key?;
        Some(out)
    }

    pub fn of(key: Key, m: Modifiers) -> Self {
        Self {
            ctrl: m.command || m.ctrl,
            shift: m.shift,
            alt: m.alt,
            key,
        }
    }

    pub fn text(self) -> String {
        let mut out = String::new();
        let mac = cfg!(target_os = "macos");
        for (on, name) in [
            (self.ctrl, if mac { "Cmd" } else { "Ctrl" }),
            (self.alt, if mac { "Option" } else { "Alt" }),
            (self.shift, "Shift"),
        ] {
            if on {
                out.push_str(name);
                out.push('+');
            }
        }
        // Signs as signs: "Ctrl+/", not "Ctrl+Slash".
        out + if is_sign(self.key) {
            self.key.symbol_or_name()
        } else {
            self.key.name()
        }
    }
}

/// Signs that need Shift or AltGr on many keyboards.
fn is_sign(key: Key) -> bool {
    matches!(
        key,
        Key::Slash
            | Key::Backslash
            | Key::OpenBracket
            | Key::CloseBracket
            | Key::Plus
            | Key::Equals
            | Key::Minus
            | Key::Backtick
            | Key::Semicolon
            | Key::Quote
            | Key::Comma
            | Key::Period
    )
}

#[derive(Default)]
pub struct Keymap {
    list: Vec<(Shortcut, usize)>,
}

impl Keymap {
    pub fn new(actions: &[Action], own: &BTreeMap<String, String>) -> Self {
        let mut list = Vec::new();
        for (i, a) in actions.iter().enumerate() {
            let keys = own.get(&a.id).map_or(a.keys, String::as_str);
            list.extend(keys.split_whitespace().filter_map(Shortcut::parse).map(|s| (s, i)));
        }
        Self { list }
    }

    /// The first shortcut of an action, as text.
    pub fn text(&self, action: usize) -> String {
        self.list
            .iter()
            .find(|(_, a)| *a == action)
            .map(|(s, _)| s.text())
            .unwrap_or_default()
    }

    /// Every action a key could mean, the best first.
    pub fn find(&self, s: Shortcut) -> Vec<usize> {
        let exact: Vec<usize> = self.list.iter().filter(|(k, _)| *k == s).map(|(_, a)| *a).collect();
        if !exact.is_empty() || !is_sign(s.key) || !(s.ctrl || s.alt) {
            return exact;
        }
        let near = |k: &Shortcut| k.key == s.key && k.ctrl == s.ctrl && !k.shift;
        self.list.iter().filter(|(k, _)| near(k)).map(|(_, a)| *a).collect()
    }
}

/// In a slow moment one frame can hold letters and the shortcut pressed after
/// them. Shortcuts run first in a frame, so the shortcut and all after it is
/// cut off for the next one: Ctrl+S must save the last letter too.
pub fn after_typing(events: &mut Vec<Event>) -> Vec<Event> {
    let command = |e: &Event| match e {
        Event::Key {
            pressed: true,
            modifiers: m,
            ..
        } => m.ctrl || m.command || m.alt,
        Event::Copy | Event::Cut | Event::Paste(_) => true,
        _ => false,
    };
    let typed = events
        .iter()
        .position(|e| matches!(e, Event::Text(_) | Event::Ime(_)))
        .unwrap_or(events.len());
    match events[typed..].iter().position(command) {
        Some(n) => events.split_off(typed + n),
        None => Vec::new(),
    }
}

/// Notices Shift pressed twice, with nothing in between.
#[derive(Default)]
pub struct DoubleShift {
    down: bool,
    clean: bool,
    last: Option<f64>,
}

impl DoubleShift {
    pub fn see(&mut self, events: &[Event], now: Modifiers, time: f64) -> bool {
        let is_shift = |k: &Key| matches!(k, Key::ShiftLeft | Key::ShiftRight);
        let other_event = |e: &Event| {
            matches!(e, Event::Key { key, pressed: true, .. } if !is_shift(key))
                || matches!(
                    e,
                    Event::Text(_) | Event::PointerButton { .. } | Event::Copy | Event::Cut | Event::Paste(_)
                )
        };
        let mut hit = false;
        // The Shift key's own presses, in order: two taps in one slow frame still count.
        if events
            .iter()
            .any(|e| matches!(e, Event::Key { key, .. } if is_shift(key)))
        {
            for e in events {
                match e {
                    Event::Key {
                        key,
                        pressed,
                        modifiers,
                        ..
                    } if is_shift(key) => {
                        if *pressed && !self.down {
                            self.clean = !(modifiers.ctrl || modifiers.alt || modifiers.command);
                        } else if !*pressed && self.down && self.clean {
                            hit |= self.release(time);
                        }
                        self.down = *pressed;
                    }
                    e if other_event(e) => {
                        self.clean = false;
                        self.last = None;
                    }
                    _ => {}
                }
            }
            return hit;
        }
        // Without such events: what is held at the end of the frame.
        let other = events.iter().any(other_event) || now.ctrl || now.alt || now.command;
        if other {
            self.clean = false;
            self.last = None;
        }
        if now.shift && !self.down {
            self.clean = !other;
        } else if !now.shift && self.down && self.clean {
            hit = self.release(time);
        }
        self.down = now.shift;
        hit
    }

    /// Shift let go: the second time within a short while is a double press.
    fn release(&mut self, time: f64) -> bool {
        let hit = self.last.is_some_and(|t| time - t < 0.45);
        self.last = if hit { None } else { Some(time) };
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_shift_taps_are_seen_even_in_one_frame() {
        let k = |pressed| Event::Key {
            key: Key::ShiftLeft,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::SHIFT,
        };
        let none = Modifiers::NONE;
        // All four in one frame.
        let mut d = DoubleShift::default();
        assert!(d.see(&[k(true), k(false), k(true), k(false)], none, 1.0));
        // One tap per frame.
        let mut d = DoubleShift::default();
        assert!(!d.see(&[k(true), k(false)], none, 1.0));
        assert!(d.see(&[k(true), k(false)], none, 1.2));
        // Too slow, or with a letter between: no.
        let mut d = DoubleShift::default();
        assert!(!d.see(&[k(true), k(false)], none, 1.0));
        assert!(!d.see(&[k(true), k(false)], none, 2.0));
        let mut d = DoubleShift::default();
        assert!(!d.see(
            &[k(true), k(false), Event::Text("a".into()), k(true), k(false)],
            none,
            1.0
        ));
    }

    #[test]
    fn shortcuts_read_and_write() {
        let s = Shortcut::parse("Ctrl+Shift+F10").expect("reads");
        assert_eq!((s.ctrl, s.shift, s.alt, s.key), (true, true, false, Key::F10));
        assert_eq!(Shortcut::parse("Ctrl+"), None);
        assert_eq!(Shortcut::parse(&s.text()), Some(s));
    }

    #[test]
    fn signs_work_where_they_need_shift() {
        let a = [Action::new("c", "Comment", "", "Ctrl+Slash", |_| {})];
        let k = Keymap::new(&a, &BTreeMap::new());
        let typed = Shortcut {
            ctrl: true,
            shift: true,
            alt: false,
            key: Key::Slash,
        };
        assert_eq!(k.find(typed), vec![0]);
        assert!(k.find(Shortcut { ctrl: false, ..typed }).is_empty());
    }

    #[test]
    fn a_shortcut_waits_for_the_letters_before_it() {
        let key = |modifiers| Event::Key {
            key: Key::S,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let text = || Event::Text("e".into());
        let mut all = vec![key(Modifiers::NONE), text(), key(Modifiers::CTRL), text()];
        assert_eq!(after_typing(&mut all), vec![key(Modifiers::CTRL), text()]);
        assert_eq!(all, vec![key(Modifiers::NONE), text()]);
        // Nothing waits for ever, and a lone shortcut does not wait.
        let mut rest = vec![key(Modifiers::CTRL), text()];
        assert!(after_typing(&mut rest).is_empty());
        assert_eq!(rest.len(), 2);
    }

    #[test]
    fn two_shifts_are_noticed_but_not_typing() {
        let (up, down) = (Modifiers::NONE, Modifiers::SHIFT);
        let mut d = DoubleShift::default();
        let mut go = |m, t, e: &[Event]| d.see(e, m, t);
        let key = Event::Key {
            key: Key::ShiftLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: down,
        };
        assert!(!go(down, 0.0, &[key]) && !go(up, 0.1, &[]) && !go(down, 0.2, &[]));
        assert!(go(up, 0.3, &[]));
        assert!(!go(down, 1.0, &[]));
        go(down, 1.1, &[Event::Text("A".into())]);
        assert!(!go(up, 1.2, &[]) && !go(down, 1.3, &[]) && !go(up, 1.4, &[]));
    }
}
