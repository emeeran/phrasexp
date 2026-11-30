//! Linux setup check (7.6). On Wayland, PhraseXp reads keys from `/dev/input` (evdev)
//! and types through `ydotool`/`ydotoold` (uinput). Each piece fails silently when
//! missing, which made installing on Ubuntu the top support hurdle. This runs each
//! check and pairs a failure with the exact command that fixes it.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SetupCheck {
    pub id: &'static str,
    pub label: &'static str,
    pub ok: bool,
    /// Optional checks only affect extras; a failing one isn't an error.
    pub optional: bool,
    pub detail: String,
    /// Copy-paste fix, shown when `ok` is false.
    pub fix: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupReport {
    pub session: String,
    pub checks: Vec<SetupCheck>,
}

fn on_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

fn any_input_device_readable() -> (bool, usize) {
    let Ok(rd) = std::fs::read_dir("/dev/input") else { return (false, 0) };
    let mut total = 0;
    let mut readable = 0;
    for e in rd.filter_map(Result::ok) {
        if e.file_name().to_string_lossy().starts_with("event") {
            total += 1;
            if std::fs::File::open(e.path()).is_ok() {
                readable += 1;
            }
        }
    }
    (readable > 0, total)
}

fn uinput_writable() -> bool {
    std::fs::OpenOptions::new().write(true).open("/dev/uinput").is_ok()
}

fn ydotoold_socket() -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Some(s) = std::env::var_os("YDOTOOL_SOCKET") {
        candidates.push(std::path::PathBuf::from(s));
    }
    if let Some(r) = std::env::var_os("XDG_RUNTIME_DIR") {
        candidates.push(std::path::Path::new(&r).join(".ydotool_socket"));
    }
    candidates.push("/tmp/.ydotool_socket".into());
    candidates.into_iter().find(|p| p.exists())
}

/// Session type as the injector sees it.
pub fn session_type() -> String {
    std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() { "wayland" } else { "unknown" }.into()
    })
}

/// Run every check for this machine's session.
pub fn run() -> SetupReport {
    let session = session_type();
    let wayland = session.eq_ignore_ascii_case("wayland");
    let mut checks = Vec::new();

    let (readable, total) = any_input_device_readable();
    checks.push(SetupCheck {
        id: "evdev",
        label: "Read keystrokes (/dev/input)",
        ok: readable,
        // On X11, rdev's XRecord listener works without it.
        optional: !wayland,
        detail: if readable {
            "Keyboard devices are readable.".into()
        } else if total == 0 {
            "No input devices found under /dev/input.".into()
        } else {
            format!("{total} input device(s), none readable by your user.")
        },
        fix: (!readable).then(|| {
            "sudo usermod -aG input \"$USER\"   # then log out and back in".to_string()
        }),
    });

    if wayland {
        let has = on_path("ydotool");
        checks.push(SetupCheck {
            id: "ydotool",
            label: "Typing tool (ydotool) installed",
            ok: has,
            optional: false,
            detail: if has { "ydotool found.".into() } else { "ydotool is not installed.".into() },
            fix: (!has).then(|| "sudo apt install ydotool".to_string()),
        });
        let uinput = uinput_writable();
        checks.push(SetupCheck {
            id: "uinput",
            label: "Virtual keyboard access (/dev/uinput)",
            ok: uinput,
            optional: false,
            detail: if uinput {
                "/dev/uinput is writable.".into()
            } else {
                "/dev/uinput is missing or not writable by your user.".into()
            },
            fix: (!uinput).then(|| {
                "echo 'KERNEL==\"uinput\", GROUP=\"input\", MODE=\"0660\", OPTIONS+=\"static_node=uinput\"' \\\n  | sudo tee /etc/udev/rules.d/60-uinput.rules\nsudo modprobe uinput && sudo udevadm control --reload && sudo udevadm trigger".to_string()
            }),
        });
        let sock = ydotoold_socket();
        checks.push(SetupCheck {
            id: "ydotoold",
            label: "Typing service (ydotoold) running",
            ok: sock.is_some(),
            optional: false,
            detail: match &sock {
                Some(p) => format!("Socket found at {}.", p.display()),
                None => "No ydotoold socket found; expansions can't be typed.".into(),
            },
            fix: sock.is_none().then(|| {
                "systemctl --user enable --now ydotool   # or run: ydotoold &".to_string()
            }),
        });
        let wl = on_path("wl-paste");
        checks.push(SetupCheck {
            id: "wl-paste",
            label: "Concealed-copy detection (wl-clipboard)",
            ok: wl,
            optional: true,
            detail: if wl {
                "Password-manager copies are kept out of clipboard history.".into()
            } else {
                "Without wl-paste, concealed copies can only be excluded by window title.".into()
            },
            fix: (!wl).then(|| "sudo apt install wl-clipboard".to_string()),
        });
    } else {
        let xd = on_path("xdotool");
        checks.push(SetupCheck {
            id: "xdotool",
            label: "Window detection (xdotool)",
            ok: xd,
            optional: true,
            detail: if xd {
                "Per-app phrases and exclusions can see the focused window.".into()
            } else {
                "Per-app phrases and exclusion lists need xdotool.".into()
            },
            fix: (!xd).then(|| "sudo apt install xdotool".to_string()),
        });
    }
    SetupReport { session, checks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failing_check_carries_a_fix() {
        for c in run().checks {
            assert_eq!(c.ok, c.fix.is_none(), "{}: ok={} fix={:?}", c.id, c.ok, c.fix);
            assert!(!c.detail.is_empty());
        }
    }
}
