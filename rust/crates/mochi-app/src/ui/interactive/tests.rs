use std::path::Path;

use super::scene::parse_color;
use super::*;
use crate::ui::draw::{DrawCmd, DrawList};
use crate::ui::theme;

const DFS: &str = include_str!("fixtures/dfs.html");

fn area() -> Rect {
    Rect::new(0.0, 0.0, 1000.0, 900.0)
}

/// 第一次绘制时创建运行时并执行页面脚本。
fn open(source: &str) -> (State, DrawList) {
    let state = State::from_source(Path::new("demo.html"), source);
    let mut list = DrawList::new();
    state.paint(&mut list, area(), None, &theme::configured_palette(false));
    (state, list)
}

fn repaint(state: &State) -> DrawList {
    let mut list = DrawList::new();
    state.paint(&mut list, area(), None, &theme::configured_palette(false));
    list
}

fn page(body: &str) -> String {
    format!("<!doctype html><html><head><meta name=\"mochi-interactive\"></head><body>{body}</body></html>")
}

fn text_of(state: &State, id: &str) -> String {
    fn find<'a>(n: &'a page::PageNode, id: &str) -> Option<&'a page::PageNode> {
        if n.attr("id") == Some(id) {
            return Some(n);
        }
        n.c.iter().find_map(|c| find(c, id))
    }
    let dom = state.dom();
    find(&dom, id).map(|n| n.text_content()).unwrap_or_default()
}

fn hit_for(state: &State, id: &str) -> (Hit, Rect) {
    let node = state.element_by_id(id).expect("element");
    let (entries, _, _) = state.layout_entries(area());
    entries
        .into_iter()
        .find_map(|(r, h)| match h {
            Hit::Element(n, _) if n == node => Some((h, r)),
            _ => None,
        })
        .expect("hit area")
}

fn click(state: &State, id: &str) {
    let (hit, rect) = hit_for(state, id);
    let (x, y) = (
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    );
    state.press(hit, x, y);
    state.release(Some((x, y)));
}

fn errors(state: &State) -> Vec<String> {
    state.errors()
}

#[test]
fn marker_detection_requires_meta_tag() {
    assert!(is_interactive_source(
        "<head><meta name=\"mochi-interactive\" content=\"1\"></head>"
    ));
    assert!(is_interactive_source("<META NAME='Mochi-Interactive'>"));
    assert!(!is_interactive_source("<p>mochi-interactive</p>"));
    assert!(!is_interactive_source(
        "<meta charset=utf-8><title>x</title>"
    ));
}

#[test]
fn css_colors_parse() {
    assert_eq!(parse_color("#0f172a"), Some((0x0F172A, 1.0)));
    assert_eq!(parse_color("#fff"), Some((0xFFFFFF, 1.0)));
    assert_eq!(parse_color("#22c55e88").map(|c| c.0), Some(0x22C55E));
    assert!((parse_color("#22c55e88").unwrap().1 - 0x88 as f32 / 255.0).abs() < 1e-4);
    assert_eq!(parse_color("rgb(255, 0, 0)"), Some((0xFF0000, 1.0)));
    assert_eq!(parse_color("rgba(0 0 255 / 50%)"), Some((0x0000FF, 0.5)));
    assert_eq!(parse_color("hsl(120, 100%, 50%)"), Some((0x00FF00, 1.0)));
    assert_eq!(parse_color("SteelBlue"), Some((0x4682B4, 1.0)));
    assert_eq!(parse_color("transparent").map(|c| c.1), Some(0.0));
    assert_eq!(parse_color("not-a-color"), None);
}

#[test]
fn page_parse_extracts_scripts_hidden_classes_and_canvas_backdrop() {
    let parsed = page::parse(DFS);
    assert_eq!(parsed.title, "深度优先搜索（DFS）");
    assert_eq!(parsed.scripts.len(), 1);
    assert!(parsed.hidden_classes.contains(&"hidden".to_owned()));
    let canvas = parsed.body.c.iter().find(|n| n.tag() == "canvas").unwrap();
    assert_eq!(
        parsed.canvas_backgrounds.get(&canvas.i),
        Some(&Paint {
            rgb: 0x0F172A,
            alpha: 1.0
        })
    );
}

