//! One explicit read at a time. A hidden picker holds no process metadata.
pub(super) const MAX_CHOICES: usize = 2048;

#[derive(Default)]
pub(super) struct Batch {
    pub items: Vec<(String, u32)>,
    pub omitted: usize,
}

impl Batch {
    /// Only keep literal basenames. A separator or wildcard must not secretly
    /// create several matches when a new draft is read back as selectors.
    pub(super) fn collect(items: impl Iterator<Item = (String, u32)>) -> Self {
        let mut result = Self::default();
        for (name, pid) in items {
            if result.items.len() >= MAX_CHOICES
                || pid == 0
                || name.is_empty()
                || name.trim() != name
                || name.contains([';', '*', '?', '/', '\\', '\u{fffd}'])
                || name.chars().any(char::is_control)
            {
                result.omitted += 1;
            } else {
                result.items.push((name, pid));
            }
        }
        result
    }
}

#[derive(Default)]
pub(super) struct Picker {
    pub generation: u64,
    worker: Option<u64>,
    pub batch: Option<Batch>,
    pub page: usize,
}

impl Picker {
    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub(super) fn visible(&self) -> bool {
        self.worker == Some(self.generation) || self.batch.is_some()
    }

    pub(super) fn begin(&mut self) -> Option<u64> {
        if self.busy() {
            return None;
        }
        self.dismiss();
        self.worker = Some(self.generation);
        self.worker
    }

    /// The OS read itself cannot be cancelled. Keep the occupied slot, but
    /// invalidate its result so even immediate leave-and-return is safe.
    pub(super) fn dismiss(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.page = 0;
        self.batch = None;
    }

    pub(super) fn finish(&mut self, request: u64, on_list: bool, result: Batch) -> bool {
        if self.worker != Some(request) {
            return false;
        }
        self.worker = None;
        if !on_list || self.generation != request {
            return false;
        }
        self.batch = Some(result);
        true
    }

    pub(super) fn selected(&self, generation: u64, index: usize) -> Option<String> {
        if generation != self.generation {
            return None;
        }
        self.batch
            .as_ref()?
            .items
            .get(index)
            .map(|(name, _)| name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{Batch, Picker, MAX_CHOICES};

    fn fixture() -> Batch {
        Batch::collect([("fixture.exe".into(), 42)].into_iter())
    }

    #[test]
    fn late_read_cannot_reopen_or_overwrite_another_generation() {
        let mut picker = Picker::default();
        let old = picker.begin().unwrap();
        assert!(picker.visible() && picker.begin().is_none());
        picker.dismiss();
        assert!(!picker.visible() && picker.begin().is_none());
        // A different tab, or the rules page reopened before the read finished.
        assert!(!picker.finish(old, true, fixture()));
        assert!(!picker.visible() && !picker.busy());
        let new = picker.begin().unwrap();
        assert!(!picker.finish(old, true, fixture()));
        assert!(picker.finish(new, true, fixture()));
        assert!(!picker.finish(new, true, Batch::default()));
        assert_eq!(picker.selected(old, 0), None);
        assert_eq!(picker.selected(new, 0).as_deref(), Some("fixture.exe"));
        picker.page = 4;
        picker.dismiss();
        assert!(picker.batch.is_none() && picker.selected(new, 0).is_none());
        assert_eq!(picker.page, 0);
        let last = picker.begin().unwrap();
        assert!(!picker.finish(last, false, fixture()));
        assert!(!picker.visible());
    }

    #[test]
    fn selectors_are_single_literal_names_and_not_pids_or_paths() {
        let batch = Batch::collect(
            [
                "a;b.exe",
                "*.exe",
                "?.exe",
                "",
                " hidden",
                "a\nb",
                r"D:\private\file",
                "demo.exe",
            ]
            .into_iter()
            .map(|value| (value.to_string(), 1)),
        );
        assert_eq!(batch.omitted, 7);
        assert_eq!(batch.items, [("demo.exe".into(), 1)]);
        let mut picker = Picker::default();
        let request = picker.begin().unwrap();
        assert!(picker.finish(request, true, batch));
        assert_eq!(picker.selected(request, 0).as_deref(), Some("demo.exe"));
    }

    #[test]
    fn empty_reads_are_visible_and_retention_is_bounded() {
        let mut picker = Picker::default();
        let first = picker.begin().unwrap();
        assert!(picker.finish(first, true, Batch::default()));
        assert!(picker.visible() && !picker.busy() && picker.selected(first, 0).is_none());
        let batch = Batch::collect((0..=MAX_CHOICES).map(|i| (format!("{i}.exe"), 1)));
        assert_eq!((batch.items.len(), batch.omitted), (MAX_CHOICES, 1));
    }
}
