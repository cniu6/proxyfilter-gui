//! Which programs exist, by name and full path.
//!
//! Windows filters match a program by path, while a rule may only name it
//! (`game.exe`, `*updater*`). The engine therefore remembers every program it
//! has seen running and gives the matching ones filters of their own.

use crate::process::RunningProcessInfo;
use std::collections::HashSet;

/// More programs than a machine runs in practice; the rest are left out.
const MAX_PROGRAMS: usize = 8192;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub path: String,
}

/// Programs seen since the engine started. One that has exited stays, so its
/// filters are already in place when it starts again.
#[derive(Debug, Default)]
pub struct KnownPrograms {
    list: Vec<Program>,
    paths: HashSet<String>,
}

impl KnownPrograms {
    /// Add running programs; `true` when a new one was among them.
    pub fn learn(&mut self, running: Vec<RunningProcessInfo>) -> bool {
        let before = self.list.len();
        for process in running {
            if process.path.is_empty() || self.list.len() >= MAX_PROGRAMS {
                continue;
            }
            if self.paths.insert(process.path.to_lowercase()) {
                self.list.push(Program {
                    name: process.name,
                    path: process.path,
                });
            }
        }
        self.list.len() > before
    }

    pub fn list(&self) -> &[Program] {
        &self.list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(path: &str) -> RunningProcessInfo {
        RunningProcessInfo {
            pid: 1,
            name: path.rsplit('\\').next().unwrap().into(),
            path: path.into(),
            is_proxy_core: false,
        }
    }

    #[test]
    fn a_program_is_learned_once_and_kept_after_it_exits() {
        let mut known = KnownPrograms::default();
        assert!(known.learn(vec![running(r"C:\A\Game.exe"), running(r"C:\B\game.exe")]));
        assert!(!known.learn(vec![running(r"c:\a\game.exe")]));
        assert!(!known.learn(Vec::new()));
        assert!(
            !known.learn(vec![running("")]),
            "a path that could not be read"
        );
        assert_eq!(known.list().len(), 2);
        assert!(known.learn(vec![running(r"C:\C\other.exe")]));
    }
}
