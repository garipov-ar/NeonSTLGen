use std::{cell::Cell, io, path::Path};

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum Language {
    #[default]
    English,
    Russian,
}

// egui and the synchronous exporters run on the same thread.
thread_local! {
    static CURRENT: Cell<Language> = const { Cell::new(Language::English) };
}

impl Language {
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path).unwrap_or_default().trim() {
            "ru" => Self::Russian,
            _ => Self::English,
        }
    }

    pub fn save(self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(
            path,
            match self {
                Self::English => "en",
                Self::Russian => "ru",
            },
        )
    }

    pub fn current() -> Self {
        CURRENT.get()
    }

    pub fn activate(self) {
        CURRENT.set(self);
    }
}

pub fn tr(en: &'static str, ru: &'static str) -> &'static str {
    match Language::current() {
        Language::English => en,
        Language::Russian => ru,
    }
}

macro_rules! localized_format {
    ($en:literal, $ru:literal $(, $arg:expr)* $(,)?) => {
        match $crate::language::Language::current() {
            $crate::language::Language::English => format!($en $(, $arg)*),
            $crate::language::Language::Russian => format!($ru $(, $arg)*),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_round_trip_and_fallback() {
        let dir = std::env::temp_dir().join(format!("neon-language-{}", std::process::id()));
        let path = dir.join("language.txt");
        assert_eq!(Language::load(&path), Language::English);
        for lang in [Language::Russian, Language::English] {
            lang.save(&path).unwrap();
            assert_eq!(Language::load(&path), lang);
        }
        std::fs::write(&path, [0xff]).unwrap();
        assert_eq!(Language::load(&path), Language::English);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
