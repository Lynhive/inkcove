//! Shared MTA usage ownership for a complete application/embedding window.
use std::sync::{Arc, Mutex, Weak};
use windows::core::Result;
use windows::Win32::System::Com::{CoDecrementMTAUsage, CoIncrementMTAUsage, CO_MTA_USAGE_COOKIE};

/// Own this from the application entry point until all WinRT consumers finish.
/// Workers clone the same owner, so their interfaces outlive a closing UI safely.
/// An embedding without `main` can retain this owner across multiple App lifetimes.
/// Acquisition may join an uninitialized thread to the implicit MTA; choose STA
/// first when needed. Do not acquire/drop it from TLS, DllMain or exit callbacks.
/// https://learn.microsoft.com/windows/win32/api/combaseapi/nf-combaseapi-coincrementmtausage
pub struct WinRtRuntime {
    cookie: CO_MTA_USAGE_COOKIE,
}

// SAFETY: the SDK explicitly permits incrementing MTA usage on one thread and
// decrementing it on another. The opaque cookie is immutable, and Arc ensures
// exactly one decrement after the final UI/worker owner drops.
unsafe impl Send for WinRtRuntime {}
unsafe impl Sync for WinRtRuntime {}

impl WinRtRuntime {
    pub fn shared() -> Result<Arc<Self>> {
        static CURRENT: Mutex<Weak<WinRtRuntime>> = Mutex::new(Weak::new());
        let mut current = CURRENT.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(runtime) = current.upgrade() {
            return Ok(runtime);
        }
        // SAFETY: normal runtime entry, after callers choose their apartment.
        let cookie = unsafe { CoIncrementMTAUsage() }?;
        let runtime = Arc::new(Self { cookie });
        *current = Arc::downgrade(&runtime);
        Ok(runtime)
    }
}

impl Drop for WinRtRuntime {
    fn drop(&mut self) {
        // SAFETY: the last owner releases its one successful usage reference,
        // after all associated interfaces and outside process/DLL teardown.
        let _ = unsafe { CoDecrementMTAUsage(self.cookie) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::ComGuard;
    use windows::Win32::System::Com::{
        CoGetApartmentType, APTTYPE, APTTYPEQUALIFIER, APTTYPE_MAINSTA, APTTYPE_STA,
    };

    #[test]
    fn runtime_is_shared_without_changing_explicit_sta_and_can_end_on_a_worker() {
        std::thread::spawn(|| {
            let _sta = ComGuard::sta().unwrap();
            let runtime = WinRtRuntime::shared().unwrap();
            let other = WinRtRuntime::shared().unwrap();
            assert!(Arc::ptr_eq(&runtime, &other));
            let mut apartment = APTTYPE::default();
            let mut qualifier = APTTYPEQUALIFIER::default();
            // SAFETY: both outputs are valid and this thread owns explicit STA.
            unsafe { CoGetApartmentType(&mut apartment, &mut qualifier) }.unwrap();
            assert!(matches!(apartment, APTTYPE_STA | APTTYPE_MAINSTA));
            drop(other);
            std::thread::spawn(move || drop(runtime)).join().unwrap();
        })
        .join()
        .unwrap();
    }
}
