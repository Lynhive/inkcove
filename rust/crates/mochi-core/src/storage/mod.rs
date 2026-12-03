//! 工作区文件系统、Git 时光机、监听对账、AppData 同步与收藏夹。

#[allow(unused_imports)]
pub(super) use crate::*;

pub mod domain;
pub mod favorites;
pub mod files;
pub mod git;
pub mod link_files;
pub mod mapped_folders;
pub mod recovery;
pub mod rename;
pub mod rename_links;
pub mod shell;
pub mod sidecars;
pub mod sync_appdata;
pub mod time_machine;
pub mod transfer;
pub mod watcher;
pub mod workspace;
