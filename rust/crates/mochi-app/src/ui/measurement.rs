//! 纯 UI 接口，供宿主提供文字排版能力。不允许 Win32 对象穿过此接口。
use super::{draw::TextStyle, text::Emphasis};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

#[derive(Debug, Clone)]
pub struct Cluster {
    pub start: usize,
    pub end: usize,
    pub leading: f32,
    pub trailing: f32,
    pub advance: f32,
}
#[derive(Debug, Clone, Default)]
pub struct Shape {
    pub width: f32,
    pub clusters: Vec<Cluster>,
}
impl Shape {
    pub fn caret(&self, byte: usize) -> f32 {
        for c in &self.clusters {
            if byte <= c.start {
                return c.leading;
            }
            if byte < c.end {
                return c.leading;
            }
        }
        self.clusters.last().map_or(0.0, |c| c.trailing)
    }
    pub fn hit(&self, x: f32) -> usize {
        self.clusters
            .iter()
            .flat_map(|c| [(c.start, c.leading), (c.end, c.trailing)])
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(0, |c| c.0)
    }
}
pub trait Backend {
    fn shape(&self, text: &str, style: TextStyle, emphasis: Emphasis) -> Option<Rc<Shape>>;
}
#[derive(Default)]
struct Registry {
    backends: Vec<Weak<dyn Backend>>,
    primary: Option<Weak<dyn Backend>>,
}
thread_local! {static BACKENDS:RefCell<Registry>=RefCell::new(Registry::default());}
thread_local! {static EPOCH:std::cell::Cell<u64>=const {std::cell::Cell::new(0)};}
/// 渲染器或格式发生变化后，布局缓存不能继续复用旧几何信息。
pub fn invalidate() {
    EPOCH.with(|e| e.set(e.get().wrapping_add(1)));
}
/// Invalidate cached measurements only when `backend` is the active backend.
pub fn invalidate_backend<T: Backend + ?Sized + 'static>(backend: &Rc<T>) {
    let active = BACKENDS.with(|backends| {
        let mut backends = backends.borrow_mut();
        primary(&mut backends)
    });
    let is_active = active
        .as_ref()
        .is_some_and(|active| Rc::as_ptr(active) as *const () == Rc::as_ptr(backend) as *const ());
    if is_active {
        invalidate();
    }
}
pub fn epoch() -> u64 {
    let _ = backend();
    EPOCH.with(|e| e.get())
}
pub fn register(backend: Rc<dyn Backend>) {
    BACKENDS.with(|b| {
        let mut b = b.borrow_mut();
        b.backends.retain(|backend| backend.strong_count() > 0);
        b.backends.push(Rc::downgrade(&backend));
        let _ = primary(&mut b);
    });
}
fn backend() -> Option<Rc<dyn Backend>> {
    BACKENDS.with(|b| primary(&mut b.borrow_mut()))
}
fn primary(backends: &mut Registry) -> Option<Rc<dyn Backend>> {
    if let Some(primary) = backends.primary.as_ref().and_then(Weak::upgrade) {
        return Some(primary);
    }

    backends
        .backends
        .retain(|backend| backend.strong_count() > 0);
    let next = backends.backends.first().cloned();
    let changed = match (&backends.primary, &next) {
        (Some(old), Some(new)) => !Weak::ptr_eq(old, new),
        (None, None) => false,
        _ => true,
    };
    if changed {
        backends.primary = next.clone();
        invalidate();
    }
    next.and_then(|backend| backend.upgrade())
}
pub fn available() -> bool {
    backend().is_some()
}
pub fn shape(text: &str, style: TextStyle, emphasis: Emphasis) -> Option<Rc<Shape>> {
    backend()?.shape(text, style, emphasis.font_emphasis())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestBackend;

    impl Backend for TestBackend {
        fn shape(&self, _text: &str, _style: TextStyle, _emphasis: Emphasis) -> Option<Rc<Shape>> {
            None
        }
    }

    fn test_backend() -> Rc<dyn Backend> {
        Rc::new(TestBackend)
    }

    #[test]
    fn auxiliary_lifecycle_and_refresh_do_not_change_epoch() {
        let main = test_backend();
        register(main.clone());
        let active_epoch = epoch();

        let auxiliary = test_backend();
        register(auxiliary.clone());
        assert_eq!(epoch(), active_epoch);

        invalidate_backend(&auxiliary);
        assert_eq!(epoch(), active_epoch);

        drop(auxiliary);
        assert_eq!(epoch(), active_epoch);

        invalidate_backend(&main);
        assert_eq!(epoch(), active_epoch.wrapping_add(1));
    }

    #[test]
    fn dropping_primary_selects_next_backend_and_changes_epoch_once() {
        let main = test_backend();
        let next = test_backend();
        register(main.clone());
        register(next.clone());
        let active_epoch = epoch();

        drop(main);
        assert!(available());
        let switched_epoch = epoch();
        assert_eq!(switched_epoch, active_epoch.wrapping_add(1));

        invalidate_backend(&next);
        assert_eq!(epoch(), switched_epoch.wrapping_add(1));
    }
}