#[test]
fn dfs_demo_runs_steps_and_draws_vector_scene() {
    let (state, list) = open(DFS);
    assert!(errors(&state).is_empty(), "{:?}", errors(&state));
    assert!(validate::check(&page::parse(DFS)).is_empty());
    let canvas = state.element_by_id("graph").unwrap();
    let scene = state.scene(canvas).expect("canvas scene");
    let fills = scene
        .ops
        .iter()
        .filter(|op| matches!(op, Op::Fill { .. }))
        .count();
    let strokes = scene
        .ops
        .iter()
        .filter(|op| matches!(op, Op::Stroke { .. }))
        .count();
    let texts = scene
        .ops
        .iter()
        .filter(|op| matches!(op, Op::Text { .. }))
        .count();
    assert_eq!((fills, strokes, texts), (9, 9, 9));
    assert!(list.cmds().iter().any(|c| matches!(
        c,
        DrawCmd::Canvas {
            backdrop: Some((0x0F172A, _)),
            ..
        }
    )));
    assert_eq!(text_of(&state, "stack"), "A");

    for _ in 0..4 {
        click(&state, "step");
    }
    // 与浏览器的 textContent 一致：相邻 <li> 的文字直接相连。
    assert_eq!(text_of(&state, "order"), "访问 A访问 B");
    assert!(text_of(&state, "stack").starts_with('C'));
    // 每一步都整块清空后重绘，场景不会累积。
    let scene = state.scene(canvas).unwrap();
    assert_eq!(scene.ops.len(), 27);
    let current = scene.ops.iter().find_map(|op| match op {
        Op::Fill {
            paint,
            shadow: Some(_),
            ..
        } => Some(paint.rgb),
        _ => None,
    });
    assert_eq!(current, Some(0xF59E0B));

    let step = state.element_by_id("step").unwrap();
    let mut clicks = 0;
    while clicks < 40 {
        let (entries, _, _) = state.layout_entries(area());
        if !entries
            .iter()
            .any(|(_, h)| *h == Hit::Element(step, Control::Button))
        {
            break;
        }
        click(&state, "step");
        clicks += 1;
    }
    // 9 次访问、9 次压栈（C 被 A 与 F 各压一次），最后一步宣布完成；之后按钮禁用。
    assert_eq!(clicks + 4, 9 + 9 + 1);
    assert_eq!(text_of(&state, "order").matches("访问").count(), 9);
    assert!(text_of(&state, "done").contains("遍历完成"));
    let (entries, _, _) = state.layout_entries(area());
    assert!(!entries
        .iter()
        .any(|(_, h)| *h == Hit::Element(step, Control::Button)));
    assert!(errors(&state).is_empty(), "{:?}", errors(&state));
}

#[test]
fn keyboard_reaches_page_listeners() {
    let (state, _) = open(DFS);
    assert!(state.key_down(0x20, false));
    assert!(state.key_down(0x27, false));
    assert_eq!(text_of(&state, "order"), "访问 A");
    let (quiet, _) = open(&page("<p>no listener</p>"));
    assert!(!quiet.key_down(0x20, false));
}

#[test]
fn range_drag_updates_value_and_fires_input() {
    let (state, _) = open(DFS);
    let (hit, rect) = hit_for(&state, "speed");
    let y = (rect.top + rect.bottom) / 2.0;
    state.press(hit, rect.right - 1.0, y);
    assert_eq!(text_of(&state, "speed-label"), "1500 ms");
    state.drag_to(rect.left + 1.0, y);
    assert_eq!(text_of(&state, "speed-label"), "100 ms");
    state.release(None);
    assert!(errors(&state).is_empty(), "{:?}", errors(&state));
}

#[test]
fn timers_animation_frames_and_promises_run_on_tick() {
    let source = page(
        "<p id=out>0</p><p id=raf>0</p><p id=async>wait</p><script>
        let n = 0;
        const id = setInterval(() => { n++; document.getElementById('out').textContent = n; if (n === 3) clearInterval(id); }, 10);
        requestAnimationFrame(t => { document.getElementById('raf').textContent = t > 0 ? 'frame' : 'bad'; });
        (async () => { await new Promise(r => setTimeout(r, 5)); document.getElementById('async').textContent = 'done'; })();
        </script>",
    );
    let (state, _) = open(&source);
    assert!(state.next_delay().is_some());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while text_of(&state, "out") != "3" && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(12));
        state.tick();
    }
    assert_eq!(text_of(&state, "out"), "3");
    assert_eq!(text_of(&state, "raf"), "frame");
    assert_eq!(text_of(&state, "async"), "done");
    assert_eq!(state.next_delay(), None);
}

