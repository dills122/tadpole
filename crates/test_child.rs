//! Test-only fixtures that must be stopped even when an assertion unwinds.
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

pub(crate) struct TestChild(pub(super) Option<Child>);

impl TestChild {
    pub fn spawn(command: &mut Command) -> Self {
        Self(Some(command.process_group(0).spawn().unwrap()))
    }
}

impl std::ops::Deref for TestChild {
    type Target = Child;

    fn deref(&self) -> &Child {
        self.0.as_ref().unwrap()
    }
}

impl std::ops::DerefMut for TestChild {
    fn deref_mut(&mut self) -> &mut Child {
        self.0.as_mut().unwrap()
    }
}

impl Drop for TestChild {
    fn drop(&mut self) {
        let Some(child) = self.0.as_mut() else { return };
        if matches!(child.try_wait(), Ok(None)) {
            // SAFETY: spawn made this still-unreaped child its own group leader.
            unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
            let _ = child.kill();
        }
        let result = child.wait();
        if !std::thread::panicking() {
            result.expect("reap test child");
        }
    }
}
