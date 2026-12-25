//! Where the beats are. A grid is one or more marks, each with its own tempo up to the next one.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// Seconds from the start of the track.
    pub at: f64,
    pub bpm: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    /// (mark, beats counted from the first mark).
    marks: Vec<(Mark, f64)>,
}

impl Grid {
    /// Marks may come in any order; ones without a usable tempo are dropped.
    pub fn new(mut marks: Vec<Mark>) -> Self {
        marks.retain(|m| m.at.is_finite() && m.bpm.is_finite() && m.bpm > 0.0);
        marks.sort_by(|a, b| a.at.total_cmp(&b.at));
        let mut out: Vec<(Mark, f64)> = Vec::with_capacity(marks.len());
        for m in marks {
            let beat = out.last().map_or(0.0, |(p, b)| b + (m.at - p.at) * p.bpm / 60.0);
            out.push((m, beat));
        }
        Grid { marks: out }
    }

    pub fn steady(first_beat_s: f64, bpm: f64) -> Self {
        Grid::new(vec![Mark { at: first_beat_s, bpm }])
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    fn mark(&self, past: impl Fn(&(Mark, f64)) -> bool) -> Option<(Mark, f64)> {
        self.marks.iter().rev().find(|m| past(m)).or(self.marks.first()).copied()
    }

    /// Beats since the first mark; negative before it.
    pub fn beat_at(&self, s: f64) -> Option<f64> {
        self.mark(|(m, _)| m.at <= s).map(|(m, b)| b + (s - m.at) * m.bpm / 60.0)
    }

    pub fn time_of(&self, beat: f64) -> Option<f64> {
        self.mark(|(_, b)| *b <= beat).map(|(m, b)| m.at + (beat - b) * 60.0 / m.bpm)
    }

    pub fn bpm_at(&self, s: f64) -> Option<f64> {
        self.mark(|(m, _)| m.at <= s).map(|(m, _)| m.bpm)
    }

    /// The time of the beat closest to `s`.
    pub fn nearest(&self, s: f64) -> Option<f64> {
        self.time_of(self.beat_at(s)?.round())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_and_times_agree_across_a_tempo_change() {
        let g = Grid::new(vec![Mark { at: 10.0, bpm: 60.0 }, Mark { at: 0.0, bpm: 120.0 }]);
        assert_eq!((g.beat_at(10.0), g.beat_at(12.0), g.beat_at(-1.0)), (Some(20.0), Some(22.0), Some(-2.0)));
        for s in [-3.0, 0.0, 4.2, 9.99, 10.0, 33.3] {
            assert!((g.time_of(g.beat_at(s).unwrap()).unwrap() - s).abs() < 1e-9);
        }
        assert_eq!((g.bpm_at(9.0), g.bpm_at(11.0)), (Some(120.0), Some(60.0)));
        assert_eq!(g.nearest(4.3), Some(4.5));
    }

    #[test]
    fn a_grid_without_a_tempo_is_empty() {
        let g = Grid::new(vec![Mark { at: 0.0, bpm: 0.0 }, Mark { at: f64::NAN, bpm: 120.0 }]);
        assert!(g.is_empty() && g.beat_at(1.0).is_none());
    }
}
