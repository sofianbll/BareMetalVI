//! Which console the title runs on. Titles pick settings (resolution,
//! memory budgets) by it, so the user chooses; Series X unless told.

use std::sync::atomic::{AtomicU8, Ordering};

use baremetal_core::switches::{self, ValueEvidence};
use baremetal_formats::texture::PipeConfig;

const GIB: usize = 1 << 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Console {
    #[default]
    SeriesX,
    SeriesS,
}

impl Console {
    /// Title memory in bytes: (GPU-optimal, standard). Series X in the
    /// advanced configuration; Series S has one range, counted as standard
    /// (7,776 MiB, the published console-mode figure).
    // shortcut: later system updates gave Series S titles more (amount not
    // published here); the title sizes nothing from this figure
    // (it goes by the device type), so update it if a title does.
    pub const fn title_memory(self) -> (usize, usize) {
        match self {
            Console::SeriesX => (10 * GIB, 7 * GIB / 2),
            Console::SeriesS => (0, 7_776 << 20),
        }
    }

    /// Pipe and packer counts used by the console's XOR texture layouts.
    pub const fn texture_pipes(self) -> PipeConfig {
        match self {
            Console::SeriesX => PipeConfig::SERIES_X,
            Console::SeriesS => PipeConfig::SERIES_S,
        }
    }

    /// Compute units of the GPU.
    pub const fn compute_units(self) -> u32 {
        match self {
            Console::SeriesX => 52,
            Console::SeriesS => 20,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Console::SeriesX => "Xbox Series X",
            Console::SeriesS => "Xbox Series S",
        }
    }
}

const MODE: u8 = 1 << 0;
const MODEL: u8 = 1 << 1;
const MEMORY: u8 = 1 << 2;
const GPU: u8 = 1 << 3;
const LAYOUT: u8 = 1 << 4;
const BASE_S: u8 = 1 << 5;
const FIELDS: [(&str, u8); 5] = [
    ("mode", MODE),
    ("model", MODEL),
    ("memory", MEMORY),
    ("gpu", GPU),
    ("layout", LAYOUT),
];

/// One snapshot of the base console and the responses selected for the title.
#[derive(Clone, Copy)]
pub struct Profile(u8);

impl Profile {
    fn new(console: Console, input: Option<&str>) -> Self {
        if console == Console::SeriesS {
            return Self(BASE_S);
        }
        let input = input.unwrap_or_default();
        Self(FIELDS.iter().fold(0, |mask, (word, bit)| {
            if input.split(',').any(|item| item.trim() == *word) {
                mask | bit
            } else {
                mask
            }
        }))
    }

    fn evidence(self, requested: bool) -> ValueEvidence {
        if self.0 & !BASE_S == 0 {
            return if requested {
                ValueEvidence::Fallback("off".into())
            } else {
                ValueEvidence::Default("off".into())
            };
        }
        let words: Vec<_> = FIELDS
            .iter()
            .filter(|(_, bit)| self.0 & bit != 0)
            .map(|(word, _)| *word)
            .collect();
        ValueEvidence::Accepted(words.join(","))
    }

    fn for_field(self, bit: u8) -> Console {
        if self.0 & (BASE_S | bit) != 0 {
            Console::SeriesS
        } else {
            Console::SeriesX
        }
    }

    fn console(self) -> Console {
        self.for_field(0)
    }

    /// Registry value the title uses to determine the device type.
    pub fn mode(self) -> u32 {
        match self.for_field(MODE) {
            Console::SeriesX => 0x64,
            Console::SeriesS => 0x60,
        }
    }

    pub fn model(self) -> &'static str {
        self.for_field(MODEL).name()
    }

    pub fn title_memory(self) -> (usize, usize) {
        self.for_field(MEMORY).title_memory()
    }

    pub fn compute_units(self) -> u32 {
        self.for_field(GPU).compute_units()
    }

    pub fn texture_pipes(self) -> PipeConfig {
        self.for_field(LAYOUT).texture_pipes()
    }
}

static PROFILE: AtomicU8 = AtomicU8::new(0);

/// Set before the title starts.
pub fn set(console: Console) {
    let profile = switches::CONSOLE_HYBRID.read_value(|input| {
        let profile = Profile::new(console, input);
        (
            profile,
            profile.evidence(input.is_some_and(|s| !s.trim().is_empty())),
        )
    });
    PROFILE.store(profile.0, Ordering::Relaxed);
}

/// Base profile for host reporting and host-only resource budgeting.
pub fn current() -> Console {
    profile().console()
}

/// Effective responses to title queries.
pub fn profile() -> Profile {
    Profile(PROFILE.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Answers = (u32, &'static str, (usize, usize), u32, PipeConfig);

    fn answers(console: Console, input: Option<&str>) -> Answers {
        let profile = Profile::new(console, input);
        (
            profile.mode(),
            profile.model(),
            profile.title_memory(),
            profile.compute_units(),
            profile.texture_pipes(),
        )
    }

    const X: Answers = (
        0x64,
        "Xbox Series X",
        (10_240 << 20, 3_584 << 20),
        52,
        PipeConfig {
            pipes_log2: 5,
            packers_log2: 3,
        },
    );
    const S: Answers = (
        0x60,
        "Xbox Series S",
        (0, 7_776 << 20),
        20,
        PipeConfig {
            pipes_log2: 3,
            packers_log2: 2,
        },
    );

    #[test]
    fn no_overrides_keep_the_selected_console() {
        for input in [None, Some(""), Some(" , ")] {
            assert_eq!(answers(Console::SeriesX, input), X);
            assert_eq!(answers(Console::SeriesS, input), S);
        }
    }

    #[test]
    fn each_override_changes_only_its_answer() {
        for (input, expected) in [
            ("mode", (S.0, X.1, X.2, X.3, X.4)),
            ("model", (X.0, S.1, X.2, X.3, X.4)),
            ("memory", (X.0, X.1, S.2, X.3, X.4)),
            ("gpu", (X.0, X.1, X.2, S.3, X.4)),
            ("layout", (X.0, X.1, X.2, X.3, S.4)),
        ] {
            assert_eq!(answers(Console::SeriesX, Some(input)), expected, "{input}");
            assert_eq!(answers(Console::SeriesS, Some(input)), S, "{input}");
        }
    }

    #[test]
    fn override_list_combines_known_words_without_changing_the_base_console() {
        let input = Some(" mode, gpu,unknown,gpu ");
        assert_eq!(answers(Console::SeriesX, input), (S.0, X.1, X.2, S.3, X.4));
        let profile = Profile::new(Console::SeriesX, input);
        assert_eq!(profile.console(), Console::SeriesX);
        assert_eq!(
            profile.evidence(input.is_some()),
            ValueEvidence::Accepted("mode,gpu".into())
        );
        assert_eq!(
            Profile::new(Console::SeriesS, input).evidence(input.is_some()),
            ValueEvidence::Fallback("off".into()),
        );
    }
}
