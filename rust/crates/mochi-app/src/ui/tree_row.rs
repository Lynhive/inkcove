//! 可移植的文件树行模型（原 `shell::Row`）。
//!
//! 渲染层（`ui::sidebar`）只吃这份纯数据，不依赖 Windows-only 的 `shell`。
//! 字段与 `shell::Row` 原样一致：`shell` 里 `pub use` 回来，Windows 侧不受影响。
use std::path::PathBuf;

/// 扁平化后的一行。渲染层只认这个，不认树。
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub path: PathBuf,
    pub depth: usize,
    pub is_dir: bool,
    /// 映射文件夹是挂载在知识库目录中的虚拟入口，不能参与物理文件移动。
    pub is_mapped_folder: bool,
    /// 目录或挂载了子文档的文档是否已展开。
    pub expanded: bool,
    /// 目录或文档是否包含子项，用于决定是否绘制折叠三角。
    pub has_children: bool,
}
