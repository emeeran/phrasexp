//! Layout-aware keycode → character translation for the evdev listener (7.1).
//!
//! evdev reports raw keycodes. Mapping them through a fixed US table broke typing on
//! AZERTY, QWERTZ, Dvorak and every other layout: abbreviations never matched and
//! spellcheck saw garbage. This module runs the codes through xkbcommon with the
//! user's layout, tracking modifiers (Shift, AltGr, Caps) across all keyboards.
//!
//! Layout source, first match wins: `XKB_DEFAULT_LAYOUT` / `_VARIANT` / `_OPTIONS`,
//! `/etc/default/keyboard` (Debian/Ubuntu), `localectl status`, then `us`. With
//! several layouts configured, the first one is used (group switching isn't tracked).

use std::sync::{Mutex, OnceLock};

use xkbcommon::xkb;

/// Keyboard layout names (RMLVO minus rules/model).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Layout {
    pub layout: String,
    pub variant: String,
    pub options: String,
}

struct Translator {
    state: xkb::State,
}

// SAFETY: libxkbcommon objects aren't thread-safe, but they may move between threads;
// every access goes through the Mutex below, so only one thread touches the state.
unsafe impl Send for Translator {}

static TRANSLATOR: OnceLock<Mutex<Option<Translator>>> = OnceLock::new();

fn translator() -> &'static Mutex<Option<Translator>> {
    TRANSLATOR.get_or_init(|| {
        let layout = detect_layout();
        let t = build(&layout);
        match &t {
            Some(_) => crate::debug_log(&format!("xkb: using layout {layout:?}")),
            None => crate::log_warn!("xkb: could not load layout {layout:?}; using the US key table"),
        }
        Mutex::new(t)
    })
}

fn build(l: &Layout) -> Option<Translator> {
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let opts = (!l.options.is_empty()).then(|| l.options.clone());
    let keymap = xkb::Keymap::new_from_names(
        &ctx,
        "",
        "",
        l.layout.as_str(),
        l.variant.as_str(),
        opts,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )?;
    Some(Translator { state: xkb::State::new(&keymap) })
}

/// Feed one evdev key event (code, value 0=up 1=down). Returns the character a press
/// produces in the current layout and modifier state, when it is a single printable
/// character. Releases (and presses of modifiers) update state and return None.
pub fn feed(code: u16, value: i32) -> Option<char> {
    let mut g = translator().lock().unwrap_or_else(|e| e.into_inner());
    let t = g.as_mut()?;
    let kc = xkb::Keycode::new(u32::from(code) + 8); // evdev → XKB keycode offset
    let out = if value == 1 {
        single_printable(&t.state.key_get_utf8(kc))
    } else {
        None
    };
    let dir = if value == 0 { xkb::KeyDirection::Up } else { xkb::KeyDirection::Down };
    t.state.update_key(kc, dir);
    out
}

fn single_printable(s: &str) -> Option<char> {
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) if !c.is_control() => Some(c),
        _ => None,
    }
}

/// Work out the user's configured layout (see module docs).
pub fn detect_layout() -> Layout {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    if let Some(layout) = env("XKB_DEFAULT_LAYOUT") {
        return first_layout(Layout {
            layout,
            variant: env("XKB_DEFAULT_VARIANT").unwrap_or_default(),
            options: env("XKB_DEFAULT_OPTIONS").unwrap_or_default(),
        });
    }
    if let Ok(text) = std::fs::read_to_string("/etc/default/keyboard") {
        if let Some(l) = parse_default_keyboard(&text) {
            return first_layout(l);
        }
    }
    if let Ok(out) = std::process::Command::new("localectl").arg("status").output() {
        if let Some(l) = parse_localectl(&String::from_utf8_lossy(&out.stdout)) {
            return first_layout(l);
        }
    }
    Layout { layout: "us".into(), ..Default::default() }
}

