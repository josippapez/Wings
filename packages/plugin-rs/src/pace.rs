//! The pace of a usage limit: at the rate a limit window has been used so far, whether it runs out before it resets.
//!
//! The same grading as claude-hud's usage pace. The used percent is projected linearly to the window's reset; a projection
//! past 100 runs out early, from 90 it is close, below that it is on track. Under 10% used a projection is noise (3% five
//! minutes in "projects" 180%), so the window is on track.

/// The length of the 5-hour limit's window, in ms.
pub const FIVE_HOUR_MS: f64 = 5.0 * 60.0 * 60.0 * 1000.0;
/// The length of the weekly limit's window, in ms.
pub const SEVEN_DAY_MS: f64 = 7.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// Below this much used a projection is not drawn from.
const MIN_USED: f64 = 10.0;
/// From this projected percent at the reset the window is close to its limit.
const CLOSE_FROM: f64 = 90.0;
/// Past this projected percent the limit runs out before the reset.
const RUNS_OUT_PAST: f64 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    /// The window ends within its limit.
    OnTrack,
    /// The window ends at 90% or more of its limit.
    Close,
    /// The limit is reached before the window resets.
    RunsOut,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    pub grade: Grade,
    /// Where an even rate would be by now, in percent of the window: the line a tick marks on a bar.
    pub expected: f64,
    /// Whether the used percent is above that line.
    pub ahead: bool,
    /// The percent used at the reset at this rate, from 10% used on.
    pub projected: Option<f64>,
    /// How long before the reset the limit is reached at this rate (ms), when it is.
    pub early_ms: Option<f64>,
}

impl Pace {
    /// The tone that draws attention to it: `warn` when close, `danger` when it runs out, none while on track.
    pub fn tone(&self) -> Option<&'static str> {
        match self.grade {
            Grade::OnTrack => None,
            Grade::Close => Some("warn"),
            Grade::RunsOut => Some("danger"),
        }
    }

    /// The pace in plain words, for a tooltip or a note.
    pub fn say(&self) -> String {
        match (self.grade, self.early_ms, self.projected) {
            (Grade::RunsOut, Some(early), _) => format!("At this rate you'll hit the limit about {} before it resets", duration(early)),
            (Grade::Close, _, Some(projected)) => format!("Close: at this rate about {}% will be used by the reset", projected.round()),
            (Grade::OnTrack, _, Some(projected)) => format!("On track: about {}% used by the reset", projected.round()),
            _ if self.ahead => "On track: still early, a little ahead of an even pace".to_owned(),
            _ => "On track: within an even pace".to_owned(),
        }
    }
}

/// How the limit `used` percent (0 to 100) is paced in a window of `window_ms` that resets at `resets_at` (ms), at `now` (ms).
/// None without a reset time, once it has passed, or when the window has not begun (a reset a whole window away or more).
pub fn pace(used: f64, resets_at: Option<f64>, window_ms: f64, now: f64) -> Option<Pace> {
    let remaining = resets_at? - now;
    if !used.is_finite() || !remaining.is_finite() || remaining <= 0.0 || remaining >= window_ms {
        return None;
    }
    let elapsed = window_ms - remaining;
    let fraction = elapsed / window_ms;
    let expected = fraction * 100.0;
    let ahead = used > expected;
    if used < MIN_USED {
        return Some(Pace { grade: Grade::OnTrack, expected, ahead, projected: None, early_ms: None });
    }
    let projected = used / fraction;
    let grade = if projected > RUNS_OUT_PAST {
        Grade::RunsOut
    } else if projected >= CLOSE_FROM {
        Grade::Close
    } else {
        Grade::OnTrack
    };
    // The time to reach 100 at the rate so far, (100 - used) / (used / elapsed), against the time left.
    let early_ms = (grade == Grade::RunsOut).then(|| (remaining - (100.0 - used).max(0.0) * elapsed / used).max(0.0));
    Some(Pace { grade, expected, ahead, projected: Some(projected), early_ms })
}