#[test]
fn no_op_timer_and_equal_dom_updates_do_not_dirty_the_page() {
    let (state, _) = open(&page(
        "<p id=out>same</p><script>setTimeout(() => {
          document.getElementById('out').textContent = 'same';
          document.title = document.title;
        }, 0);</script>",
    ));
    assert!(!state.tick());
    assert_eq!(state.next_delay(), None);
    assert!(state.errors().is_empty());
}

#[test]
fn input_and_resize_invalidate_cached_idle_and_future_wakes() {
    let (state, _) = open(&page(
        "<p id=out>before</p><button id=start>start</button><button id=stop>stop</button><script>
        let timer;
        document.getElementById('start').onclick = () => timer = setTimeout(() => document.getElementById('out').textContent = 'input', 60000);
        document.getElementById('stop').onclick = () => clearTimeout(timer);
        addEventListener('resize', () => setTimeout(() => document.getElementById('out').textContent = 'resize', 0));
        </script>",
    ));
    assert_eq!(state.next_delay(), None);
    let initial_queries = state.script_vm_calls().2;
    for _ in 0..4 {
        assert_eq!(state.next_delay(), None);
    }
    assert_eq!(state.script_vm_calls().2, initial_queries);
    click(&state, "start");
    assert!(state.next_delay().is_some_and(|delay| delay > 59000));
    click(&state, "stop");
    assert_eq!(state.next_delay(), None);
    state.paint(
        &mut DrawList::new(),
        Rect::new(0.0, 0.0, 800.0, 900.0),
        None,
        &theme::configured_palette(false),
    );
    assert!(state.next_delay().is_some());
    assert!(state.tick());
    assert_eq!(text_of(&state, "out"), "resize");
    assert_eq!(state.next_delay(), None);
}

#[test]
fn failed_schedule_lookup_does_not_cache_the_page_as_idle() {
    let (state, _) = open(&page(
        "<p id=out>before</p><script>
        const originalValues = Map.prototype.values;
        let failLookup = true;
        Map.prototype.values = function() {
          if (failLookup) { failLookup = false; throw new Error('retry schedule lookup'); }
          return originalValues.call(this);
        };
        setTimeout(() => document.getElementById('out').textContent = 'after', 0);
        </script>",
    ));
    assert_eq!(state.next_delay(), None);
    assert!(state.next_delay().is_some());
    assert!(state.tick());
    assert_eq!(text_of(&state, "out"), "after");
}

#[test]
fn source_size_limit_applies_before_parsing_inline_html() {
    let source = "x".repeat(MAX_SOURCE_BYTES + 1);
    let state = State::from_source(Path::new("oversized.html"), &source);
    assert_eq!(state.dom().text_content(), "");
    assert_eq!(state.errors().len(), 1);
    assert_eq!(state.script_memory(), 0);
    assert_eq!(
        measure_embed_height(&source, 600.0),
        mochi_core::ai::rich_response::EMBED_MIN_HEIGHT
    );
}

#[test]
fn resize_tracks_dom_container_geometry_and_does_not_reenter() {
    let (state, _) = open(&page(
        "<div id=container><p id=out>small</p></div><button id=grow>grow</button><script>
        let n = 0;
        addEventListener('resize', () => {
          console.log('resize:' + ++n);
          document.getElementById('container').appendChild(document.createElement('p')).textContent = 'added';
        });
        document.getElementById('grow').onclick = () => document.getElementById('out').textContent = 'long text '.repeat(100);
        </script>",
    ));
    let before = state.logs().len();
    click(&state, "grow");
    repaint(&state);
    assert_eq!(state.logs().len(), before + 1);
    let revision = state.inner.borrow().dom_rev;
    repaint(&state);
    repaint(&state);
    assert_eq!(state.logs().len(), before + 1);
    assert_eq!(state.inner.borrow().dom_rev, revision);
    assert!(state.errors().is_empty(), "{:?}", state.errors());
}

