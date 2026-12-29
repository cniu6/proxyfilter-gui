//! Which lines of the live log are picked, and how far the list is held.
use std::collections::BTreeSet;

/// Lines are told apart by their number in the log, which only goes up.
#[derive(Debug, Default)]
pub(in crate::ui) struct LogPick {
    rows: BTreeSet<u64>,
    /// Where a Shift-click starts from.
    anchor: Option<u64>,
    /// The newest line listed when picking began; newer ones wait.
    upto: u64,
    /// The log's automatic clears at that time: another one drops the lines.
    clears: u64,
}

impl LogPick {
    pub(in crate::ui) fn clear(&mut self) {
        self.rows.clear();
        self.anchor = None;
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn holds(&self, seq: u64) -> bool {
        self.rows.contains(&seq)
    }

    /// The last line to list while lines are picked, `None` when nothing is.
    pub(super) fn upto(&self, clears: u64) -> Option<u64> {
        (!self.rows.is_empty() && self.clears == clears).then_some(self.upto)
    }

    /// Start holding the list at `newest` unless it is held already.
    fn hold(&mut self, newest: u64, clears: u64) {
        if self.upto(clears).is_none() {
            self.clear();
            self.upto = newest;
            self.clears = clears;
        }
    }

    /// A click on line `seq`. `listed` is the list as shown, newest first.
    /// Alone it picks that line, or drops it when it was the only one.
    pub(super) fn click(
        &mut self,
        seq: u64,
        listed: &[u64],
        clears: u64,
        toggle: bool,
        range: bool,
    ) {
        self.hold(listed.first().copied().unwrap_or(seq), clears);
        let at = |wanted: u64| listed.iter().position(|listed| *listed == wanted);
        let span = self
            .anchor
            .filter(|_| range)
            .and_then(|anchor| Some((at(anchor)?, at(seq)?)));
        if let Some((from, to)) = span {
            if !toggle {
                self.rows.clear();
            }
            self.rows.extend(&listed[from.min(to)..=from.max(to)]);
            return;
        }
        if toggle {
            if !self.rows.remove(&seq) {
                self.rows.insert(seq);
            }
        } else if self.rows.len() == 1 && self.rows.contains(&seq) {
            self.rows.clear();
        } else {
            self.rows.clear();
            self.rows.insert(seq);
        }
        self.anchor = Some(seq);
    }

    /// Pick every line of `listed`, newest first.
    pub(super) fn all(&mut self, listed: &[u64], clears: u64) {
        let Some(newest) = listed.first() else {
            return;
        };
        self.hold(*newest, clears);
        self.rows = listed.iter().copied().collect();
        self.anchor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::LogPick;
    use core::prelude::v1::test;

    const LISTED: [u64; 5] = [9, 8, 7, 6, 5];

    fn picked(pick: &LogPick) -> Vec<u64> {
        LISTED.into_iter().filter(|seq| pick.holds(*seq)).collect()
    }

    #[test]
    fn a_click_picks_one_line_and_a_second_click_drops_it() {
        let mut pick = LogPick::default();
        pick.click(7, &LISTED, 0, false, false);
        assert_eq!(picked(&pick), [7]);
        assert_eq!(pick.upto(0), Some(9));
        pick.click(6, &LISTED, 0, false, false);
        assert_eq!(picked(&pick), [6]);
        pick.click(6, &LISTED, 0, false, false);
        assert_eq!(pick.len(), 0);
        assert_eq!(pick.upto(0), None);
    }

    #[test]
    fn ctrl_adds_lines_and_shift_takes_the_run_between() {
        let mut pick = LogPick::default();
        pick.click(8, &LISTED, 0, false, false);
        pick.click(5, &LISTED, 0, true, false);
        assert_eq!(picked(&pick), [8, 5]);
        pick.click(7, &LISTED, 0, false, true);
        assert_eq!(picked(&pick), [7, 6, 5]);
    }

    #[test]
    fn an_automatic_clear_of_the_log_drops_the_picks() {
        let mut pick = LogPick::default();
        pick.all(&LISTED, 0);
        assert_eq!(pick.len(), 5);
        assert_eq!(pick.upto(1), None);
        pick.click(20, &[20], 1, true, false);
        assert_eq!(pick.len(), 1);
        assert_eq!(pick.upto(1), Some(20));
    }
}