/// "45m", "1h 20m", "2d 4h": the two largest units, rounded down.
pub fn duration(ms: f64) -> String {
    let minutes = (ms / 60_000.0).max(0.0) as u64;
    match minutes {
        0..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d {}h", minutes / 1440, minutes % 1440 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: f64 = 3_600_000.0;
    const NOW: f64 = 1_000_000_000.0;

    /// The pace of `used` percent when `elapsed_hours` of the 5-hour window have passed.
    fn five(used: f64, elapsed_hours: f64) -> Option<Pace> {
        pace(used, Some(NOW + (5.0 - elapsed_hours) * HOUR), FIVE_HOUR_MS, NOW)
    }

    #[test]
    fn no_pace_without_a_usable_reset() {
        assert_eq!(pace(50.0, None, FIVE_HOUR_MS, NOW), None);
        // Reset passed, or right now.
        assert_eq!(pace(50.0, Some(NOW - 1.0), FIVE_HOUR_MS, NOW), None);
        assert_eq!(pace(50.0, Some(NOW), FIVE_HOUR_MS, NOW), None);
        // A whole window or more away: nothing has elapsed.
        assert_eq!(pace(50.0, Some(NOW + FIVE_HOUR_MS), FIVE_HOUR_MS, NOW), None);
        assert_eq!(pace(50.0, Some(NOW + FIVE_HOUR_MS + 1.0), FIVE_HOUR_MS, NOW), None);
        assert_eq!(pace(f64::NAN, Some(NOW + HOUR), FIVE_HOUR_MS, NOW), None);
    }

    #[test]
    fn under_ten_percent_is_on_track_whatever_the_projection() {
        // 9% used 6 minutes in would project to 450%.
        let p = pace(9.0, Some(NOW + FIVE_HOUR_MS - 0.1 * HOUR), FIVE_HOUR_MS, NOW).unwrap();
        assert_eq!(p.grade, Grade::OnTrack);
        assert_eq!(p.projected, None);
        assert_eq!(p.early_ms, None);
        assert!(p.ahead);
        // 10% is graded.
        let p = pace(10.0, Some(NOW + FIVE_HOUR_MS - 0.1 * HOUR), FIVE_HOUR_MS, NOW).unwrap();
        assert_eq!(p.grade, Grade::RunsOut);
    }

    #[test]
    fn the_thresholds_are_ninety_close_and_over_a_hundred_out() {
        // Half the window: projected is twice the used percent.
        assert_eq!(five(44.0, 2.5).unwrap().grade, Grade::OnTrack);
        assert_eq!(five(45.0, 2.5).unwrap().grade, Grade::Close);
        assert_eq!(five(50.0, 2.5).unwrap().grade, Grade::Close);
        assert_eq!(five(50.5, 2.5).unwrap().grade, Grade::RunsOut);
    }

    #[test]
    fn the_line_is_the_elapsed_share_and_ahead_is_above_it() {
        let p = five(30.0, 2.5).unwrap();
        assert_eq!(p.expected, 50.0);
        assert!(!p.ahead);
        assert_eq!(p.projected, Some(60.0));
        let p = five(60.0, 2.5).unwrap();
        assert!(p.ahead);
        // On the line is not ahead.
        assert!(!five(50.0, 2.5).unwrap().ahead);
    }

    #[test]
    fn the_time_to_the_limit_is_what_is_left_at_the_current_rate() {
        // 60% in 2.5 hours is 24% an hour: the last 40% takes 1h 40m, with 2.5 hours left, so 50 minutes early.
        let p = five(60.0, 2.5).unwrap();
        assert_eq!(p.grade, Grade::RunsOut);
        assert!((p.early_ms.unwrap() - 50.0 * 60_000.0).abs() < 1.0);
        assert_eq!(p.say(), "At this rate you'll hit the limit about 50m before it resets");
        // 80% in 2 hours: 40% an hour, the last 20% takes 30 minutes, with 3 hours left: 2h 30m early.
        assert_eq!(five(80.0, 2.0).unwrap().say(), "At this rate you'll hit the limit about 2h 30m before it resets");
        // Already at 100: the limit is hit now, the whole time left is early.
        assert_eq!(five(100.0, 2.5).unwrap().early_ms, Some(2.5 * HOUR));
    }

    #[test]
    fn the_weekly_window_is_seven_days() {
        // 3.5 days in, 80% used: projected 160%; 20% more takes 21 hours, with 3.5 days left: 2d 15h early.
        let p = pace(80.0, Some(NOW + 3.5 * 24.0 * HOUR), SEVEN_DAY_MS, NOW).unwrap();
        assert_eq!(p.expected, 50.0);
        assert_eq!(p.say(), "At this rate you'll hit the limit about 2d 15h before it resets");
    }

    #[test]
    fn it_says_how_the_window_ends_in_plain_words() {
        assert_eq!(five(30.0, 2.5).unwrap().say(), "On track: about 60% used by the reset");
        assert_eq!(five(46.0, 2.5).unwrap().say(), "Close: at this rate about 92% will be used by the reset");
        assert_eq!(five(5.0, 2.5).unwrap().say(), "On track: within an even pace");
        assert_eq!(pace(5.0, Some(NOW + FIVE_HOUR_MS - 0.1 * HOUR), FIVE_HOUR_MS, NOW).unwrap().say(), "On track: still early, a little ahead of an even pace");
        assert_eq!(five(30.0, 2.5).unwrap().tone(), None);
        assert_eq!(five(46.0, 2.5).unwrap().tone(), Some("warn"));
        assert_eq!(five(60.0, 2.5).unwrap().tone(), Some("danger"));
    }

    #[test]
    fn durations_use_the_two_largest_units() {
        assert_eq!(duration(0.0), "0m");
        assert_eq!(duration(59.0 * 60_000.0), "59m");
        assert_eq!(duration(80.0 * 60_000.0), "1h 20m");
        assert_eq!(duration(28.0 * HOUR), "1d 4h");
    }
}
