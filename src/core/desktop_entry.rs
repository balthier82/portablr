//! Rewrites the `.desktop` file shipped inside an AppImage so that it starts
//! the AppImage from its location on disk (Builder pattern).

use std::path::Path;

pub struct DesktopEntryBuilder {
    source: String,
    exec: Option<String>,
    icon: Option<String>,
    extra: Vec<(String, String)>,
}

impl DesktopEntryBuilder {
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            exec: None,
            icon: None,
            extra: Vec::new(),
        }
    }

    /// Every `Exec` line will start this program instead of the bundled one.
    pub fn exec_program(mut self, program: &Path) -> Self {
        self.exec = Some(quote(&program.to_string_lossy()));
        self
    }

    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Adds a key to the `[Desktop Entry]` group.
    pub fn key(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra.push((key.into(), value.into()));
        self
    }

    /// The `Icon=` value declared by the source file.
    pub fn declared_icon(source: &str) -> Option<String> {
        main_group_lines(source)
            .find_map(|line| line.strip_prefix("Icon="))
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    }

    /// The untranslated `Name=` value declared by the source file.
    pub fn declared_name(source: &str) -> Option<String> {
        main_group_lines(source)
            .find_map(|line| line.strip_prefix("Name="))
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    }

    pub fn build(self) -> String {
        let mut out = String::with_capacity(self.source.len() + 256);
        let mut group = String::new();
        let mut extras_written = false;
        for line in self.source.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                if group == "[Desktop Entry]" && !extras_written {
                    self.write_extras(&mut out);
                    extras_written = true;
                }
                group = trimmed.to_owned();
                out.push_str(trimmed);
                out.push('\n');
                continue;
            }
            let key = trimmed.split('=').next().unwrap_or("").trim();
            match key {
                "Exec" => {
                    if let (Some(program), Some(value)) = (&self.exec, trimmed.split_once('=')) {
                        out.push_str(&format!("Exec={}\n", replace_program(value.1, program)));
                        continue;
                    }
                }
                "TryExec" if self.exec.is_some() => continue,
                "Icon" if group == "[Desktop Entry]" && self.icon.is_some() => {
                    out.push_str(&format!(
                        "Icon={}\n",
                        self.icon.as_deref().unwrap_or_default()
                    ));
                    continue;
                }
                _ if group == "[Desktop Entry]" && self.extra.iter().any(|(k, _)| k == key) => {
                    continue;
                }
                _ => {}
            }
            out.push_str(line);
            out.push('\n');
        }
        if !extras_written && group == "[Desktop Entry]" {
            self.write_extras(&mut out);
        }
        out
    }

    fn write_extras(&self, out: &mut String) {
        while out.ends_with("\n\n") {
            out.pop();
        }
        for (key, value) in &self.extra {
            out.push_str(&format!("{key}={value}\n"));
        }
    }
}

fn main_group_lines(source: &str) -> impl Iterator<Item = &str> {
    let mut in_main = false;
    source.lines().map(str::trim).filter(move |line| {
        if line.starts_with('[') {
            in_main = *line == "[Desktop Entry]";
            return false;
        }
        in_main
    })
}

/// Replaces the first word of an `Exec` value, keeping its arguments.
fn replace_program(value: &str, program: &str) -> String {
    let value = value.trim();
    let rest = if let Some(stripped) = value.strip_prefix('"') {
        match stripped.find('"') {
            Some(end) => &stripped[end + 1..],
            None => "",
        }
    } else {
        value
            .split_once(char::is_whitespace)
            .map(|(_, r)| r)
            .unwrap_or("")
    };
    let rest = rest.trim();
    if rest.is_empty() {
        program.to_owned()
    } else {
        format!("{program} {rest}")
    }
}

/// Quotes a path following the Desktop Entry specification.
fn quote(path: &str) -> String {
    let mut out = String::from('"');
    for ch in path.chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "[Desktop Entry]\nName=Demo\nExec=demo %U\nTryExec=demo\nIcon=demo\nType=Application\n\n[Desktop Action New]\nName=New\nExec=\"demo bin\" --new\n";

    #[test]
    fn rewrites_exec_and_icon() {
        let out = DesktopEntryBuilder::new(SOURCE)
            .exec_program(Path::new("/home/me/Apps/Demo.AppImage"))
            .icon("/icons/demo.png")
            .key("X-Portablr-AppImage", "/home/me/Apps/Demo.AppImage")
            .build();
        assert!(out.contains("Exec=\"/home/me/Apps/Demo.AppImage\" %U\n"));
        assert!(out.contains("Exec=\"/home/me/Apps/Demo.AppImage\" --new\n"));
        assert!(out.contains("Icon=/icons/demo.png\n"));
        assert!(!out.contains("TryExec"));
        assert!(out.contains("Type=Application\nX-Portablr-AppImage=/home/me/Apps/Demo.AppImage\n[Desktop Action New]"));
    }

    #[test]
    fn reads_declared_icon() {
        assert_eq!(
            DesktopEntryBuilder::declared_icon(SOURCE).as_deref(),
            Some("demo")
        );
        assert_eq!(
            DesktopEntryBuilder::declared_name(SOURCE).as_deref(),
            Some("Demo")
        );
    }
}
