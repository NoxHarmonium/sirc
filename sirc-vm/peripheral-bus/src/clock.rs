//! The clocks of the system (system manual, Clocks chapter).
//!
//! SIRCLE has one oscillator, the master clock, whose frequency depends on the region. SIRCULAR
//! divides it by two to make CLKI, the clock every chip takes. One call to `poll_all` is one CLKI
//! cycle, so a device that wants to know how many polls make a second (or a line, or a frame) takes
//! the figure from here instead of keeping a constant of its own.

use std::{fmt, str::FromStr};

/// CLKI cycles in one video line, in both regions.
pub const CYCLES_PER_LINE: u32 = 682;

/// Lines of picture in a frame, in both regions. The rest of the lines are vertical blanking.
pub const VISIBLE_LINES: u16 = 224;

/// The television standard of the console, which fixes the oscillator and the number of lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Region {
    #[default]
    Ntsc,
    Pal,
}

impl Region {
    /// The system oscillator: the colour subcarrier times 6 (NTSC) or times 4.8 (PAL).
    #[must_use]
    pub const fn master_clock_hz(self) -> u32 {
        match self {
            Self::Ntsc => 21_477_272,
            Self::Pal => 21_281_370,
        }
    }

    /// CLKI, the master clock divided by two. The only clock the chips see.
    #[must_use]
    pub const fn clki_hz(self) -> u32 {
        self.master_clock_hz() / 2
    }

    /// Lines in one frame.
    #[must_use]
    pub const fn lines_per_frame(self) -> u16 {
        match self {
            Self::Ntsc => 262,
            Self::Pal => 312,
        }
    }

    /// CLKI cycles in one frame.
    #[must_use]
    pub const fn cycles_per_frame(self) -> u32 {
        CYCLES_PER_LINE * self.lines_per_frame() as u32
    }

    /// CLKI cycles of vertical blanking in one frame.
    #[must_use]
    pub const fn vertical_blanking_cycles(self) -> u32 {
        CYCLES_PER_LINE * (self.lines_per_frame() - VISIBLE_LINES) as u32
    }

    /// Frames per second, to the precision of the oscillator.
    #[must_use]
    pub fn frame_rate_hz(self) -> f64 {
        f64::from(self.clki_hz()) / f64::from(self.cycles_per_frame())
    }
}

impl fmt::Display for Region {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ntsc => "ntsc",
            Self::Pal => "pal",
        })
    }
}

impl FromStr for Region {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "ntsc" => Ok(Self::Ntsc),
            "pal" => Ok(Self::Pal),
            other => Err(format!("unknown region '{other}' (expected ntsc or pal)")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The figures are those of the system manual, Table "Rates in Both Regions".
    #[test]
    fn the_rates_match_the_system_manual() {
        assert_eq!(Region::Ntsc.master_clock_hz(), 21_477_272);
        assert_eq!(Region::Pal.master_clock_hz(), 21_281_370);
        assert_eq!(Region::Ntsc.clki_hz(), 10_738_636);
        assert_eq!(Region::Pal.clki_hz(), 10_640_685);
        assert_eq!(Region::Ntsc.lines_per_frame(), 262);
        assert_eq!(Region::Pal.lines_per_frame(), 312);
        assert_eq!(Region::Ntsc.cycles_per_frame(), 178_684);
        assert_eq!(Region::Pal.cycles_per_frame(), 212_784);
    }

    #[test]
    fn the_frame_rates_match_the_system_manual() {
        assert!((Region::Ntsc.frame_rate_hz() - 60.10).abs() < 0.005);
        assert!((Region::Pal.frame_rate_hz() - 50.01).abs() < 0.005);
    }

    #[test]
    fn a_region_is_parsed_from_its_name_in_any_case() {
        assert_eq!("NTSC".parse(), Ok(Region::Ntsc));
        assert_eq!("pal".parse(), Ok(Region::Pal));
        assert!("secam".parse::<Region>().is_err());
        assert_eq!(Region::default(), Region::Ntsc);
    }
}
