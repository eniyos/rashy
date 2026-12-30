//! macOS system-permission status, onboarding rows and pre-run readiness gating.

pub const BLOCK_MESSAGE: &str =
    "Rashy needs Accessibility and Screen Recording to see and control your Mac";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    pub accessibility: bool,
    pub screen_recording: bool,
    pub microphone: bool,
}

impl Permissions {
    pub const GRANTED: Self = Self {
        accessibility: true,
        screen_recording: true,
        microphone: true,
    };

    pub fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                accessibility: rashy_uia::ax::trusted(),
                screen_recording: rashy_cursor::screenshot::can_record_screen(),
                microphone: rashy_voice::microphone_allowed(),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::GRANTED
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionKind {
    Accessibility,
    ScreenRecording,
    Microphone,
}

impl PermissionKind {
    pub const ALL: [Self; 3] = [Self::Accessibility, Self::ScreenRecording, Self::Microphone];

    pub fn label(self) -> &'static str {
        match self {
            Self::Accessibility => "Accessibility",
            Self::ScreenRecording => "Screen Recording",
            Self::Microphone => "Microphone",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Accessibility => "See interface elements and click, type and scroll in apps.",
            Self::ScreenRecording => "Take screenshots so Rashy can see what is on your screen.",
            Self::Microphone => "Hear voice commands. Only used while listening.",
        }
    }

    pub fn settings_url(self) -> &'static str {
        match self {
            Self::Accessibility => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
            Self::ScreenRecording => "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
            Self::Microphone => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
        }
    }

    pub fn granted(self, status: Permissions) -> bool {
        match self {
            Self::Accessibility => status.accessibility,
            Self::ScreenRecording => status.screen_recording,
            Self::Microphone => status.microphone,
        }
    }
}

/// One permission row as rendered by onboarding, the guard view and Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionRow {
    pub kind: PermissionKind,
    pub label: &'static str,
    pub detail: &'static str,
    pub granted: bool,
    pub status: &'static str,
    pub settings_url: &'static str,
}

pub fn status_label(granted: bool) -> &'static str {
    if granted {
        "Granted"
    } else {
        "Not granted"
    }
}

pub fn rows(status: Permissions) -> Vec<PermissionRow> {
    PermissionKind::ALL
        .into_iter()
        .map(|kind| {
            let granted = kind.granted(status);
            PermissionRow {
                kind,
                label: kind.label(),
                detail: kind.detail(),
                granted,
                status: status_label(granted),
                settings_url: kind.settings_url(),
            }
        })
        .collect()
}

/// Accessibility and Screen Recording are required before the agent may start a run.
pub fn can_start_agent(status: Permissions) -> bool {
    status.accessibility && status.screen_recording
}

pub fn missing(status: Permissions) -> Vec<PermissionKind> {
    PermissionKind::ALL
        .into_iter()
        .filter(|kind| !kind.granted(status))
        .collect()
}

pub fn all_granted(status: Permissions) -> bool {
    missing(status).is_empty()
}

/// Triggers each macOS prompt, then opens System Settings for anything still off.
pub fn request_all() -> Permissions {
    #[cfg(target_os = "macos")]
    {
        rashy_uia::ax::request_access();
        rashy_cursor::screenshot::request_screen_recording();
        rashy_voice::request_microphone_access();
        let status = Permissions::current();
        // Open least-blocking panes first so Settings ends on Accessibility when everything is missing.
        for kind in missing(status).into_iter().rev() {
            open_settings(kind);
        }
        status
    }
    #[cfg(not(target_os = "macos"))]
    {
        Permissions::GRANTED
    }
}

pub fn open_settings(kind: PermissionKind) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg(kind.settings_url())
            .spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_map_status_to_granted_labels() {
        let status = Permissions {
            accessibility: true,
            screen_recording: false,
            microphone: false,
        };
        let rows = rows(status);
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].label, rows[0].granted, rows[0].status), ("Accessibility", true, "Granted"));
        assert_eq!((rows[1].label, rows[1].granted, rows[1].status), ("Screen Recording", false, "Not granted"));
        assert_eq!((rows[2].label, rows[2].granted, rows[2].status), ("Microphone", false, "Not granted"));
        assert_eq!(status_label(true), "Granted");
        assert_eq!(status_label(false), "Not granted");
        assert_eq!(BLOCK_MESSAGE, "Rashy needs Accessibility and Screen Recording to see and control your Mac");
    }

    #[test]
    fn run_requires_accessibility_and_screen_recording_not_microphone() {
        let base = Permissions {
            accessibility: true,
            screen_recording: true,
            microphone: false,
        };
        assert!(can_start_agent(base), "microphone is optional for a run");
        assert!(!can_start_agent(Permissions { accessibility: false, ..base }));
        assert!(!can_start_agent(Permissions { screen_recording: false, ..base }));
        assert!(!can_start_agent(Permissions { accessibility: false, screen_recording: false, microphone: true }));
        assert!(can_start_agent(Permissions::GRANTED));
    }

    #[test]
    fn missing_lists_only_ungranted_permissions_in_order() {
        assert!(missing(Permissions::GRANTED).is_empty());
        assert!(all_granted(Permissions::GRANTED));

        let only_mic = Permissions { microphone: false, ..Permissions::GRANTED };
        assert_eq!(missing(only_mic), vec![PermissionKind::Microphone]);
        assert!(!all_granted(only_mic));

        let none = Permissions { accessibility: false, screen_recording: false, microphone: false };
        assert_eq!(
            missing(none),
            vec![
                PermissionKind::Accessibility,
                PermissionKind::ScreenRecording,
                PermissionKind::Microphone
            ]
        );
        assert!(!all_granted(none));
    }

    #[test]
    fn settings_urls_point_to_matching_privacy_panes() {
        assert_eq!(
            PermissionKind::Accessibility.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        );
        assert_eq!(
            PermissionKind::ScreenRecording.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        );
        assert_eq!(
            PermissionKind::Microphone.settings_url(),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        );
        assert!(rows(Permissions::GRANTED).iter().all(|r| r.granted && r.status == "Granted"));
    }
}
