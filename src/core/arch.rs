//! CPU architecture detection for release assets.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
    Armhf,
    I686,
    Unknown,
}

impl Arch {
    /// The architecture this binary was built for.
    pub fn host() -> Self {
        match std::env::consts::ARCH {
            "x86_64" => Self::X86_64,
            "aarch64" => Self::Aarch64,
            "arm" => Self::Armhf,
            "x86" => Self::I686,
            _ => Self::Unknown,
        }
    }

    /// Guesses the architecture from a file name such as `App-1.0-arm64.AppImage`.
    pub fn from_file_name(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        let tokens: Vec<&str> = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|token| !token.is_empty())
            .collect();
        let has = |candidates: &[&str]| tokens.iter().any(|t| candidates.contains(t));
        if lower.contains("x86_64") || lower.contains("x86-64") || has(&["amd64", "x64"]) {
            Self::X86_64
        } else if has(&["aarch64", "arm64", "armv8"]) {
            Self::Aarch64
        } else if has(&["armhf", "armv7", "armv7l", "arm"]) {
            Self::Armhf
        } else if has(&["i386", "i686", "x86", "ia32"]) {
            Self::I686
        } else {
            Self::Unknown
        }
    }

    /// Whether an asset for `self` is worth offering on this machine.
    pub fn matches_host(self) -> bool {
        self == Self::host()
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::Armhf => "armhf",
            Self::I686 => "i686",
            Self::Unknown => "unknown architecture",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_common_spellings() {
        assert_eq!(
            Arch::from_file_name("Krita-5.2.0-x86_64.AppImage"),
            Arch::X86_64
        );
        assert_eq!(Arch::from_file_name("app_1.0_amd64.AppImage"), Arch::X86_64);
        assert_eq!(Arch::from_file_name("App-arm64.AppImage"), Arch::Aarch64);
        assert_eq!(Arch::from_file_name("App-aarch64.AppImage"), Arch::Aarch64);
        assert_eq!(Arch::from_file_name("App-armhf.AppImage"), Arch::Armhf);
        assert_eq!(Arch::from_file_name("App.AppImage"), Arch::Unknown);
    }
}
