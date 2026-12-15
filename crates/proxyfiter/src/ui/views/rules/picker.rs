//! One explicit read at a time. A hidden picker holds no process metadata.
#[cfg(test)]
pub(super) const MAX_CHOICES: usize = 2048;

/// One selectable process before same-name aggregation. `proxy_core` is a
/// display hint only; it never authorizes or blocks traffic by itself.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProcItem {
    pub name: String,
    pub pid: u32,
    pub proxy_core: bool,
}

/// Literal basenames only: no separators, wildcards, control characters or
/// untrimmed edges, so a picked name round-trips through the `;` codec.
pub(super) fn usable_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && !name.contains([';', '*', '?', '/', '\\', '\u{fffd}'])
        && !name.chars().any(char::is_control)
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct Batch {
    pub items: Vec<ProcItem>,
    pub omitted: usize,
}

#[cfg(test)]
impl Batch {
    /// Only keep literal basenames. A separator or wildcard must not secretly
    /// create several matches when a new draft is read back as selectors.
    #[cfg(test)]
    pub(super) fn collect(items: impl Iterator<Item = (String, u32)>) -> Self {
        Self::collect_flagged(items.map(|(name, pid)| (name, pid, false)))
    }

    /// Same filter rules; the flag comes from the engine's core hints.
    pub(super) fn collect_flagged(items: impl Iterator<Item = (String, u32, bool)>) -> Self {
        let mut result = Self::default();
        for (name, pid, proxy_core) in items {
            if result.items.len() >= MAX_CHOICES || pid == 0 || !usable_name(&name) {
                result.omitted += 1;
            } else {
                result.items.push(ProcItem {
                    name,
                    pid,
                    proxy_core,
                });
            }
        }
        result
    }
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct Picker {
    pub generation: u64,
    worker: Option<u64>,
    pub batch: Option<Batch>,
    pub page: usize,
    /// Names ticked in the editor panel; appended to the apps field on demand.
    pub checked: Vec<String>,
}

#[cfg(test)]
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
        self.checked.clear();
    }

    pub(super) fn finish(&mut self, request: u64, relevant: bool, result: Batch) -> bool {
        if self.worker != Some(request) {
            return false;
        }
        self.worker = None;
        if !relevant || self.generation != request {
            return false;
        }
        self.batch = Some(result);
        true
    }

    #[cfg(test)]
    pub(super) fn selected(&self, generation: u64, index: usize) -> Option<String> {
        if generation != self.generation {
            return None;
        }
        self.batch
            .as_ref()?
            .items
            .get(index)
            .map(|item| item.name.clone())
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
        assert_eq!(batch.items.len(), 1);
        assert_eq!(batch.items[0].name, "demo.exe");
        assert_eq!(batch.items[0].pid, 1);
        assert!(!batch.items[0].proxy_core);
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
