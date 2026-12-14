//! The text zoom View > Zoom In, Zoom Out and Actual Size step through: one level for the
//! whole app, in percent of the normal size. Text and the rows that hold it scale by it; the
//! window chrome does not.

/// How far one Zoom In or Zoom Out moves the level, in percent.
pub const STEP: u16 = 10;
/// The smallest level.
pub const MIN: u16 = 50;
/// The largest level.
pub const MAX: u16 = 200;

/// A text zoom level, always a multiple of [`STEP`] between [`MIN`] and [`MAX`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextZoom(u16);

impl Default for TextZoom {
    fn default() -> Self {
        Self::ACTUAL_SIZE
    }
}

impl TextZoom {
    /// The normal size, 100%.
    pub const ACTUAL_SIZE: Self = Self(100);

    /// The level nearest `percent` that is on a step and inside the bounds, so a hand-edited
    /// or out-of-range saved value still opens at a level the menu can step from.
    #[must_use]
    pub fn from_percent(percent: i64) -> Self {
        let clamped = percent.clamp(i64::from(MIN), i64::from(MAX));
        let step = i64::from(STEP);
        let snapped = (clamped + step / 2) / step * step;
        Self(u16::try_from(snapped).unwrap_or(MAX))
    }

    /// The level in percent.
    #[must_use]
    pub const fn percent(self) -> u16 {
        self.0
    }

    /// The level as a factor: 1.0 at [`Self::ACTUAL_SIZE`].
    #[must_use]
    pub fn scale(self) -> f32 {
        f32::from(self.0) / 100.
    }

    /// One step larger, or this level at [`MAX`].
    #[must_use]
    pub fn zoomed_in(self) -> Self {
        Self(self.0.saturating_add(STEP).min(MAX))
    }

    /// One step smaller, or this level at [`MIN`].
    #[must_use]
    pub fn zoomed_out(self) -> Self {
        Self(self.0.saturating_sub(STEP).max(MIN))
    }
}
