//! Recording host used by every unit test: nothing here touches the machine.

use super::{CmdOutput, HostOps};
use proxyfilter_core::NetworkInterfaceInfo;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;

#[derive(Default)]
pub struct FakeHost {
    log: RefCell<Vec<String>>,
    failures: RefCell<Vec<(String, String)>>,
    outputs: RefCell<Vec<(String, String)>>,
    files: RefCell<BTreeMap<String, String>>,
    dirs: RefCell<Vec<String>>,
    writes: RefCell<Vec<(String, String)>>,
}

impl FakeHost {
    /// Every command whose joined argv starts with `prefix` fails with `stderr`.
    pub fn fail(&self, prefix: &str, stderr: &str) {
        self.failures
            .borrow_mut()
            .push((prefix.into(), stderr.into()));
    }

    /// Every command starting with `prefix` prints `stdout`.
    pub fn output(&self, prefix: &str, stdout: &str) {
        self.outputs
            .borrow_mut()
            .push((prefix.into(), stdout.into()));
    }

    pub fn file(&self, path: &str, text: &str) {
        self.files.borrow_mut().insert(path.into(), text.into());
    }

    pub fn dir(&self, path: &str) {
        self.dirs.borrow_mut().push(path.into());
    }

    pub fn commands(&self) -> Vec<String> {
        self.log
            .borrow()
            .iter()
            .filter(|l| !l.starts_with('#'))
            .cloned()
            .collect()
    }

    /// Commands, directory operations and file writes in order.
    pub fn all(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    pub fn writes(&self) -> Vec<(String, String)> {
        self.writes.borrow().clone()
    }
}

impl HostOps for FakeHost {
    fn run(&self, argv: &[String], stdin: Option<&str>) -> io::Result<CmdOutput> {
        let line = argv.join(" ");
        self.log.borrow_mut().push(line.clone());
        if let Some(text) = stdin {
            self.log.borrow_mut().push(format!("#stdin {line}\n{text}"));
        }
        if let Some((_, err)) = self
            .failures
            .borrow()
            .iter()
            .find(|(p, _)| line.starts_with(p))
        {
            return Ok(CmdOutput {
                code: 1,
                stdout: String::new(),
                stderr: err.clone(),
            });
        }
        let stdout = self
            .outputs
            .borrow()
            .iter()
            .find(|(p, _)| line.starts_with(p))
            .map(|(_, o)| o.clone())
            .unwrap_or_default();
        Ok(CmdOutput {
            code: 0,
            stdout,
            stderr: String::new(),
        })
    }

    fn write(&self, path: &str, text: &str) -> io::Result<()> {
        self.log
            .borrow_mut()
            .push(format!("#write {path} {}", text.trim()));
        self.writes
            .borrow_mut()
            .push((path.into(), text.trim().into()));
        Ok(())
    }

    fn read(&self, path: &str) -> io::Result<String> {
        self.files
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn mkdir(&self, path: &str) -> io::Result<()> {
        self.log.borrow_mut().push(format!("#mkdir {path}"));
        Ok(())
    }

    fn rmdir(&self, path: &str) -> io::Result<()> {
        self.log.borrow_mut().push(format!("#rmdir {path}"));
        Ok(())
    }

    fn list_dirs(&self, path: &str) -> io::Result<Vec<String>> {
        let prefix = format!("{path}/");
        let mut out: Vec<String> = self
            .dirs
            .borrow()
            .iter()
            .filter_map(|d| d.strip_prefix(&prefix))
            .map(str::to_owned)
            .collect();
        out.sort();
        if out.is_empty() && !self.dirs.borrow().iter().any(|d| d == path) {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(out)
    }
}

pub fn adapter(name: &str, ipv4: &str, v6: bool) -> NetworkInterfaceInfo {
    NetworkInterfaceInfo {
        id: name.into(),
        luid: 0,
        if_index: 7,
        name: name.into(),
        friendly_name: name.into(),
        ipv4: if ipv4.is_empty() {
            vec![]
        } else {
            vec![ipv4.into()]
        },
        ipv6: if v6 {
            vec!["2001:db8::2".into()]
        } else {
            vec![]
        },
        gateway: None,
        mac: None,
        speed_mbps: 1000,
        is_up: true,
        is_physical: true,
    }
}

pub fn with_gateway(mut a: NetworkInterfaceInfo, gw: &str) -> NetworkInterfaceInfo {
    a.gateway = Some(gw.into());
    a
}
