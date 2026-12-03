//! 实现浏览器剪藏扩展与 Inkcove 之间的原生消息通信入口。
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("inkcove-clipper-host {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    #[cfg(windows)]
    if let Err(error) = mochi_core::web_clipper::native::host_main() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}
