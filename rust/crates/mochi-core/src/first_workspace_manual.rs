//! The consolidated manual offered when the user creates their first workspace.
use anyhow::{ensure, Context, Result};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const MANUAL_NAME: &str = "Inkcove-使用手册.mc";
const MANUAL: &[u8] = include_bytes!("../assets/first-workspace-manual/Inkcove-使用手册.mc");

macro_rules! illustrations {
    ($($name:literal),+ $(,)?) => {
        &[$(($name, include_bytes!(concat!("../assets/first-workspace-manual/assets/", $name)).as_slice())),+]
    };
}

const IMAGES: &[(&str, &[u8])] = illustrations!(
    "1789444337553-87132-0.webp",
    "1789444481718-87132-1.webp",
    "1789460939350-40272-0.webp",
    "1789992689176-81992-1.webp",
    "1789993752590-72872-0.webp",
    "1789993976491-72872-1.webp",
    "1789994059730-72872-2.webp",
    "1789994762294-72872-3.webp",
    "1789995453673-72872-6.webp",
    "1789997838340-65764-2.webp",
    "1789998106090-65764-3.webp",
    "1789998416374-65764-5.webp",
    "1789998867495-65764-6.webp",
    "1795972597112-71884-0.png",
    "manual-agenda-month.webp",
    "manual-agenda-week.webp",
    "manual-ai-page.webp",
    "manual-desktop-cards.webp",
    "manual-home.webp",
);

/// Publish the document last so a visible manual already has all its illustrations.
pub fn install(root: &Path) -> Result<()> {
    let library = child_directory(root, crate::paths::KNOWLEDGE_BASE_TYPE_NAME)?;
    let folder = child_directory(&library, "Inkcove")?;
    let images = child_directory(&folder, "assets")?;
    for (name, contents) in IMAGES {
        write_if_absent(&images.join(name), contents)?;
    }
    write_if_absent(&folder.join(MANUAL_NAME), MANUAL)?;
    crate::workspace::WorkspaceService::new(root)?.create_library(
        "knowledge-base",
        crate::paths::KNOWLEDGE_BASE_TYPE_NAME,
        "Inkcove",
        None,
    )?;
    Ok(())
}

fn child_directory(parent: &Path, name: &str) -> Result<PathBuf> {
    let path = parent.join(name);
    match fs::create_dir(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(&path)?;
            ensure!(
                meta.is_dir() && !crate::paths::is_link_or_junction(&meta),
                "Expected a workspace directory at {}",
                path.display()
            );
        }
        Err(e) => return Err(e).with_context(|| path.display().to_string()),
    }
    Ok(path)
}

fn write_if_absent(path: &Path, contents: &[u8]) -> Result<()> {
    match crate::fs_atomic::write_new_atomic(path, contents) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(path)?;
            ensure!(
                meta.is_file() && !crate::paths::is_link_or_junction(&meta),
                "Expected a workspace file at {}",
                path.display()
            );
            Ok(())
        }
        Err(e) => Err(e).with_context(|| path.display().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn installs_the_manual_and_every_linked_image_without_overwriting_edits() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("知识库/Inkcove");
        install(root.path()).unwrap();
        let manual = folder.join(MANUAL_NAME);
        assert_eq!(fs::read(&manual).unwrap(), MANUAL);
        let doc = std::str::from_utf8(MANUAL).unwrap();
        let pattern = regex::Regex::new(r#"\./assets/([^")\s<>]+)"#).unwrap();
        let linked: BTreeSet<_> = pattern
            .captures_iter(doc)
            .map(|m| m.get(1).unwrap().as_str())
            .collect();
        assert_eq!(linked, IMAGES.iter().map(|(name, _)| *name).collect());
        for (name, bytes) in IMAGES {
            assert_eq!(fs::read(folder.join("assets").join(name)).unwrap(), *bytes);
        }
        let edited_image = folder.join("assets").join(IMAGES[0].0);
        fs::write(&edited_image, b"edited image").unwrap();
        fs::write(&manual, "我的笔记").unwrap();
        install(root.path()).unwrap();
        assert_eq!(fs::read(&edited_image).unwrap(), b"edited image");
        assert_eq!(fs::read_to_string(manual).unwrap(), "我的笔记");
    }
}
