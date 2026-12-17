//! 在 Windows 构建时嵌入应用图标，并配置许可证文件的打包方式。
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // 生成 build/icon.ico。
        let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
        let icon = manifest.join("../../../build/icon.ico");
        println!("cargo:rerun-if-changed={}", icon.display());
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let resource = out.join("mochi-app.rc");
        let mut resource_text = String::new();
        if icon.is_file() {
            let icon_path = icon.to_string_lossy().replace('\\', "\\\\");
            resource_text.push_str(&format!("101 ICON \"{icon_path}\"\n"));
        } else {
            println!("cargo:warning=build/icon.ico is missing; run `node scripts/generate-icons.mjs` before packaging");
        }

        let version = std::env::var("CARGO_PKG_VERSION").unwrap();
        let mut parts = version
            .split(['.', '-'])
            .map(|part| part.parse::<u16>().unwrap_or(0));
        let numeric_version = format!(
            "{},{},{},0",
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0)
        );
        resource_text.push_str(&format!(
            r#"
    1 VERSIONINFO
    FILEVERSION {numeric_version}
    PRODUCTVERSION {numeric_version}
    FILEOS 0x40004
    FILETYPE 0x1
    BEGIN
        BLOCK "StringFileInfo"
        BEGIN
            BLOCK "040904b0"
            BEGIN
                VALUE "FileDescription", "Inkcove\0"
                VALUE "FileVersion", "{version}\0"
                VALUE "OriginalFilename", "Inkcove.exe\0"
                VALUE "ProductName", "Inkcove\0"
                VALUE "ProductVersion", "{version}\0"
            END
        END
        BLOCK "VarFileInfo"
        BEGIN
            VALUE "Translation", 0x409, 1200
        END
    END
    "#
        ));
        std::fs::write(&resource, resource_text).expect("write Windows application resource");
        embed_resource::compile(&resource, embed_resource::NONE)
            .manifest_optional()
            .expect("embed Windows application resource");

        // 本包只链接可执行程序/测试，不发布 DLL；无需 MSVC 的导入库和导出文件。
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            // 子窗口使用 WS_EX_LAYERED 必须声明 Windows 8+ awareness；同时应用于测试程序。
            let windows_manifest = manifest.join("assets/windows.manifest");
            println!("cargo:rerun-if-changed={}", windows_manifest.display());
            println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
            println!(
                "cargo:rustc-link-arg=/MANIFESTINPUT:{}",
                windows_manifest.display()
            );
            println!("cargo:rustc-link-arg=/NOIMPLIB");
            println!("cargo:rustc-link-arg=/NOEXP");
        }

    }

    // 打包时将 licenses/ 目录与 Inkcove.exe 一并包含。
    println!("cargo:rerun-if-changed=assets/licenses");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    if let Some(profile) = out.ancestors().nth(3) {
        let destination = profile.join("licenses");
        std::fs::create_dir_all(&destination).expect("create license output");
        for name in [
            "ratex-MIT.txt",
            "katex-MIT.txt",
            "katex-OFL.txt",
            "katex-FONT-NOTICE.txt",
            "lucide-ISC.txt",
            "fluent-emoji-MIT.txt",
            "phosphor-MIT.txt",
            "quickjs-ng-MIT.txt",
            "rquickjs-MIT.txt",
            "libgit2-COPYING.txt",
            "sqlite-vec-MIT.txt",
            "THIRD_PARTY_LICENSES.txt",
        ] {
            std::fs::copy(
                std::path::Path::new("assets/licenses").join(name),
                destination.join(name),
            )
            .expect("copy third-party license");
        }
        // 服务商预设已编译进 mochi-core，许可文件位于其资源目录。
        let presets = std::path::Path::new("../mochi-core/assets/provider-presets.LICENSE");
        println!("cargo:rerun-if-changed={}", presets.display());
        std::fs::copy(presets, destination.join("provider-presets-MIT.txt"))
            .expect("copy provider preset license");
    }
}
