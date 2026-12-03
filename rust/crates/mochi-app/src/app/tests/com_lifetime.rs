use crate::app::App;

#[test]
fn app_constructor_retains_com_until_all_app_fields_drop() {
    std::thread::spawn(|| {
        let fixture = crate::test_support::SettingsFixture::new();
        let app = App::with_settings(fixture.service()).unwrap();
        assert_eq!(
            mochi_platform::com::ComGuard::mta().err().unwrap().code(),
            windows::Win32::Foundation::RPC_E_CHANGED_MODE,
        );
        drop(app);
        let _mta = mochi_platform::com::ComGuard::mta().unwrap();
    })
    .join()
    .unwrap();
}