/// `us,de` / `,nodeadkeys` → the first layout and its variant.
fn first_layout(l: Layout) -> Layout {
    let first = |s: &str| s.split(',').next().unwrap_or("").trim().to_string();
    Layout { layout: first(&l.layout), variant: first(&l.variant), options: l.options }
}

/// Parse `/etc/default/keyboard` (`XKBLAYOUT="de"` …).
fn parse_default_keyboard(text: &str) -> Option<Layout> {
    let get = |key: &str| {
        text.lines().find_map(|line| {
            let v = line.trim().strip_prefix(key)?.strip_prefix('=')?;
            Some(v.trim().trim_matches('"').to_string())
        })
    };
    let layout = get("XKBLAYOUT").filter(|l| !l.is_empty())?;
    Some(Layout {
        layout,
        variant: get("XKBVARIANT").unwrap_or_default(),
        options: get("XKBOPTIONS").unwrap_or_default(),
    })
}

/// Parse `localectl status` (`X11 Layout: fr`, `X11 Variant: azerty`).
fn parse_localectl(text: &str) -> Option<Layout> {
    let get = |key: &str| {
        text.lines().find_map(|line| {
            let v = line.trim().strip_prefix(key)?.trim_start().strip_prefix(':')?;
            Some(v.trim().to_string())
        })
    };
    let layout = get("X11 Layout").filter(|l| !l.is_empty() && l != "n/a")?;
    Some(Layout {
        layout,
        variant: get("X11 Variant").unwrap_or_default(),
        options: get("X11 Options").unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translate(layout: &str, variant: &str, keys: &[(u16, i32)]) -> String {
        let mut t = build(&Layout { layout: layout.into(), variant: variant.into(), ..Default::default() })
            .expect("layout loads");
        let mut out = String::new();
        for &(code, value) in keys {
            let kc = xkb::Keycode::new(u32::from(code) + 8);
            if value == 1 {
                if let Some(c) = single_printable(&t.state.key_get_utf8(kc)) {
                    out.push(c);
                }
            }
            t.state.update_key(kc, if value == 0 { xkb::KeyDirection::Up } else { xkb::KeyDirection::Down });
        }
        out
    }

    // evdev codes: Q=16 W=17 Y=21 Z=44 A=30 LEFTSHIFT=42 1=2
    const TAP: fn(u16) -> [(u16, i32); 2] = |c| [(c, 1), (c, 0)];

    #[test]
    fn azerty_and_qwertz_produce_their_own_letters() {
        let keys: Vec<_> = [16u16, 17, 21].iter().flat_map(|&c| TAP(c)).collect();
        assert_eq!(translate("us", "", &keys), "qwy");
        assert_eq!(translate("fr", "", &keys), "azy");
        assert_eq!(translate("de", "", &keys), "qwz");
    }

    #[test]
    fn shift_is_tracked_across_events() {
        let keys = [(42, 1), (30, 1), (30, 0), (42, 0), (30, 1), (30, 0)];
        assert_eq!(translate("us", "", &keys), "Aa");
        // On AZERTY the digit row needs Shift for digits: unshifted 1 is '&'.
        assert_eq!(translate("fr", "", &TAP(2)), "&");
    }

    #[test]
    fn layout_sources_parse() {
        let deb = "XKBMODEL=\"pc105\"\nXKBLAYOUT=\"de,us\"\nXKBVARIANT=\"nodeadkeys,\"\nXKBOPTIONS=\"\"\n";
        let l = first_layout(parse_default_keyboard(deb).unwrap());
        assert_eq!((l.layout.as_str(), l.variant.as_str()), ("de", "nodeadkeys"));
        let lc = "   System Locale: LANG=fr_FR.UTF-8\n       VC Keymap: fr\n      X11 Layout: fr\n     X11 Variant: azerty\n";
        assert_eq!(parse_localectl(lc).unwrap().layout, "fr");
        assert!(parse_localectl("X11 Layout: n/a\n").is_none());
    }
}
