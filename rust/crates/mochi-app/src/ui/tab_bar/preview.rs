//! 在无需创建真实工作区的情况下渲染标签栏各状态预览。
use super::*;

pub fn snapshot(output: &std::path::Path) -> windows::core::Result<()> {
    let mut renderer = crate::gfx::Renderer::new()?;
    let snapshot = renderer.prepare_snapshot(1280, 560, 192.0)?;
    let mut list = DrawList::new();
    let tabs = [Tab {
        title: "哈希表.md".into(),
        dirty: false,
        pinned: false,
        favorite: false,
        preview: false,
    }];
    for (row, dark) in [false, true].into_iter().enumerate() {
        let p = theme::tokens().palette(dark);
        let y = row as f32 * 140.0;
        list.rect(Rect::new(0.0, y, 640.0, y + 140.0), p.background);
        for (column, label) in ["默认", "悬停", "按下"].into_iter().enumerate() {
            let x = 20.0 + column as f32 * 208.0;
            list.text(
                Rect::new(x, y + 18.0, x + 180.0, y + 40.0),
                label,
                TextStyle::Caption,
                p.muted,
            );
            let hit = (column != 0).then_some(Hit::Close(0));
            set_pointer_hit(hit);
            set_close_pressed((column == 2).then_some(0));
            paint(
                &mut list,
                Rect::new(x, y + 54.0, x + 188.0, y + 94.0),
                &tabs,
                Some(0),
                false,
                p,
            );
        }
    }
    set_pointer_hit(None);
    set_close_pressed(None);
    renderer.present(windows::Win32::Foundation::HWND::default(), 0xffffff, &list)?;
    renderer.save_snapshot(&snapshot, output)
}
