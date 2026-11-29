//! Groups the many freedesktop.org categories found in the catalog into a
//! short, GNOME Software-like list of sections.

use super::i18n::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    AudioVideo,
    Graphics,
    Productivity,
    Communication,
    Education,
    Games,
    Development,
    Utilities,
    Other,
}

impl Category {
    pub const ALL: [Category; 9] = [
        Self::AudioVideo,
        Self::Graphics,
        Self::Productivity,
        Self::Communication,
        Self::Education,
        Self::Games,
        Self::Development,
        Self::Utilities,
        Self::Other,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::AudioVideo => tr("Audio & Video"),
            Self::Graphics => tr("Graphics & Photography"),
            Self::Productivity => tr("Productivity"),
            Self::Communication => tr("Communication & News"),
            Self::Education => tr("Education & Science"),
            Self::Games => tr("Games"),
            Self::Development => tr("Developer Tools"),
            Self::Utilities => tr("Utilities & System"),
            Self::Other => tr("Other"),
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::AudioVideo => "folder-music-symbolic",
            Self::Graphics => "image-x-generic-symbolic",
            Self::Productivity => "x-office-document-symbolic",
            Self::Communication => "mail-unread-symbolic",
            Self::Education => "accessories-dictionary-symbolic",
            Self::Games => "input-gaming-symbolic",
            Self::Development => "utilities-terminal-symbolic",
            Self::Utilities => "preferences-system-symbolic",
            Self::Other => "view-more-symbolic",
        }
    }

    /// Stable identifier, used as a widget/action name.
    pub fn id(self) -> &'static str {
        match self {
            Self::AudioVideo => "audio-video",
            Self::Graphics => "graphics",
            Self::Productivity => "productivity",
            Self::Communication => "communication",
            Self::Education => "education",
            Self::Games => "games",
            Self::Development => "development",
            Self::Utilities => "utilities",
            Self::Other => "other",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }

    /// Maps one freedesktop category to a section, if it is a meaningful one.
    fn from_freedesktop(name: &str) -> Option<Self> {
        let section = match name {
            "AudioVideo" | "Audio" | "Video" | "Music" | "Player" | "Recorder" | "Midi"
            | "Mixer" | "Sequencer" | "Tuner" | "TV" | "AudioVideoEditing" | "DiscBurning" => {
                Self::AudioVideo
            }
            "Graphics" | "Photography" | "2DGraphics" | "3DGraphics" | "RasterGraphics"
            | "VectorGraphics" | "Scanning" | "OCR" | "Viewer" => Self::Graphics,
            "Office" | "Finance" | "Calendar" | "ContactManagement" | "Database" | "Dictionary"
            | "Chart" | "Email" | "Spreadsheet" | "WordProcessor" | "Presentation"
            | "ProjectManagement" | "Publishing" | "TextEditor" => Self::Productivity,
            "Network" | "Chat" | "InstantMessaging" | "IRCClient" | "Feed" | "News"
            | "WebBrowser" | "FileTransfer" | "P2P" | "VideoConference" | "Telephony"
            | "RemoteAccess" => Self::Communication,
            "Education"
            | "Science"
            | "Astronomy"
            | "Biology"
            | "Chemistry"
            | "Math"
            | "Physics"
            | "Geography"
            | "Geoscience"
            | "Languages"
            | "Engineering"
            | "Electronics"
            | "ArtificialIntelligence"
            | "DataVisualization"
            | "HamRadio"
            | "MedicalSoftware" => Self::Education,
            "Game" | "Games" | "ActionGame" | "AdventureGame" | "ArcadeGame" | "BoardGame"
            | "BlocksGame" | "CardGame" | "Emulator" | "LogicGame" | "RolePlaying" | "Shooter"
            | "Simulation" | "SportsGame" | "StrategyGame" => Self::Games,
            "Development" | "IDE" | "Debugger" | "GUIDesigner" | "RevisionControl" | "Building"
            | "WebDevelopment" | "Translation" | "Profiling" => Self::Development,
            "Utility" | "System" | "Settings" | "Security" | "Accessibility" | "Archiving"
            | "Compression" | "FileManager" | "FileTools" | "Filesystem" | "Monitor"
            | "TerminalEmulator" | "PackageManager" | "Clock" | "Calculator" => Self::Utilities,
            _ => return None,
        };
        Some(section)
    }

    /// Every section an app belongs to, sorted and without duplicates.
    pub fn classify<'a>(raw: impl IntoIterator<Item = &'a str>) -> Vec<Self> {
        let mut sections: Vec<Self> = raw
            .into_iter()
            .filter_map(|name| Self::from_freedesktop(name.trim()))
            .collect();
        sections.sort();
        sections.dedup();
        if sections.is_empty() {
            sections.push(Self::Other);
        }
        sections
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_and_deduplicates() {
        let got = Category::classify(["AudioVideo", "Audio", "Player"]);
        assert_eq!(got, vec![Category::AudioVideo]);
        let got = Category::classify(["Development", "Graphics"]);
        assert_eq!(got, vec![Category::Graphics, Category::Development]);
    }

    #[test]
    fn unknown_falls_back_to_other() {
        assert_eq!(Category::classify(["Qt", "KDE"]), vec![Category::Other]);
        assert_eq!(
            Category::classify(std::iter::empty()),
            vec![Category::Other]
        );
    }
}