#[test]
fn animation_frames_share_an_exact_sixteen_millisecond_deadline() {
    let engine = rquickjs::Runtime::new().unwrap();
    let context = rquickjs::Context::full(&engine).unwrap();
    context.with(|ctx| {
        ctx.eval::<(), _>(
            "globalThis.testNow = 0; globalThis.__mochi_host = { now: () => testNow, log() {} };",
        ).unwrap();
        ctx.eval::<(), _>(include_str!("prelude.js")).unwrap();
        ctx.eval::<(), _>("globalThis.frames = 0; function frame() { frames++; requestAnimationFrame(frame); } requestAnimationFrame(frame);").unwrap();
        let eval = |code: &str| ctx.eval::<f64, _>(code).unwrap();
        assert_eq!(eval("__mochi.nextDelay()"), 16.0);
        assert_eq!(eval("testNow = 15; __mochi.tick(); frames"), 0.0);
        assert_eq!(eval("testNow = 16; __mochi.tick(); frames"), 1.0);
        assert_eq!(eval("__mochi.nextDelay()"), 16.0);
        assert_eq!(eval("testNow = 32; __mochi.tick(); frames"), 2.0);
        assert_eq!(eval("__mochi.nextDelay()"), 16.0);
        assert_eq!(eval("testNow = 1000; __mochi.tick(); frames"), 3.0);
        assert_eq!(eval("__mochi.nextDelay()"), 16.0);
    });
}

#[test]
fn canvas_revisions_follow_canvas_submissions_across_dom_repaints() {
    let source = page(
        "<p id=out>before</p><canvas id=cv width=200 height=100></canvas>
        <button id=text>text</button><button id=size>size</button><script>
        const cv = document.getElementById('cv');
        cv.getContext('2d').fillRect(1, 1, 5, 5);
        document.getElementById('text').onclick = () => document.getElementById('out').textContent = 'after';
        document.getElementById('size').onclick = () => cv.width = 300;
        </script>",
    );
    let (state, _) = open(&source);
    let id = state.element_by_id("cv").unwrap();
    let before = state.scene(id).unwrap();
    click(&state, "text");
    repaint(&state);
    let dom_repaint = state.scene(id).unwrap();
    assert_eq!(dom_repaint.identity, before.identity);
    assert_eq!(dom_repaint.canvas_rev, before.canvas_rev);
    click(&state, "size");
    let resized = state.scene(id).unwrap();
    assert_eq!(resized.identity, before.identity);
    assert_eq!(resized.canvas_rev, before.canvas_rev + 1);
    assert!(resized.ops.is_empty());
    assert!(!before.ops.is_empty());
    let (other, _) = open(&source);
    assert_eq!(other.element_by_id("cv"), Some(id));
    assert_ne!(other.scene(id).unwrap().identity, before.identity);
}

#[test]
fn runaway_scripts_are_interrupted_and_halted() {
    let (state, _) = open(&page("<script>while (true) {}</script><p id=after>ok</p>"));
    assert!(
        errors(&state).iter().any(|e| e.contains("1500")),
        "{:?}",
        errors(&state)
    );
    assert_eq!(text_of(&state, "after"), "ok");
    let (looping, _) = open(&page(
        "<script>setInterval(() => { while (true) {} }, 1);</script>",
    ));
    for _ in 0..6 {
        if looping.halted().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
        looping.tick();
        // 调度查询成功不应清零超时计数。
        looping.next_delay();
    }
    assert_eq!(looping.halted(), Some(Halt::Timeout));
    assert_eq!(looping.next_delay(), None);
    repaint(&looping);
}

#[test]
fn memory_limit_stops_the_page() {
    let (state, _) = open(&page(
        "<script>const keep = []; for (;;) keep.push(new Array(100000).fill(1));</script>",
    ));
    assert_eq!(state.halted(), Some(Halt::Memory));
    assert!(state.script_memory() <= runtime::MEMORY_LIMIT as i64 + 1024 * 1024);
}

