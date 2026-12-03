//! Thread-affine COM initialization and balanced apartment teardown.
use std::{marker::PhantomData, rc::Rc, sync::Arc};
use windows::core::Result;
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};

mod runtime;
pub use runtime::WinRtRuntime;

enum Teardown {
    Com,
    Ole,
    WinRt,
}

/// Owns one successful apartment initialization, including S_FALSE.
/// The guard cannot move to another thread or be shared between threads.
///
/// ```compile_fail
/// use mochi_platform::com::ComGuard;
/// fn require_send<T: Send>() {}
/// require_send::<ComGuard>();
/// ```
///
/// ```compile_fail
/// use mochi_platform::com::ComGuard;
/// fn require_sync<T: Sync>() {}
/// require_sync::<ComGuard>();
/// ```
#[must_use = "keep the apartment guard alive until its COM objects have dropped"]
pub struct ComGuard {
    teardown: Teardown,
    _thread: PhantomData<Rc<()>>,
    _runtime: Option<Arc<WinRtRuntime>>,
}

impl ComGuard {
    pub fn sta() -> Result<Self> {
        Self::initialize(COINIT_APARTMENTTHREADED)
    }

    /// Take an owned reference to the existing STA/MTA, or create STA if absent.
    pub fn current_or_sta() -> Result<Self> {
        match Self::sta() {
            Err(error) if error.code() == windows::Win32::Foundation::RPC_E_CHANGED_MODE => {
                Self::mta()
            }
            result => result,
        }
    }

    pub fn mta() -> Result<Self> {
        Self::initialize(COINIT_MULTITHREADED)
    }

    /// OLE STA initialization, required by Shell drag-and-drop and clipboard APIs.
    pub fn ole_sta() -> Result<Self> {
        use windows::Win32::System::Ole::OleInitialize;
        // SAFETY: reserved pointer is null; successful calls own one OLE teardown.
        unsafe { OleInitialize(None) }?;
        Ok(Self {
            teardown: Teardown::Ole,
            _thread: PhantomData,
            _runtime: None,
        })
    }

    /// WinRT MTA initialization, paired with RoUninitialize.
    pub fn winrt_mta() -> Result<Self> {
        Self::initialize_winrt(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED)
    }

    /// Retain the current WinRT STA/MTA, or initialize MTA on a new worker.
    pub fn winrt_current_or_mta() -> Result<Self> {
        match Self::winrt_mta() {
            Err(error) if error.code() == windows::Win32::Foundation::RPC_E_CHANGED_MODE => {
                Self::initialize_winrt(windows::Win32::System::WinRT::RO_INIT_SINGLETHREADED)
            }
            result => result,
        }
    }

    fn initialize_winrt(apartment: windows::Win32::System::WinRT::RO_INIT_TYPE) -> Result<Self> {
        use windows::Win32::System::WinRT::RoInitialize;
        // SAFETY: a successful reference is owned and released on this thread.
        unsafe { RoInitialize(apartment) }?;
        let mut guard = Self {
            teardown: Teardown::WinRt,
            _thread: PhantomData,
            _runtime: None,
        };
        // The apartment was selected first; acquiring the MTA owner cannot
        // silently turn an intended STA into an implicit MTA.
        guard._runtime = Some(WinRtRuntime::shared()?);
        Ok(guard)
    }

    fn initialize(apartment: windows::Win32::System::Com::COINIT) -> Result<Self> {
        // SAFETY: the reserved pointer is null; a successful call is owned by a
        // thread-affine guard and balanced on that same thread, also for S_FALSE.
        unsafe { CoInitializeEx(None, apartment) }.ok()?;
        Ok(Self {
            teardown: Teardown::Com,
            _thread: PhantomData,
            _runtime: None,
        })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: construction succeeded, and !Send/!Sync keeps teardown here.
        unsafe {
            match self.teardown {
                Teardown::Com => CoUninitialize(),
                Teardown::Ole => windows::Win32::System::Ole::OleUninitialize(),
                Teardown::WinRt => windows::Win32::System::WinRT::RoUninitialize(),
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_success_and_changed_mode_preserve_the_original_apartment() {
        std::thread::spawn(|| {
            let sta = ComGuard::sta().unwrap();
            let nested = ComGuard::sta().unwrap();
            drop(nested);
            assert_eq!(
                ComGuard::mta().err().unwrap().code().0,
                0x80010106u32 as i32
            );
            drop(sta);
            let _mta = ComGuard::mta().unwrap();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn consecutive_jobs_can_choose_different_apartments_on_one_thread() {
        std::thread::spawn(|| {
            {
                let _mta = ComGuard::mta().unwrap();
                let current = ComGuard::current_or_sta().unwrap();
                assert_eq!(
                    ComGuard::sta().err().unwrap().code(),
                    windows::Win32::Foundation::RPC_E_CHANGED_MODE
                );
                drop(current);
            }
            {
                let _sta = ComGuard::current_or_sta().unwrap();
                let nested = ComGuard::current_or_sta().unwrap();
                drop(nested);
            }
            let _mta = ComGuard::mta().unwrap();
        })
        .join()
        .unwrap();
    }
}
