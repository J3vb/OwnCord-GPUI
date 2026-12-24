//! Which system this is, for the log and a report: its version, and on Linux
//! the desktop and what puts the windows on the screen. Nothing here names
//! the user or the computer.

/// The system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct System {
    /// Its name and version: `Fedora Linux 43 (Workstation Edition)`,
    /// `Windows 10.0.26100`. Empty when it does not say.
    pub version: String,
    /// The desktop, as it calls itself (`ubuntu:GNOME`); Linux only.
    pub desktop: Option<String>,
    /// `Wayland` or `X11`, as GPUI chooses; Linux only.
    pub window_system: Option<&'static str>,
}

impl System {
    /// Asks the system. Reads one small file on Linux.
    #[must_use]
    pub fn read() -> Self {
        #[cfg(target_os = "linux")]
        return Self::of(&os_release(), |name| std::env::var(name).ok());
        #[cfg(windows)]
        return Self {
            version: windows_version().map_or_else(String::new, |[major, minor, build]| {
                format!("Windows {major}.{minor}.{build}")
            }),
            ..Self::default()
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        Self::default()
    }

    #[cfg(any(test, target_os = "linux"))]
    fn of(release: &str, var: impl Fn(&str) -> Option<String>) -> Self {
        let set = |name| var(name).filter(|v| !v.is_empty());
        let shown = |on: &str| short(on.trim().trim_matches(['"', '\'']));
        let field = |name: &str| {
            release
                .lines()
                .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
        };
        let version = field("PRETTY_NAME").or_else(|| field("NAME"));
        Self {
            version: version.map(shown).unwrap_or_default(),
            desktop: set("XDG_CURRENT_DESKTOP").as_deref().map(shown),
            window_system: if set("WAYLAND_DISPLAY").is_some() {
                Some("Wayland")
            } else {
                set("DISPLAY").map(|_| "X11")
            },
        }
    }
}

/// What others wrote, on one line and not too long.
#[cfg(any(test, target_os = "linux"))]
fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// The first of the places where a distribution describes itself.
#[cfg(target_os = "linux")]
fn os_release() -> String {
    ["/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
}

/// The version of Windows: major, minor and build.
#[cfg(windows)]
pub(crate) fn windows_version() -> Option<[u32; 3]> {
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: crate::com::size::<OSVERSIONINFOW>(),
        ..OSVERSIONINFOW::default()
    };
    // SAFETY: the structure says its size.
    let known = unsafe { RtlGetVersion(&raw mut version) };
    known.is_ok().then_some([
        version.dwMajorVersion,
        version.dwMinorVersion,
        version.dwBuildNumber,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(release: &str, vars: &[(&str, &str)]) -> System {
        System::of(release, |name| {
            let found = vars.iter().find(|(n, _)| *n == name)?;
            Some(found.1.to_owned())
        })
    }

    #[test]
    fn a_linux_says_its_name_its_desktop_and_its_window_system() {
        let release = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nPRETTY_NAME=\"Ubuntu 24.04.3 LTS\"\n";
        let gnome = [
            ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME"),
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("DISPLAY", ":0"),
        ];
        assert_eq!(
            system(release, &gnome),
            System {
                version: "Ubuntu 24.04.3 LTS".into(),
                desktop: Some("ubuntu:GNOME".into()),
                window_system: Some("Wayland"),
            }
        );
        // Without quotes and without the long name, on X11.
        let x11 = [("WAYLAND_DISPLAY", ""), ("DISPLAY", ":1")];
        assert_eq!(
            system("NAME=Void\n", &x11),
            System {
                version: "Void".into(),
                desktop: None,
                window_system: Some("X11"),
            }
        );
        assert_eq!(system("", &[]), System::default());
        let long = system(&format!("NAME={}", "x".repeat(500)), &[]);
        assert_eq!(long.version.len(), 80);
    }

    #[test]
    fn this_system_says_which_it_is() {
        let version = System::read().version;
        assert!(version.contains(|c: char| c.is_alphanumeric()));
        assert_eq!(cfg!(windows), version.starts_with("Windows "), "{version}");
    }
}