#[test]
fn sandbox_exposes_no_io() {
    let (state, _) = open(&page(
        "<p id=out></p><script>
        document.getElementById('out').textContent = [typeof fetch, typeof XMLHttpRequest, typeof require,
          typeof std, typeof os, typeof WebSocket, typeof __mochi_host].join(',');
        </script>",
    ));
    assert_eq!(
        text_of(&state, "out"),
        "undefined,undefined,undefined,undefined,undefined,undefined,undefined"
    );
}

#[test]
fn dom_api_subset_behaves_like_browsers() {
    let (state, _) = open(&page(
        "<ul id=list class=items><li class=a>1</li><li class='a b'>2</li></ul><p id=out></p>
        <div id=box hidden>secret</div><select id=sel><option>x</option><option selected>y</option></select>
        <input id=chk type=checkbox><script>
        const list = document.querySelector('#list');
        list.innerHTML += '<li class=\"a\">3</li>';
        const items = document.querySelectorAll('ul.items > li.a');
        const both = document.querySelectorAll('.a.b').length;
        list.firstElementChild.classList.add('first');
        const out = [items.length, both, list.children[0].matches('.first'), list.lastChild.textContent,
          document.getElementById('sel').value, list.closest('body') === document.body,
          JSON.stringify(list.getBoundingClientRect().width > 0), document.getElementById('box').hidden];
        document.getElementById('out').textContent = out.join('|');
        document.getElementById('chk').addEventListener('change', e => { document.getElementById('out').textContent = 'checked=' + e.target.checked; });
        </script>",
    ));
    assert!(errors(&state).is_empty(), "{:?}", errors(&state));
    assert_eq!(text_of(&state, "out"), "3|1|true|3|y|true|true|true");
    assert_eq!(text_of(&state, "box"), "");
    click(&state, "chk");
    assert_eq!(text_of(&state, "out"), "checked=true");
    click(&state, "sel");
    let dom = state.dom();
    let label = |n: &page::PageNode| n.attr("label").map(str::to_owned);
    fn find<'a>(n: &'a page::PageNode, id: &str) -> Option<&'a page::PageNode> {
        if n.attr("id") == Some(id) {
            return Some(n);
        }
        n.c.iter().find_map(|c| find(c, id))
    }
    assert_eq!(find(&dom, "sel").and_then(label), Some("x".into()));
}

#[test]
fn canvas_pointer_events_use_element_coordinates() {
    let (state, _) = open(&page(
        "<canvas id=c width=200 height=100></canvas><p id=out></p><script>
        const c = document.getElementById('c');
        c.addEventListener('click', e => {
          const r = c.getBoundingClientRect();
          document.getElementById('out').textContent = Math.round(e.offsetX) + ',' + Math.round(e.offsetY) + ',' + Math.round(e.clientX - r.left);
        });
        </script>",
    ));
    let (hit, rect) = hit_for(&state, "c");
    state.press(hit, rect.left + 50.0, rect.top + 20.0);
    state.release(Some((rect.left + 50.0, rect.top + 20.0)));
    assert_eq!(text_of(&state, "out"), "50,20,50");
}

#[test]
fn script_errors_are_reported_without_stopping_the_page() {
    let (state, _) = open(&page(
        "<button id=b onclick=\"missing()\">go</button><p id=out>ok</p><script>
        document.getElementById('out').textContent = 'ran';
        </script>",
    ));
    click(&state, "b");
    assert_eq!(text_of(&state, "out"), "ran");
    assert!(errors(&state).iter().any(|e| e.contains("missing")));
    assert_eq!(state.halted(), None);
}

#[test]
fn validator_lists_unsupported_features() {
    let parsed = page::parse(&page(
        "<script src=\"https://cdn.example.com/d3.js\"></script><svg></svg><input type=number>
        <script>fetch('/x'); ctx.drawImage(img, 0, 0);</script>",
    ));
    let kinds: Vec<(&str, String)> = validate::check(&parsed)
        .into_iter()
        .map(|i| (i.kind, i.detail))
        .collect();
    assert!(kinds.contains(&("external_script", "https://cdn.example.com/d3.js".into())));
    assert!(kinds.contains(&("element", "<svg>".into())));
    assert!(kinds.contains(&("input", "<input type=\"number\">".into())));
    assert!(kinds.contains(&("api", "fetch".into())));
    assert!(kinds.contains(&("api", "drawImage".into())));
}

