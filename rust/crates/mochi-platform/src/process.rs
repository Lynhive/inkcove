//! Child-process configuration shared by the app, core and installer.
use std::ffi::OsStr;
use std::process::Command;

/// A command that does not create a Windows console window.
pub fn hidden_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.hide_window();
    command
}

pub trait HiddenCommandExt {
    /// Set CREATE_NO_WINDOW on Windows; other platforms keep normal behavior.
    fn hide_window(&mut self) -> &mut Self;
}

impl HiddenCommandExt for Command {
    fn hide_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(0x0800_0000);
        }
        self
    }
}
