//! Supported game identifiers. The ids are a stable contract: launchers pass them on the command line.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameId {
    GenshinGlobal,
    StarRailGlobal,
    Honkai3Global,
    WutheringWavesGlobal,
    /// Petit Planet (Unity): `targetFrameRate` and, optionally, VSync in `UnityPlayer.dll`.
    PetitPlanetGlobal,
    /// Zenless Zone Zero: unlimited FPS is a built-in setting; nothing to do.
    ZenlessGlobal,
}

/// Which optional arguments of `run` a game actually reads. Everything else is
/// accepted for launcher compatibility (the positional layout is fixed) and
/// ignored. Mirrors the summary table in docs/GAME_SUPPORT.md; a test keeps the
/// two in agreement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunInputs {
    /// `<game_path>` is required (the game install directory).
    pub game_path: bool,
    /// `refresh_delay_ms` and `init_delay_ms` are honoured.
    pub delays: bool,
}

/// Highest frame rate Star Rail and Wuthering Waves accept (docs/GAME_SUPPORT.md, "FPS cap").
const CAPPED_FPS: u32 = 120;
/// Honkai Impact 3rd: requests at or above this mean "no unlock" and are mapped to [`NO_UNLOCK_FPS`].
const NO_UNLOCK_THRESHOLD: u32 = 500;
const NO_UNLOCK_FPS: u32 = 60;
/// Petit Planet: the range petit-fps-unlocker enforces. Requests are clamped into it.
const PETIT_MIN_FPS: u32 = 10;
const PETIT_MAX_FPS: u32 = 1000;

impl GameId {
    pub const ALL: [GameId; 6] = [
        GameId::GenshinGlobal,
        GameId::StarRailGlobal,
        GameId::Honkai3Global,
        GameId::WutheringWavesGlobal,
        GameId::PetitPlanetGlobal,
        GameId::ZenlessGlobal,
    ];

    pub fn id(self) -> &'static str {
        match self {
            GameId::GenshinGlobal => "hk4e_global",
            GameId::StarRailGlobal => "hkrpg_global",
            GameId::Honkai3Global => "bh3_global",
            GameId::WutheringWavesGlobal => "wuwa_global",
            GameId::PetitPlanetGlobal => "hyg_global",
            GameId::ZenlessGlobal => "nap_global",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            GameId::GenshinGlobal => "Genshin Impact",
            GameId::StarRailGlobal => "Honkai: Star Rail",
            GameId::Honkai3Global => "Honkai Impact 3rd",
            GameId::WutheringWavesGlobal => "Wuthering Waves",
            GameId::PetitPlanetGlobal => "Petit Planet",
            GameId::ZenlessGlobal => "Zenless Zone Zero",
        }
    }

    /// The frame rate actually written for a requested one: the per-game cap or
    /// mapping from the "FPS cap" column of docs/GAME_SUPPORT.md (a test compares
    /// them). Genshin's `>= 500` rule belongs to its session
    /// (`engine::fps_session::first_write_value`) and is not applied here.
    pub const fn effective_fps(self, requested: u32) -> u32 {
        match self {
            GameId::StarRailGlobal | GameId::WutheringWavesGlobal => {
                if requested > CAPPED_FPS {
                    CAPPED_FPS
                } else {
                    requested
                }
            }
            GameId::Honkai3Global => {
                if requested >= NO_UNLOCK_THRESHOLD {
                    NO_UNLOCK_FPS
                } else {
                    requested
                }
            }
            GameId::PetitPlanetGlobal => {
                if requested > PETIT_MAX_FPS {
                    PETIT_MAX_FPS
                } else if requested < PETIT_MIN_FPS {
                    PETIT_MIN_FPS
                } else {
                    requested
                }
            }
            GameId::GenshinGlobal | GameId::ZenlessGlobal => requested,
        }
    }

    /// The optional `run` arguments this game reads (see [`RunInputs`]).
    pub const fn run_inputs(self) -> RunInputs {
        match self {
            GameId::GenshinGlobal | GameId::PetitPlanetGlobal => RunInputs { game_path: false, delays: true },
            GameId::WutheringWavesGlobal => RunInputs { game_path: true, delays: false },
            GameId::StarRailGlobal | GameId::Honkai3Global | GameId::ZenlessGlobal => {
                RunInputs { game_path: false, delays: false }
            }
        }
    }

    /// Whether `--disable-vsync` means anything for this game. Mirrors the VSync note in docs/GAME_SUPPORT.md.
    pub const fn reads_vsync_option(self) -> bool {
        matches!(self, GameId::PetitPlanetGlobal)
    }

    pub fn parse(s: &str) -> Option<GameId> {
        let s = s.trim();
        GameId::ALL.into_iter().find(|g| g.id().eq_ignore_ascii_case(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_ids_case_insensitively() {
        assert_eq!(GameId::parse("hk4e_global"), Some(GameId::GenshinGlobal));
        assert_eq!(GameId::parse("WUWA_GLOBAL"), Some(GameId::WutheringWavesGlobal));
        assert_eq!(GameId::parse("HYG_Global"), Some(GameId::PetitPlanetGlobal));
        assert_eq!(GameId::parse("nope"), None);
    }

    #[test]
    fn ids_and_names_are_unique_and_launcher_safe() {
        let mut ids = std::collections::BTreeSet::new();
        let mut names = std::collections::BTreeSet::new();
        for g in GameId::ALL {
            assert!(g.id().chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'), "{}", g.id());
            assert!(ids.insert(g.id()), "duplicate id {}", g.id());
            assert!(names.insert(g.display_name()), "duplicate name {}", g.display_name());
        }
    }

    #[test]
    fn effective_fps_per_game() {
        // Star Rail and Wuthering Waves: capped at 120.
        for g in [GameId::StarRailGlobal, GameId::WutheringWavesGlobal] {
            assert_eq!(
                [g.effective_fps(30), g.effective_fps(120), g.effective_fps(144), g.effective_fps(500)],
                [30, 120, 120, 120]
            );
        }
        // Honkai Impact 3rd: no cap, but >= 500 means "no unlock" and becomes 60.
        let h = GameId::Honkai3Global;
        assert_eq!(
            [h.effective_fps(144), h.effective_fps(499), h.effective_fps(500), h.effective_fps(u32::MAX)],
            [144, 499, 60, 60]
        );
        // Petit Planet: clamped into 10..=1000 (the range of the tool it is based on).
        let petit = GameId::PetitPlanetGlobal;
        assert_eq!(
            [
                petit.effective_fps(1),
                petit.effective_fps(10),
                petit.effective_fps(240),
                petit.effective_fps(1000),
                petit.effective_fps(u32::MAX)
            ],
            [10, 10, 240, 1000, 1000]
        );
        // Genshin applies its own session rule; Zenless writes nothing.
        for g in [GameId::GenshinGlobal, GameId::ZenlessGlobal] {
            assert_eq!(g.effective_fps(500), 500);
        }
    }

    #[test]
    fn ids_round_trip() {
        for g in GameId::ALL {
            assert_eq!(GameId::parse(g.id()), Some(g));
        }
    }
}
