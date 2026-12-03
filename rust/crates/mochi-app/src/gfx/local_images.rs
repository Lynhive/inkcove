use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::SystemTime;

use super::resources::bitmap_source;

pub(super) fn local_path(source: &str) -> Option<&Path> {
    if source.is_empty() || source.contains("://") {
        return None;
    }
    // A drive letter (including a verbatim Windows path) is the only colon
    // accepted here; protocol/data resources have independent lifecycles.
    if let Some(index) = source.find(':') {
        if index != 1 || !source.as_bytes()[0].is_ascii_alphabetic() {
            let verbatim_drive = matches!(
                Path::new(source).components().next(),
                Some(std::path::Component::Prefix(prefix))
                    if matches!(prefix.kind(), std::path::Prefix::VerbatimDisk(_))
            );
            if !verbatim_drive {
                return None;
            }
        }
    }
    Some(Path::new(source))
}

pub(super) fn matches_path(source: &str, changed: &Path, recursive: bool) -> bool {
    let Some(path) = local_path(source) else {
        return false;
    };
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let changed = std::path::absolute(changed).unwrap_or_else(|_| changed.to_path_buf());
    if recursive {
        mochi_core::paths::path_is_within(&changed, &path)
    } else {
        mochi_core::paths::paths_equal(&changed, &path)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

impl Stamp {
    fn read(path: &Path) -> Option<Self> {
        let metadata = path.metadata().ok()?;
        metadata.is_file().then(|| Self {
            modified: metadata.modified().ok(),
            len: metadata.len(),
        })
    }
}

struct Source {
    stamp: Option<Stamp>,
    last_frame: u64,
    failed: bool,
}

/// Metadata follows bitmap residency. Only first entry, viewport re-entry and
/// explicit file events check the filesystem; a continuously visible frame is
/// a borrowed-key lookup, including when multiple thumbnail sizes share a file.
#[derive(Default)]
pub(super) struct LocalImages {
    sources: HashMap<String, Source>,
    frame: u64,
    #[cfg(test)]
    pub(super) checks: usize,
}

impl LocalImages {
    pub(super) fn refresh(&mut self, visible: &HashSet<String>) -> Vec<String> {
        self.frame = self.frame.wrapping_add(1);
        let mut changed = Vec::new();
        for key in visible {
            let source = bitmap_source(key);
            let Some(path) = local_path(source) else {
                continue;
            };
            if let Some(previous) = self.sources.get_mut(source) {
                if previous.last_frame == self.frame
                    || previous.last_frame.wrapping_add(1) == self.frame
                {
                    previous.last_frame = self.frame;
                    continue;
                }
            }
            #[cfg(test)]
            {
                self.checks += 1;
            }
            let stamp = Stamp::read(path);
            if self
                .sources
                .get(source)
                .is_none_or(|previous| previous.failed || previous.stamp != stamp)
            {
                changed.push(source.to_owned());
            }
            self.sources.insert(
                source.to_owned(),
                Source {
                    stamp,
                    last_frame: self.frame,
                    failed: false,
                },
            );
        }
        changed
    }

    pub(super) fn mark_failed(&mut self, source: &str) {
        if let Some(source) = self.sources.get_mut(source) {
            source.failed = true;
        }
    }

    pub(super) fn forget(&mut self, source: &str) {
        self.sources.remove(source);
    }

    pub(super) fn forget_prefix(&mut self, prefix: &str) {
        self.sources.retain(|source, _| !source.starts_with(prefix));
    }

    pub(super) fn invalidate(&mut self, path: &Path, recursive: bool) {
        self.sources
            .retain(|source, _| !matches_path(source, path, recursive));
    }

    pub(super) fn clear(&mut self) {
        self.sources.clear();
        self.frame = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_image_paths_exclude_protocol_resources_and_match_directory_boundaries() {
        for source in [
            "https://example.test/a",
            "mem://pdf/a",
            "math://a",
            "data:image/png,a",
        ] {
            assert!(local_path(source).is_none());
            assert!(!matches_path(source, Path::new("."), true));
        }
        assert!(local_path("C:/images/a.png").is_some());
        assert!(local_path(r"\\?\C:\images\a.png").is_some());
        assert!(local_path("images/a.png").is_some());
        assert!(matches_path("images/a.png", Path::new("images"), true));
        assert!(!matches_path(
            "images-next/a.png",
            Path::new("images"),
            true
        ));
    }
}
