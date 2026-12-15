use std::ffi::OsString;

/// A desktop verb is never a raw application command. In particular 8 is
/// the workspace switcher here, but the offline-panel recall in the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    id: usize,
    observed: Option<bool>,
}

impl Action {
    pub fn new(id: usize) -> Option<Self> {
        super::IDS
            .contains(&id)
            .then_some(Self { id, observed: None })
    }

    pub fn selected(id: usize, hidden: bool, locked: bool) -> Option<Self> {
        let mut action = Self::new(id)?;
        action.observed = match id {
            1 => Some(hidden),
            2 => Some(locked),
            _ => None,
        };
        Some(action)
    }

    /// The classic entry has a neutral label and sends just its stable ID.
    /// A dynamic label carries the exact bit from when its menu was opened.
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self, String> {
        let invalid = sirius_i18n::t("无效的桌面菜单请求");
        let id = args
            .next()
            .filter(|s| s.len() == 1)
            .and_then(|s| s.to_str()?.parse().ok())
            .ok_or(invalid)?;
        let mut action = Self::new(id).ok_or(invalid)?;
        if let Some(flag) = args.next() {
            if flag != "--observed" || !matches!(id, 1 | 2) {
                return Err(invalid.into());
            }
            action.observed = Some(match args.next().as_deref().and_then(|s| s.to_str()) {
                Some("0") => false,
                Some("1") => true,
                _ => return Err(invalid.into()),
            });
            if args.next().is_some() {
                return Err(invalid.into());
            }
        }
        Ok(action)
    }
    pub fn encode(self) -> usize {
        self.id
            | match self.observed {
                None => 0,
                Some(false) => 16,
                Some(true) => 32,
            }
    }
    pub fn decode(value: usize) -> Option<Self> {
        let id = value & 15;
        match value & !15 {
            0 => Self::new(id),
            16 | 32 if matches!(id, 1 | 2) => Self::selected(id, value & 32 != 0, value & 32 != 0),
            _ => None,
        }
    }
    pub fn needs_placement(self) -> bool {
        self.id == 3
    }
    pub fn resolve(self, hidden: bool, locked: bool, undo: bool) -> Option<usize> {
        match self.id {
            1 if self.observed.is_some_and(|prior| prior != hidden) => None,
            2 if self.observed.is_some_and(|prior| prior != locked) => None,
            6 if !undo => None,
            8 => Some(27),
            id => Some(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(line: &str) -> Result<Action, String> {
        Action::parse(line.split_whitespace().map(OsString::from))
    }
    #[test]
    fn only_desktop_actions_cross_the_boundary() {
        for n in 0..=255 {
            let Some(a) = Action::decode(n) else { continue };
            assert_eq!(a.encode(), n);
            assert!(matches!(
                a.resolve(true, true, true),
                None | Some(1..=7 | 27)
            ));
        }
        assert_eq!(parse("8").unwrap().resolve(false, false, false), Some(27));
        assert_eq!(parse("6").unwrap().resolve(false, false, false), None);
        for line in [
            "",
            "0",
            "9",
            "10",
            "27",
            "+1",
            "03",
            "5 ignored",
            "1 --observed",
            "1 --observed 2",
            "2 --observed 0 1",
            "6 --observed 1",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }
    #[test]
    fn stale_titles_never_invert_an_already_satisfied_action() {
        for hidden in [false, true] {
            for locked in [false, true] {
                let display = Action::selected(1, hidden, locked).unwrap();
                let lock = Action::selected(2, hidden, locked).unwrap();
                assert_eq!(
                    parse(&format!("1 --observed {}", hidden as u8)).unwrap(),
                    display
                );
                assert_eq!(
                    parse(&format!("2 --observed {}", locked as u8)).unwrap(),
                    lock
                );
                assert_eq!(display.resolve(hidden, locked, false), Some(1));
                assert_eq!(display.resolve(!hidden, locked, false), None);
                assert_eq!(lock.resolve(hidden, locked, false), Some(2));
                assert_eq!(lock.resolve(hidden, !locked, false), None);
                assert_eq!(parse("1").unwrap().resolve(hidden, locked, false), Some(1));
                assert_eq!(parse("2").unwrap().resolve(hidden, locked, false), Some(2));
            }
        }
    }
}
