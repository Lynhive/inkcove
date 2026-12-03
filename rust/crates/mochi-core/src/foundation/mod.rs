//! 跨平台零业务依赖底层原语（路径、原子写盘、颜色、时间、URL 与文本算法）。

#[allow(unused_imports)]
pub(super) use crate::*;

pub mod color;
pub mod fs_atomic;
pub mod html;
pub mod json2;
pub mod jstime;
pub mod mochi_url;
pub mod object_reference;
pub mod paths;
pub mod text_diff;
pub mod text_util;
pub mod work_pool;
