//! Small shared OS primitives, without application or UI dependencies.
#[cfg(all(windows, feature = "com"))]
pub mod com;
pub mod fs_atomic;
pub mod process;
pub mod time;
pub mod utf16;
