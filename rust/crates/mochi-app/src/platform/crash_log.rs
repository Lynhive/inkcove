//! 进程级 Panic 钩子与本地崩溃日志留存，配合 release `panic = "unwind"` 保障后台异常可追溯。
use std::backtrace::Backtrace;
use std::fs;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::Once;

const MAX_CRASH_LOGS: usize = 20;

pub fn crash_log_dir() -> PathBuf {
    if mochi_core::distribution::is_store() {
        return mochi_core::distribution::store_data_dir().join("crashes");
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Inkcove").join("crashes")
}

/// 在进程入口安装一次 panic 钩子，将崩溃上下文与回溯写入本地日志目录。
pub fn install_panic_hook() {
    if cfg!(test) || std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some() {
        return;
    }
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let report = format_panic_report(info);
            let _ = write_crash_log(&crash_log_dir(), &report);
            previous(info);
        }));
    });
}

fn panic_payload_message(info: &PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "<non-string panic payload>".to_owned()
    }
}

fn format_panic_report(info: &PanicHookInfo<'_>) -> String {
    let timestamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f %:z");
    let thread = std::thread::current();
    let thread_name = thread.name().unwrap_or("<unnamed>");
    let location = info
        .location()
        .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
        .unwrap_or_else(|| "<unknown>".to_owned());
    let message = panic_payload_message(info);
    let backtrace = Backtrace::force_capture();
    format!(
        "Inkcove Crash Report\n\
         Version: {}\n\
         Channel: {}\n\
         Timestamp: {}\n\
         PID: {}\n\
         Thread: {}\n\
         Location: {}\n\
         Message: {}\n\
         \n\
         Backtrace:\n\
         {}\n",
        env!("CARGO_PKG_VERSION"),
        if mochi_core::distribution::is_store() {
            "microsoft-store"
        } else {
            "standalone"
        },
        timestamp,
        std::process::id(),
        thread_name,
        location,
        message,
        backtrace
    )
}

pub(crate) fn write_crash_log(dir: &Path, report: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let path = dir.join(format!("crash-{stamp}-{}.log", std::process::id()));
    fs::write(&path, report)?;
    prune_old_logs(dir, MAX_CRASH_LOGS);
    Ok(path)
}

fn prune_old_logs(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut logs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("crash-") && n.ends_with(".log"))
        })
        .collect();
    if logs.len() <= keep {
        return;
    }
    logs.sort();
    let remove_count = logs.len().saturating_sub(keep);
    for old in logs.into_iter().take(remove_count) {
        let _ = fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_crash_log_and_prunes_oldest_entries() {
        let dir_dir = tempfile::tempdir().unwrap();
        let dir = dir_dir.path().to_path_buf();
        for i in 0..24 {
            let name = format!("crash-20261119-0000{i:02}-000-1.log");
            fs::write(dir.join(name), format!("report {i}")).unwrap();
        }
        let newest = write_crash_log(&dir, "Inkcove Crash Report\nMessage: synthetic").unwrap();
        assert!(newest.is_file());
        let remaining: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "log"))
            .collect();
        assert_eq!(remaining.len(), MAX_CRASH_LOGS);
        let content = fs::read_to_string(&newest).unwrap();
        assert!(content.contains("synthetic"));
    }

    #[test]
    fn catch_unwind_contains_worker_panics() {
        let outcome = std::panic::catch_unwind(|| {
            panic!("simulated worker panic");
        });
        assert!(outcome.is_err());
    }
}
