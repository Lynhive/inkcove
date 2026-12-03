use super::*;

#[test]
fn round_trip_preserves_frontmatter_code_math_and_reorders_chapters_losslessly() {
    let source = "\
---
title: 异步运行时研究
tags: [tokio, rust]
---

# 异步运行时研究

本文探讨任务调度与取消安全。

## 调度器架构
工作窃取队列的核心指标：

- 全局注入队列
  - 低频兜底拉取
- 本地双端队列
  - LIFO 槽位优化缓存局部性

```rust
fn steal_batch(worker: &Worker) {
    // # 代码块里的井号绝不能当成标题
    // - 代码块里的横杠绝不能当成列表
}
```

### 尾延迟优化
$$
L_{99} = \\mu + 2.33\\sigma
$$

## 取消安全分析
1. 检查 `select!` 分支幂等性
2. 使用 `CancellationToken`
";

    let (mut doc, meta) = markdown_to_mindmap("异步运行时研究", source);
    assert_eq!(doc.node_title(&[]).as_deref(), Some("异步运行时研究"));
    assert_eq!(doc.node_title(&[0]).as_deref(), Some("调度器架构"));
    assert_eq!(doc.node_title(&[0, 0]).as_deref(), Some("全局注入队列"));
    assert_eq!(doc.node_title(&[0, 0, 0]).as_deref(), Some("低频兜底拉取"));
    assert_eq!(doc.node_title(&[0, 1]).as_deref(), Some("本地双端队列"));
    assert_eq!(doc.node_title(&[0, 2]).as_deref(), Some("尾延迟优化"));
    assert_eq!(doc.node_title(&[1]).as_deref(), Some("取消安全分析"));

    // 未编辑状态下的还原必须完整保留正文段落、代码块、数学公式与 Frontmatter 行。
    let untouched = apply_mindmap_to_markdown(&doc, &meta);
    assert_eq!(untouched, source);

    // 1. Rename a list item and a chapter in the MindMap
    doc.set_title(&[0, 1], "无锁本地双端队列").unwrap();
    doc.set_title(&[1], "一、取消安全深度剖析").unwrap();

    // 2. Press Tab (`add_child`) under "一、取消安全深度剖析" ([1]) to add a sub-section
    let added = doc.add_child(&[1], "Drop 守卫模式").unwrap();
    assert_eq!(added, vec![1, 2]);

    // 3. Drag "一、取消安全深度剖析" ([1]) before "调度器架构" ([0]).
    let moved = doc.move_node_relative(&[1], &[0], false).unwrap();
    assert_eq!(moved, vec![0]);

    let rewritten = apply_mindmap_to_markdown(&doc, &meta);
    assert!(rewritten.starts_with("---\ntitle: 异步运行时研究\ntags: [tokio, rust]\n---\n"));
    let pos_cancel = rewritten.find("## 一、取消安全深度剖析").unwrap();
    let pos_drop_guard = rewritten.find("### Drop 守卫模式").unwrap();
    let pos_sched = rewritten.find("## 调度器架构").unwrap();
    assert!(pos_cancel < pos_drop_guard && pos_drop_guard < pos_sched);
    assert!(rewritten.contains("- 无锁本地双端队列"));
    assert!(rewritten.contains("fn steal_batch(worker: &Worker)"));
    assert!(rewritten.contains("L_{99} = \\mu + 2.33\\sigma"));
    assert!(rewritten.contains("1. 检查 `select!` 分支幂等性"));
}

#[test]
fn split_markdown_slides_respects_fences_and_splits_h2_and_hr() {
    let md = "\
---
title: 组会汇报：墨池空间透镜
author: Example
---

# 墨池一稿三态透镜
周五组会 · 2026-11-15

## 核心设计动机
不再往 PPT 手工搬运代码与公式：

```rust
fn demo() {
    let sep = \"---\";
    // ## not a slide split!
}
```

---

$$
\\int_0^\\infty e^{-x^2} dx = \\frac{\\sqrt{\\pi}}{2}
$$

````mochi-interactive
<!doctype html><html><body><button id=\"run\">交互演示</button></body></html>
````

## 多维表格与总结
:::mochi-base
source: ./实验记录.mcb
:::
";

    let slides = split_markdown_slides("组会汇报", md);
    assert_eq!(slides.len(), 4);
    assert!(slides[0].is_cover);
    assert_eq!(slides[0].title, "墨池一稿三态透镜");
    assert_eq!(slides[1].title, "核心设计动机");
    assert!(slides[1].markdown.contains("let sep = \"---\";"));
    assert!(slides[2].markdown.contains("mochi-interactive"));
    assert_eq!(slides[3].title, "多维表格与总结");
    assert!(slides[3].markdown.contains(":::mochi-base"));
}

#[test]
fn strips_html_tags_and_backslash_escapes_for_display_while_round_tripping_losslessly() {
    let source = "\
# Web1
签到题
### 1\\. 漏洞成因与考察本质
1. <strong>开局接口 </strong><code>POST /api/start</code>
# 逆向2
### <strong>《Go 秘匣：碎片密钥与内嵌资源》</strong>
#### 1\\. 核心考点拆解
### 阶段三：提取 <code>embed.FS</code> / <code>//go:embed</code> 内嵌密文
# 密码1
## <strong>答案</strong>
## <strong>解题过程</strong>
### <strong>1\\. Two-Time Pad 漏洞原理</strong>
";

    assert_eq!(
        clean_heading_markdown("1\\. 漏洞成因与考察本质"),
        "1. 漏洞成因与考察本质"
    );
    assert_eq!(
        clean_heading_markdown("<strong>《Go 秘匣：碎片密钥与内嵌资源》</strong>"),
        "《Go 秘匣：碎片密钥与内嵌资源》"
    );
    assert_eq!(
        clean_heading_markdown(
            "阶段三：提取 <code>embed.FS</code> / <code>//go:embed</code> 内嵌密文"
        ),
        "阶段三：提取 embed.FS / //go:embed 内嵌密文"
    );
    assert_eq!(
        clean_heading_markdown("<strong>1\\. Two-Time Pad 漏洞原理</strong>"),
        "1. Two-Time Pad 漏洞原理"
    );

    let (doc, meta) = markdown_to_mindmap("题目", source);
    assert_eq!(doc.node_title(&[0]).as_deref(), Some("Web1"));
    assert_eq!(
        doc.node_title(&[0, 0]).as_deref(),
        Some("1. 漏洞成因与考察本质")
    );
    assert_eq!(
        doc.node_title(&[0, 0, 0]).as_deref(),
        Some("开局接口 POST /api/start")
    );
    assert_eq!(
        doc.node_title(&[1, 0]).as_deref(),
        Some("《Go 秘匣：碎片密钥与内嵌资源》")
    );
    assert_eq!(
        doc.node_title(&[1, 0, 0]).as_deref(),
        Some("1. 核心考点拆解")
    );
    assert_eq!(
        doc.node_title(&[1, 1]).as_deref(),
        Some("阶段三：提取 embed.FS / //go:embed 内嵌密文")
    );

    // 未改动任何节点时，跳级标题（# -> ###）与原始 HTML/转义标记必须 100% 无损保留。
    let round_tripped = apply_mindmap_to_markdown(&doc, &meta);
    assert_eq!(round_tripped, source);

    // 演示文稿切片：密集章节不会被误判为封面，且幻灯片标题剥离原始 HTML 标签。
    let slides = split_markdown_slides("题目", source);
    assert!(!slides[0].is_cover);
    assert!(slides.iter().any(|s| s.title == "答案"));
    assert!(slides.iter().any(|s| s.title == "解题过程"));
}