#[test]
fn trail_animation_scene_is_bounded() {
    let (state, _) = open(&page(
        "<canvas id=c width=100 height=100></canvas><script>
        const ctx = document.getElementById('c').getContext('2d');
        for (let i = 0; i < 40000; i++) ctx.fillRect(i % 100, 0, 1, 1);
        </script>",
    ));
    let scene = state.scene(state.element_by_id("c").unwrap()).unwrap();
    assert_eq!(scene.ops.len(), scene::MAX_OPS.min(20_000));
}

#[test]
fn dfs_demo_script_heap_stays_small() {
    let (state, _) = open(DFS);
    for _ in 0..60 {
        click(&state, "step");
        click(&state, "reset");
    }
    let used = state.script_memory();
    assert!(
        used > 0 && used < 4 * 1024 * 1024,
        "script heap {used} bytes"
    );
}

#[cfg(windows)]
#[test]
fn viewer_loads_only_marked_html_as_interactive() {
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let marked = dir.join("demo.html");
    let plain = dir.join("clip.html");
    std::fs::write(&marked, DFS).unwrap();
    std::fs::write(
        &plain,
        "<html><head><title>网页保存</title></head><body>x</body></html>",
    )
    .unwrap();
    assert!(is_interactive_file(&marked));
    assert!(!is_interactive_file(&plain));
    let kind = crate::ui::viewer::detect(&marked);
    assert!(matches!(
        crate::ui::viewer::load(&marked, &kind),
        crate::ui::viewer::Content::Interactive(_)
    ));
    assert!(matches!(
        crate::ui::viewer::load(&plain, &kind),
        crate::ui::viewer::Content::Unsupported { message: None }
    ));
}

/// 内置 Skill「互动演示」里的示例必须能在本运行时中无错误运行。
#[test]
fn skill_guide_example_runs_cleanly() {
    let guide = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../mochi-core/assets/interactive-html-guide.md"
    ));
    let start = guide
        .find(
            "```html
",
        )
        .expect("example")
        + "```html
"
        .len();
    let example = &guide[start..start + guide[start..].find("```").unwrap()];
    assert!(is_interactive_source(example));
    assert!(validate::check(&page::parse(example)).is_empty());
    let (state, _) = open(example);
    assert!(errors(&state).is_empty(), "{:?}", errors(&state));
    assert_eq!(text_of(&state, "status"), "比较 5 和 3");
    click(&state, "step");
    assert_eq!(text_of(&state, "status"), "比较 5 和 8");
    let scene = state.scene(state.element_by_id("view").unwrap()).unwrap();
    assert_eq!(scene.ops.len(), 7);
}

/// 粒子动画每帧的脚本与绘制列表开销：`cargo test ... bench_particle_frame -- --ignored --nocapture`。
#[test]
#[ignore]
fn bench_particle_frame() {
    let (state, _) = open(&page(
        "<canvas id=c width=640 height=360></canvas><script>
        const c = document.getElementById('c'), ctx = c.getContext('2d');
        const ps = Array.from({length: 120}, (_, i) => ({x: i * 5, y: i * 3 % 360, vx: 1, vy: 0.5, h: i * 3}));
        function loop() {
          ctx.clearRect(0, 0, c.width, c.height);
          for (const p of ps) {
            p.x = (p.x + p.vx) % 640; p.y = (p.y + p.vy) % 360;
            ctx.beginPath(); ctx.arc(p.x, p.y, 5, 0, Math.PI * 2);
            ctx.fillStyle = `hsl(${p.h % 360}, 80%, 60%)`; ctx.fill();
          }
          requestAnimationFrame(loop);
        }
        requestAnimationFrame(loop);
        </script>",
    ));
    let (mut tick, mut paint) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(16));
        let t = std::time::Instant::now();
        state.tick();
        tick += t.elapsed();
        let t = std::time::Instant::now();
        std::hint::black_box(repaint(&state));
        paint += t.elapsed();
    }
    println!(
        "tick {:?}/frame, draw list {:?}/frame",
        tick / 60,
        paint / 60
    );
}

