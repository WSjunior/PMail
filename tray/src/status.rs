//! What the icon says: the tooltip, and whether it carries the unread badge.

/// The inbox as the icon shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// No account file: the tray watches nothing.
    Unconfigured,
    /// How many of the newest messages are unread.
    Unread(usize),
}

impl Default for Status {
    fn default() -> Self {
        Self::Unread(0)
    }
}

impl Status {
    /// The icon's tooltip.
    #[must_use]
    pub fn tooltip(self) -> String {
        match self {
            Self::Unconfigured => "PMail — nenhuma conta configurada".to_owned(),
            Self::Unread(0) => "PMail".to_owned(),
            Self::Unread(1) => "PMail — 1 não lida".to_owned(),
            Self::Unread(n) => format!("PMail — {n} não lidas"),
        }
    }

    /// Whether the icon carries the red dot.
    #[must_use]
    pub const fn badged(self) -> bool {
        matches!(self, Self::Unread(n) if n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tooltip_names_the_app_and_the_unread_count() {
        assert_eq!(Status::Unread(0).tooltip(), "PMail");
        assert_eq!(Status::Unread(1).tooltip(), "PMail — 1 não lida");
        assert_eq!(Status::Unread(3).tooltip(), "PMail — 3 não lidas");
        assert_eq!(Status::Unconfigured.tooltip(), "PMail — nenhuma conta configurada");
    }

    #[test]
    fn the_badge_shows_only_with_unread_messages() {
        assert!(Status::Unread(2).badged());
        assert!(!Status::Unread(0).badged());
        assert!(!Status::Unconfigured.badged());
    }

    #[test]
    fn before_the_first_look_the_icon_is_plain() {
        assert_eq!(Status::default().tooltip(), "PMail");
    }
}