#[test]
fn responsive_flex_canvas_fills_embed_card_without_bottom_blank_space() {
    let source = r#"<!DOCTYPE html>
<html lang="zh">
<head>
<meta charset="utf-8">
<meta name="mochi-interactive" content="height=440">
<title>内存布局与栈帧</title>
<style>
html,body{margin:0;height:100%}
body{display:flex;flex-direction:column;overflow:hidden}
.hint{flex:0 0 auto;display:flex;gap:8px;align-items:baseline}
canvas{display:block;width:100%;flex:1 1 auto;min-height:200px}
.bar{flex:0 0 auto;display:flex;gap:8px}
</style>
</head>
<body>
<div class="hint"><b id="t"></b><span id="d"></span></div>
<canvas id="cv"></canvas>
<div class="bar">
  <button id="prev">上一步</button>
  <button id="next">下一步</button>
</div>
<script>
const cv = document.getElementById('cv'), ctx = cv.getContext('2d');
document.getElementById('t').textContent = 'leave / ret';
document.getElementById('d').textContent = 'leave 恢复 RSP 与 RBP';
function resizeAndDraw() {
  const r = cv.getBoundingClientRect();
  cv.width = Math.round(r.width);
  cv.height = Math.round(r.height);
  ctx.clearRect(0, 0, cv.width, cv.height);
  if (r.height >= 200 && r.width >= 500) {
    ctx.fillStyle = '#1f3a6b';
    ctx.fillText('Stack（栈）', 60, 60);
    ctx.fillText('main 函数的栈帧', r.width - 120, 80);
  }
}
requestAnimationFrame(resizeAndDraw);
</script>
</body>
</html>"#;

    let card_w = 784.0;
    let card_h = measure_embed_height(source, card_w);
    assert_eq!(card_h, 440.0);

    let embed_area = Rect::from_size(0.0, 0.0, card_w, card_h);
    let state = State::embedded("内存布局与栈帧", source);
    let mut list = DrawList::new();
    state.paint(
        &mut list,
        embed_area,
        None,
        &theme::configured_palette(false),
    );
    std::thread::sleep(std::time::Duration::from_millis(20));
    state.tick();

    let mut list2 = DrawList::new();
    state.paint(
        &mut list2,
        embed_area,
        None,
        &theme::configured_palette(false),
    );
    assert!(errors(&state).is_empty(), "{:?}", errors(&state));

    let (entries, body, content_h) = state.layout_entries(embed_area);
    let cv_id = state.element_by_id("cv").unwrap();
    let cv_rect = entries
        .iter()
        .find_map(|(r, h)| (*h == Hit::Element(cv_id, Control::Canvas)).then_some(*r))
        .expect("canvas hit rect");
    assert!(
        cv_rect.width() > 700.0 && cv_rect.height() > 300.0,
        "responsive flex canvas stayed too small: {cv_rect:?}"
    );
    assert!(
        (content_h - body.height()).abs() <= 2.0,
        "expected card content ({content_h}) to fill card body ({}) without blank tail",
        body.height()
    );

    let scene = state.scene(cv_id).expect("canvas scene");
    let drawn_texts: Vec<&str> = scene
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(drawn_texts.contains(&"Stack（栈）"), "{drawn_texts:?}");
    assert!(drawn_texts.contains(&"main 函数的栈帧"), "{drawn_texts:?}");

    // `.hint` 声明了 `display: flex; gap: 8px`，相邻 `<b>` 与 `<span>` 之间应插入视觉间距，不粘连。
    let run_texts: Vec<&str> = list2
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !run_texts.iter().any(|t| t.contains("retleave")),
        "adjacent flex children glued together: {run_texts:?}"
    );
}

#[test]
fn fixed_canvas_embed_shrinks_bloated_meta_height_to_actual_content() {
    let source = r#"<!DOCTYPE html>
<html>
<head>
<meta name="mochi-interactive" content="height=620">
<title>紧凑演示</title>
</head>
<body>
<p id="status"></p>
<canvas id="view" width="600" height="200"></canvas>
<div><button id="step">下一步</button><button id="reset">重置</button></div>
<script>
document.getElementById('status').textContent = '初始状态';
</script>
</body>
</html>"#;
    let measured = measure_embed_height(source, 760.0);
    assert!(
        (280.0..=360.0).contains(&measured),
        "bloated meta height=620 should shrink to fit content, got {measured}"
    );
}
