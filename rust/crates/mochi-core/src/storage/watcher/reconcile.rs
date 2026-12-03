use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, Metadata};
use std::path::{Component, Path, PathBuf};
use std::time::{Instant, SystemTime};

use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind};

use super::{WatchChangeType, WatchEvent};

pub(crate) struct RawMessage {
    received_at: Instant,
    kind: RawMessageKind,
}

enum RawMessageKind {
    Notify(notify::Result<Event>),
    Hints(Vec<WatchEvent>),
}

impl RawMessage {
    pub(crate) fn notify(root: &Path, event: notify::Result<Event>) -> Option<Self> {
        match &event {
            Ok(event) if event.need_rescan() => {}
            Ok(event) if matches!(&event.kind, EventKind::Access(_)) => return None,
            Ok(event)
                if !event
                    .paths
                    .iter()
                    .any(|path| path_is_within(root, path) && !is_ignored(root, path)) =>
            {
                return None;
            }
            Err(_) => {}
            _ => {}
        }
        Some(Self {
            received_at: Instant::now(),
            kind: RawMessageKind::Notify(event),
        })
    }

    pub(crate) fn hints(events: Vec<WatchEvent>) -> Self {
        let mut seen = HashSet::new();
        let events = events
            .into_iter()
            .rev()
            .filter(|event| {
                seen.insert((
                    event.kind,
                    path_key(&event.path),
                    event.old_path.as_deref().map(path_key),
                ))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        Self {
            received_at: Instant::now(),
            kind: RawMessageKind::Hints(events),
        }
    }

    pub(crate) fn coalescing_key(&self) -> Option<String> {
        match &self.kind {
            RawMessageKind::Hints(events) if events.len() == 1 => {
                let event = &events[0];
                (!event.kind.is_rename())
                    .then(|| format!("hint:{:?}:{}", event.kind, path_key(&event.path)))
            }
            RawMessageKind::Notify(Ok(event)) if event.paths.len() == 1 => {
                let op = match &event.kind {
                    EventKind::Create(_) => "create",
                    EventKind::Remove(_) => "remove",
                    EventKind::Modify(ModifyKind::Name(_)) => return None,
                    EventKind::Modify(_) => "modify",
                    _ => return None,
                };
                Some(format!("notify:{op}:{}", path_key(&event.paths[0])))
            }
            _ => None,
        }
    }

    /// A single-file content notification can use its own stability timer instead of
    /// waiting for unrelated workspace events to become quiet. Windows reports writes as
    /// `Modify(Any)`, so require the current path to be a file before treating it this way.
    pub(crate) fn stable_file_modify_path(&self) -> Option<PathBuf> {
        let RawMessageKind::Notify(Ok(event)) = &self.kind else {
            return None;
        };
        if !matches!(
            &event.kind,
            EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Any)
        ) || event.paths.len() != 1
        {
            return None;
        }
        let path = event.paths.first()?;
        fs::symlink_metadata(path)
            .ok()
            .filter(|metadata| metadata.is_file())
            .map(|_| path.clone())
    }

    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        match &self.kind {
            RawMessageKind::Notify(Ok(event)) => event.paths.clone(),
            RawMessageKind::Notify(Err(_)) => Vec::new(),
            RawMessageKind::Hints(events) => events
                .iter()
                .flat_map(|event| std::iter::once(event.path.clone()).chain(event.old_path.clone()))
                .collect(),
        }
    }

    pub(crate) fn is_full_rescan_notice(&self) -> bool {
        match &self.kind {
            RawMessageKind::Notify(Err(_)) => true,
            RawMessageKind::Notify(Ok(event)) => event.need_rescan(),
            RawMessageKind::Hints(_) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FileIdentity(u64, u64);

#[derive(Debug, Clone)]
struct InventoryEntry {
    path: PathBuf,
    is_dir: bool,
    identity: Option<FileIdentity>,
    modified: Option<SystemTime>,
    len: u64,
}

impl InventoryEntry {
    fn read(path: &Path, metadata: &Metadata) -> Self {
        Self {
            path: normalize_path(path),
            is_dir: metadata.is_dir(),
            identity: file_identity(path, metadata),
            modified: metadata.modified().ok(),
            len: metadata.len(),
        }
    }

    fn same_version(&self, other: &Self) -> bool {
        self.identity == other.identity
            && self.modified == other.modified
            && self.len == other.len
            && self.is_dir == other.is_dir
    }
}

#[derive(Default)]
struct ScanResult {
    entries: HashMap<String, InventoryEntry>,
    /// A failed branch must retain its old entries; its absence is not evidence of deletion.
    incomplete: Vec<PathBuf>,
}

#[derive(Clone, Copy)]
enum PathOp {
    Create,
    Modify,
    Remove,
}

struct PathHint {
    path: PathBuf,
    op: PathOp,
    before_baseline: bool,
}

struct RenameHint {
    from: PathBuf,
    to: PathBuf,
    is_dir: Option<bool>,
    confirmed_pair: bool,
}

#[derive(Default)]
struct ParsedBatch {
    paths: Vec<PathHint>,
    renames: Vec<RenameHint>,
    trusted_events: Vec<(WatchEvent, bool)>,
    rescan: bool,
}

pub(crate) struct Reconciler {
    root: PathBuf,
    inventory: HashMap<String, InventoryEntry>,
    initialized_at: Option<Instant>,
}

impl Reconciler {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root: normalize_path(&root),
            inventory: HashMap::new(),
            initialized_at: None,
        }
    }

    /// Called only on the watcher worker, after the OS watcher has been registered.
    pub(crate) fn initialize(&mut self) -> anyhow::Result<()> {
        if self.initialized_at.is_some() {
            return Ok(());
        }
        let snapshot = scan_path(&self.root, &self.root)?;
        self.inventory = snapshot.entries;
        self.initialized_at = Some(Instant::now());
        Ok(())
    }

    pub(crate) fn reconcile(&mut self, messages: Vec<RawMessage>) -> Vec<WatchEvent> {
        if messages.is_empty() {
            return Vec::new();
        }
        let baseline_at = self.initialized_at.unwrap_or_else(Instant::now);
        let parsed = parse_batch(messages, baseline_at);
        if parsed.rescan {
            return self.reconcile_roots(vec![self.root.clone()], &parsed);
        }

        let mut touched = parsed
            .paths
            .iter()
            .map(|hint| hint.path.clone())
            .chain(
                parsed
                    .renames
                    .iter()
                    .flat_map(|rename| [rename.from.clone(), rename.to.clone()]),
            )
            .chain(parsed.trusted_events.iter().flat_map(|(event, _)| {
                std::iter::once(event.path.clone()).chain(event.old_path.clone())
            }))
            .filter(|path| path_is_within(&self.root, path))
            .collect::<Vec<_>>();
        touched.sort_by_key(|path| path_key(path));
        touched.dedup_by(|a, b| path_key(a) == path_key(b));

        let roots = self.minimal_roots(touched);
        if roots.is_empty() {
            return Vec::new();
        }
        self.reconcile_roots(roots, &parsed)
    }

    fn minimal_roots(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut candidates = paths
            .into_iter()
            .map(|path| normalize_path(&path))
            .collect::<Vec<_>>();
        candidates.sort_by_key(|a| path_key(a));
        let mut roots: Vec<PathBuf> = Vec::new();
        for path in candidates {
            if !roots.iter().any(|root| path_is_within(root, &path)) {
                roots.push(path);
            }
        }
        roots
    }

    fn reconcile_roots(&mut self, roots: Vec<PathBuf>, parsed: &ParsedBatch) -> Vec<WatchEvent> {
        let old_scope = self
            .inventory
            .iter()
            .filter(|(_, entry)| roots.iter().any(|root| path_is_within(root, &entry.path)))
            .map(|(key, entry)| (key.clone(), entry.clone()))
            .collect::<HashMap<_, _>>();

        let mut new_scope = HashMap::new();
        let mut incomplete = Vec::new();
        for root in &roots {
            match scan_path(&self.root, root) {
                Ok(mut result) => {
                    new_scope.extend(result.entries.drain());
                    incomplete.append(&mut result.incomplete);
                }
                Err(_) => incomplete.push(root.clone()),
            }
        }
        // Do not turn unreadable branches into synthetic deletions.
        for (key, entry) in &old_scope {
            if incomplete
                .iter()
                .any(|prefix| path_is_within(prefix, &entry.path))
            {
                new_scope
                    .entry(key.clone())
                    .or_insert_with(|| entry.clone());
            }
        }

        let mut events = Vec::new();
        let mut handled_old = HashSet::new();
        let mut handled_new = HashSet::new();
        let mut forced_changes = HashSet::new();

        let mut explicit_renames = parsed
            .renames
            .iter()
            .map(|rename| RenameHint {
                from: normalize_path(&rename.from),
                to: normalize_path(&rename.to),
                is_dir: rename.is_dir,
                confirmed_pair: rename.confirmed_pair,
            })
            .chain(parsed.trusted_events.iter().filter_map(|(event, _before)| {
                if event.kind.is_rename() {
                    event.old_path.as_ref().map(|from| RenameHint {
                        from: normalize_path(from),
                        to: normalize_path(&event.path),
                        is_dir: Some(event.kind == WatchChangeType::RenameDir),
                        confirmed_pair: true,
                    })
                } else {
                    None
                }
            }))
            .collect::<Vec<_>>();
        explicit_renames =
            collapse_confirmed_rename_chains(explicit_renames, &self.root, &old_scope, &new_scope);
        explicit_renames.sort_by_key(|rename| {
            rename.is_dir.unwrap_or_else(|| {
                old_scope
                    .get(&path_key(&rename.from))
                    .or_else(|| new_scope.get(&path_key(&rename.to)))
                    .is_some_and(|entry| entry.is_dir)
            })
        });

        // Explicit native pairs retain notify's From/To or Both semantics. A matching stable
        // identity confirms the move; a trusted application hint can supply the pair directly.
        for rename in &explicit_renames {
            self.try_explicit_rename(
                rename,
                &old_scope,
                &new_scope,
                &mut handled_old,
                &mut handled_new,
                &mut forced_changes,
                &mut events,
            );
        }

        // A directory identity can prove a move even when a backend omitted a paired event.
        // Record one top-level move and suppress all descendant path events.
        let mut identity_moves = self.identity_moves(&old_scope, &new_scope);
        identity_moves.sort_by_key(|(old, new, is_dir)| (!*is_dir, path_key(old), path_key(new)));
        for (from, to, is_dir) in identity_moves {
            let old_key = path_key(&from);
            let new_key = path_key(&to);
            if handled_old.contains(&old_key) || handled_new.contains(&new_key) {
                continue;
            }
            if !is_visible(&self.root, &from) || !is_visible(&self.root, &to) {
                continue;
            }
            if is_dir {
                self.emit_directory_move(
                    &from,
                    &to,
                    &old_scope,
                    &new_scope,
                    &mut handled_old,
                    &mut handled_new,
                    &mut events,
                );
            } else {
                mark_move_scope(
                    &from,
                    &to,
                    false,
                    &old_scope,
                    &new_scope,
                    &mut handled_old,
                    &mut handled_new,
                );
                events.push(WatchEvent::renamed(from, to, false));
            }
        }

        // Case-only renames have the same case-folded key on Windows. Preserve the old spelling
        // from the inventory and recognize the new spelling when the identity stayed the same.
        for (key, old) in &old_scope {
            let Some(new) = new_scope.get(key) else {
                continue;
            };
            if handled_old.contains(key) || handled_new.contains(key) {
                continue;
            }
            if old.is_dir == new.is_dir
                && old.identity.is_some()
                && old.identity == new.identity
                && !same_spelling(&old.path, &new.path)
                && is_visible(&self.root, &old.path)
                && is_visible(&self.root, &new.path)
            {
                mark_move_scope(
                    &old.path,
                    &new.path,
                    old.is_dir,
                    &old_scope,
                    &new_scope,
                    &mut handled_old,
                    &mut handled_new,
                );
                events.push(WatchEvent::renamed(
                    old.path.clone(),
                    new.path.clone(),
                    old.is_dir,
                ));
            }
        }

        self.emit_state_changes(
            &old_scope,
            &new_scope,
            &handled_old,
            &handled_new,
            &forced_changes,
            &mut events,
        );

        // A Create/Remove can be the only notification for an atomic replacement. When the
        // destination exists on both sides, treat it as one Change even if identity or mtime
        // metadata cannot distinguish the replacement.
        for hint in &parsed.paths {
            let key = path_key(&hint.path);
            match hint.op {
                PathOp::Create | PathOp::Remove
                    if old_scope.contains_key(&key)
                        && new_scope.contains_key(&key)
                        && !new_scope.get(&key).is_some_and(|entry| entry.is_dir)
                        && is_visible(&self.root, &hint.path) =>
                {
                    forced_changes.insert(key);
                    events.push(WatchEvent::new(WatchChangeType::Change, hint.path.clone()));
                }
                PathOp::Modify
                    if new_scope.get(&key).is_some_and(|entry| !entry.is_dir)
                        && is_visible(&self.root, &hint.path) =>
                {
                    // Same-size writes can preserve timestamps; the notification itself is
                    // sufficient evidence that consumers should reread the file.
                    events.push(WatchEvent::new(WatchChangeType::Change, hint.path.clone()));
                }
                _ => {}
            }
        }

        // Trusted app hints cover writes that raced the baseline scan. Native echoes in the
        // same batch are coalesced by path, then become no-ops against the updated inventory.
        for (hint, before_baseline) in &parsed.trusted_events {
            let key = path_key(&hint.path);
            match hint.kind {
                WatchChangeType::Add | WatchChangeType::AddDir => {
                    if !is_visible(&self.root, &hint.path) || !new_scope.contains_key(&key) {
                        continue;
                    }
                    let exists_before = old_scope.contains_key(&key);
                    let kind = if forced_changes.contains(&key) {
                        WatchChangeType::Change
                    } else if exists_before && !before_baseline {
                        if hint.kind == WatchChangeType::AddDir {
                            WatchChangeType::AddDir
                        } else {
                            WatchChangeType::Change
                        }
                    } else {
                        hint.kind
                    };
                    events.push(WatchEvent::new(kind, hint.path.clone()));
                }
                WatchChangeType::Change => {
                    if is_visible(&self.root, &hint.path) && new_scope.contains_key(&key) {
                        events.push(WatchEvent::new(WatchChangeType::Change, hint.path.clone()));
                    }
                }
                WatchChangeType::Unlink | WatchChangeType::UnlinkDir => {
                    if !new_scope.contains_key(&key)
                        && (old_scope.contains_key(&key) || *before_baseline)
                        && is_visible(&self.root, &hint.path)
                    {
                        events.push(WatchEvent::new(hint.kind, hint.path.clone()));
                    }
                }
                WatchChangeType::Rename | WatchChangeType::RenameDir => {}
            }
        }

        // A pre-baseline native event was captured after watcher registration but before the
        // initial inventory completed. Preserve its semantic create/modify signal if the scan
        // already observed the final object.
        for hint in parsed.paths.iter().filter(|hint| hint.before_baseline) {
            let key = path_key(&hint.path);
            if !is_visible(&self.root, &hint.path) || !new_scope.contains_key(&key) {
                continue;
            }
            if old_scope
                .get(&key)
                .is_some_and(|old| new_scope.get(&key).is_some_and(|new| old.same_version(new)))
            {
                let kind = match hint.op {
                    PathOp::Create => {
                        if old_scope.contains_key(&key) {
                            WatchChangeType::Change
                        } else if new_scope.get(&key).is_some_and(|entry| entry.is_dir) {
                            WatchChangeType::AddDir
                        } else {
                            WatchChangeType::Add
                        }
                    }
                    PathOp::Modify => WatchChangeType::Change,
                    PathOp::Remove => WatchChangeType::Change,
                };
                events.push(WatchEvent::new(kind, hint.path.clone()));
            }
        }

        // Commit only the scopes that were scanned. Any inaccessible subtree was merged back
        // above, so its previous entries remain intact.
        for key in old_scope.keys() {
            self.inventory.remove(key);
        }
        self.inventory.extend(new_scope);

        deduplicate_events(events)
    }

    #[allow(clippy::too_many_arguments)]
    fn try_explicit_rename(
        &self,
        rename: &RenameHint,
        old_scope: &HashMap<String, InventoryEntry>,
        new_scope: &HashMap<String, InventoryEntry>,
        handled_old: &mut HashSet<String>,
        handled_new: &mut HashSet<String>,
        forced_changes: &mut HashSet<String>,
        events: &mut Vec<WatchEvent>,
    ) {
        let from_key = path_key(&rename.from);
        let to_key = path_key(&rename.to);
        let old_from = old_scope.get(&from_key);
        let new_to = new_scope.get(&to_key);
        if !is_visible(&self.root, &rename.to) || new_to.is_none() {
            return;
        }

        // Moving an ignored atomic-save temporary over an existing visible file is a content
        // replacement at the destination, never a visible rename from the ignored source.
        if !is_visible(&self.root, &rename.from) {
            if old_scope.contains_key(&to_key) {
                forced_changes.insert(to_key);
            }
            return;
        }
        let new_to = new_to.expect("checked above");
        let old_to = old_scope.get(&to_key);
        let Some(old_from) = old_from else {
            if old_to.is_some() {
                forced_changes.insert(to_key);
                return;
            }
            if rename.confirmed_pair {
                let is_dir = rename.is_dir.unwrap_or(new_to.is_dir);
                if is_dir == new_to.is_dir {
                    if is_dir {
                        self.emit_directory_move(
                            &rename.from,
                            &new_to.path,
                            old_scope,
                            new_scope,
                            handled_old,
                            handled_new,
                            events,
                        );
                    } else {
                        mark_move_scope(
                            &rename.from,
                            &rename.to,
                            false,
                            old_scope,
                            new_scope,
                            handled_old,
                            handled_new,
                        );
                        events.push(WatchEvent::renamed(
                            rename.from.clone(),
                            rename.to.clone(),
                            false,
                        ));
                    }
                }
            }
            return;
        };
        let is_dir = rename.is_dir.unwrap_or(old_from.is_dir);
        if is_dir != old_from.is_dir || is_dir != new_to.is_dir {
            return;
        }
        let same_key = from_key == to_key;
        let identity_matches = old_from.identity.is_some() && old_from.identity == new_to.identity;
        let destination_was_present = old_to.is_some() && !same_key;
        let identity_compatible =
            identities_confirm_move(old_from.identity, new_to.identity, rename.confirmed_pair);
        // Stable identity wins even when this path was occupied before the batch (directory
        // swaps commonly pass through a temporary name). With no prior destination, a native
        // paired rename remains authoritative if the destination was atomically replaced after
        // the move; report both the move and a content change at its final path.
        let accept = identity_matches
            || !destination_was_present && (rename.confirmed_pair || identity_compatible);

        if !accept {
            if destination_was_present {
                forced_changes.insert(to_key);
            }
            return;
        }

        if !same_key && !identity_matches && !rename.confirmed_pair {
            return;
        }
        if is_dir {
            self.emit_directory_move(
                &old_from.path,
                &new_to.path,
                old_scope,
                new_scope,
                handled_old,
                handled_new,
                events,
            );
        } else {
            mark_move_scope(
                &rename.from,
                &rename.to,
                false,
                old_scope,
                new_scope,
                handled_old,
                handled_new,
            );
            events.push(WatchEvent::renamed(
                rename.from.clone(),
                rename.to.clone(),
                false,
            ));
            if matches!((old_from.identity, new_to.identity), (Some(old), Some(new)) if old != new)
            {
                events.push(WatchEvent::new(
                    WatchChangeType::Change,
                    new_to.path.clone(),
                ));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_directory_move(
        &self,
        from: &Path,
        to: &Path,
        old_scope: &HashMap<String, InventoryEntry>,
        new_scope: &HashMap<String, InventoryEntry>,
        handled_old: &mut HashSet<String>,
        handled_new: &mut HashSet<String>,
        events: &mut Vec<WatchEvent>,
    ) {
        let from = normalize_path(from);
        let to = normalize_path(to);
        let from_key = path_key(&from);
        let to_key = path_key(&to);
        if handled_old.contains(&from_key) || handled_new.contains(&to_key) {
            return;
        }

        let old_has_tree = old_scope.keys().any(|key| {
            key == &from_key
                || old_scope
                    .get(key)
                    .is_some_and(|e| path_is_within(&from, &e.path))
        });
        handled_old.insert(from_key.clone());
        handled_new.insert(to_key.clone());

        if old_has_tree {
            let identity_moves = self.identity_moves(old_scope, new_scope);
            for (child_from, child_to, child_is_dir) in &identity_moves {
                let child_key = path_key(child_from);
                let target_key = path_key(child_to);
                if child_key == from_key
                    || !path_is_within(&from, child_from)
                    || handled_old.contains(&child_key)
                    || handled_new.contains(&target_key)
                {
                    continue;
                }
                let expected = rebase_path(&from, &to, child_from);
                if expected
                    .as_ref()
                    .is_some_and(|expected| path_key(expected) == target_key)
                {
                    continue;
                }
                mark_move_scope(
                    child_from,
                    child_to,
                    *child_is_dir,
                    old_scope,
                    new_scope,
                    handled_old,
                    handled_new,
                );
                events.push(WatchEvent::renamed(
                    child_from.clone(),
                    child_to.clone(),
                    *child_is_dir,
                ));
            }

            let mut old_descendants = old_scope
                .iter()
                .filter(|(key, entry)| *key != &from_key && path_is_within(&from, &entry.path))
                .map(|(key, entry)| (key.clone(), entry.clone()))
                .collect::<Vec<_>>();
            old_descendants.sort_by_key(|(_, entry)| entry.path.components().count());
            let mut removed_dir_roots: Vec<PathBuf> = Vec::new();

            for (old_key, old) in old_descendants {
                if handled_old.contains(&old_key)
                    || removed_dir_roots
                        .iter()
                        .any(|parent| path_is_within(parent, &old.path))
                {
                    continue;
                }
                let Some(expected) = rebase_path(&from, &to, &old.path) else {
                    continue;
                };
                let expected_key = path_key(&expected);
                match new_scope.get(&expected_key) {
                    Some(new) if old.is_dir == new.is_dir && old.identity == new.identity => {
                        handled_old.insert(old_key);
                        handled_new.insert(expected_key);
                    }
                    Some(new) if !old.is_dir && !new.is_dir => {
                        events.push(WatchEvent::new(WatchChangeType::Change, new.path.clone()));
                        handled_old.insert(old_key);
                        handled_new.insert(expected_key);
                    }
                    Some(new) => {
                        events.push(WatchEvent::new(
                            if old.is_dir {
                                WatchChangeType::UnlinkDir
                            } else {
                                WatchChangeType::Unlink
                            },
                            old.path.clone(),
                        ));
                        events.push(WatchEvent::new(
                            if new.is_dir {
                                WatchChangeType::AddDir
                            } else {
                                WatchChangeType::Add
                            },
                            new.path.clone(),
                        ));
                        handled_old.insert(old_key);
                        handled_new.insert(expected_key);
                    }
                    None if old.is_dir => {
                        events.push(WatchEvent::new(
                            WatchChangeType::UnlinkDir,
                            old.path.clone(),
                        ));
                        removed_dir_roots.push(old.path.clone());
                        for (child_key, child) in old_scope {
                            if !child.is_dir
                                && path_is_within(&old.path, &child.path)
                                && !handled_old.contains(child_key)
                            {
                                events.push(WatchEvent::new(
                                    WatchChangeType::Unlink,
                                    child.path.clone(),
                                ));
                                handled_old.insert(child_key.clone());
                            }
                        }
                        handled_old.insert(old_key);
                    }
                    None => {
                        events.push(WatchEvent::new(WatchChangeType::Unlink, old.path.clone()));
                        handled_old.insert(old_key);
                    }
                }
            }

            let mut new_descendants = new_scope
                .iter()
                .filter(|(key, entry)| *key != &to_key && path_is_within(&to, &entry.path))
                .map(|(key, entry)| (key.clone(), entry.clone()))
                .collect::<Vec<_>>();
            new_descendants.sort_by_key(|(_, entry)| entry.path.components().count());
            for (new_key, new) in new_descendants {
                if handled_new.contains(&new_key) {
                    continue;
                }
                let expected_old = rebase_path(&to, &from, &new.path);
                if expected_old
                    .as_ref()
                    .is_some_and(|path| old_scope.contains_key(&path_key(path)))
                {
                    continue;
                }
                events.push(WatchEvent::new(
                    if new.is_dir {
                        WatchChangeType::AddDir
                    } else {
                        WatchChangeType::Add
                    },
                    new.path.clone(),
                ));
                handled_new.insert(new_key);
            }
        } else {
            // The move raced the initial inventory. The explicit paired event still remaps any
            // references held by consumers; the final subtree is already visible at its target.
            for (key, entry) in new_scope {
                if path_is_within(&to, &entry.path) {
                    handled_new.insert(key.clone());
                }
            }
        }

        events.push(WatchEvent::renamed(from, to, true));
    }

    fn identity_moves(
        &self,
        old_scope: &HashMap<String, InventoryEntry>,
        new_scope: &HashMap<String, InventoryEntry>,
    ) -> Vec<(PathBuf, PathBuf, bool)> {
        let mut old_counts: HashMap<FileIdentity, usize> = HashMap::new();
        for entry in self.inventory.values() {
            if let Some(id) = entry.identity {
                *old_counts.entry(id).or_default() += 1;
            }
        }
        let mut new_counts: HashMap<FileIdentity, usize> = HashMap::new();
        for entry in new_scope.values() {
            if let Some(id) = entry.identity {
                *new_counts.entry(id).or_default() += 1;
            }
        }

        let mut old_by_id: HashMap<FileIdentity, Vec<&InventoryEntry>> = HashMap::new();
        for (key, old) in old_scope {
            if new_scope.contains_key(key) {
                continue;
            }
            if let Some(id) = old.identity {
                if old_counts.get(&id) == Some(&1) {
                    old_by_id.entry(id).or_default().push(old);
                }
            }
        }

        let mut moves = Vec::new();
        for (key, new) in new_scope {
            if old_scope.contains_key(key) {
                continue;
            }
            let Some(id) = new.identity else { continue };
            if old_counts.get(&id) != Some(&1) || new_counts.get(&id) != Some(&1) {
                continue;
            }
            if let Some(old_entries) = old_by_id.get(&id) {
                if let [old] = old_entries.as_slice() {
                    if old.is_dir == new.is_dir {
                        moves.push((old.path.clone(), new.path.clone(), old.is_dir));
                    }
                }
            }
        }
        moves
    }

    fn emit_state_changes(
        &self,
        old_scope: &HashMap<String, InventoryEntry>,
        new_scope: &HashMap<String, InventoryEntry>,
        handled_old: &HashSet<String>,
        handled_new: &HashSet<String>,
        forced_changes: &HashSet<String>,
        events: &mut Vec<WatchEvent>,
    ) {
        let deleted_dirs = old_scope
            .iter()
            .filter(|(key, old)| {
                old.is_dir
                    && !new_scope.contains_key(*key)
                    && !handled_old.contains(*key)
                    && is_visible(&self.root, &old.path)
            })
            .map(|(key, entry)| (key.clone(), entry.path.clone()))
            .collect::<Vec<_>>();

        let top_deleted_dirs = deleted_dirs
            .iter()
            .filter(|(_, path)| {
                !deleted_dirs
                    .iter()
                    .any(|(_, parent)| parent != path && path_is_within(parent, path))
            })
            .map(|(key, path)| (key.clone(), path.clone()))
            .collect::<Vec<_>>();

        for (key, path) in &top_deleted_dirs {
            events.push(WatchEvent::new(WatchChangeType::UnlinkDir, path.clone()));
            let prefix = path.clone();
            for (child_key, child) in old_scope {
                if child_key != key && path_is_within(&prefix, &child.path) && !child.is_dir {
                    events.push(WatchEvent::new(WatchChangeType::Unlink, child.path.clone()));
                }
            }
        }

        for (key, old) in old_scope {
            if handled_old.contains(key)
                || top_deleted_dirs
                    .iter()
                    .any(|(_, root)| path_is_within(root, &old.path))
                || new_scope.contains_key(key)
                || old.is_dir
            {
                continue;
            }
            if is_visible(&self.root, &old.path) {
                events.push(WatchEvent::new(WatchChangeType::Unlink, old.path.clone()));
            }
        }

        let mut added_dirs = Vec::new();
        for (key, new) in new_scope {
            if handled_new.contains(key) || old_scope.contains_key(key) {
                continue;
            }
            if new.is_dir && is_visible(&self.root, &new.path) {
                added_dirs.push((key.clone(), new.path.clone()));
            }
        }
        added_dirs.sort_by(|a, b| path_key(&a.1).cmp(&path_key(&b.1)));
        for (_, path) in &added_dirs {
            events.push(WatchEvent::new(WatchChangeType::AddDir, path.clone()));
        }

        for (key, new) in new_scope {
            if handled_new.contains(key) || new.is_dir || !is_visible(&self.root, &new.path) {
                continue;
            }
            match old_scope.get(key) {
                None => events.push(WatchEvent::new(WatchChangeType::Add, new.path.clone())),
                Some(old) if old.is_dir => {
                    events.push(WatchEvent::new(
                        WatchChangeType::UnlinkDir,
                        old.path.clone(),
                    ));
                    events.push(WatchEvent::new(WatchChangeType::Add, new.path.clone()));
                }
                Some(old)
                    if forced_changes.contains(key)
                        || old.identity != new.identity
                        || old.modified != new.modified
                        || old.len != new.len =>
                {
                    events.push(WatchEvent::new(WatchChangeType::Change, new.path.clone()));
                }
                Some(_) => {}
            }
        }

        for (key, new) in new_scope {
            if !new.is_dir || handled_new.contains(key) || !is_visible(&self.root, &new.path) {
                continue;
            }
            if let Some(old) = old_scope.get(key) {
                if !old.is_dir {
                    events.push(WatchEvent::new(WatchChangeType::Unlink, old.path.clone()));
                    events.push(WatchEvent::new(WatchChangeType::AddDir, new.path.clone()));
                }
            }
        }
    }
}

fn parse_batch(messages: Vec<RawMessage>, baseline_at: Instant) -> ParsedBatch {
    let mut parsed = ParsedBatch::default();
    let mut rename_from = VecDeque::new();
    let mut rename_to = VecDeque::new();

    for message in messages {
        let before_baseline = message.received_at <= baseline_at;
        match message.kind {
            RawMessageKind::Hints(events) => {
                for event in events {
                    if let Some(from) = &event.old_path {
                        if event.kind.is_rename() {
                            parsed.renames.push(RenameHint {
                                from: from.clone(),
                                to: event.path.clone(),
                                is_dir: Some(event.kind == WatchChangeType::RenameDir),
                                confirmed_pair: true,
                            });
                        }
                    }
                    parsed.trusted_events.push((event, before_baseline));
                }
            }
            RawMessageKind::Notify(Err(_)) => parsed.rescan = true,
            RawMessageKind::Notify(Ok(event)) => {
                if event.need_rescan() {
                    parsed.rescan = true;
                }
                let tracker = event.tracker();
                match event.kind {
                    EventKind::Create(_) => {
                        add_path_hints(&mut parsed, event.paths, PathOp::Create, before_baseline)
                    }
                    EventKind::Remove(_) => {
                        add_path_hints(&mut parsed, event.paths, PathOp::Remove, before_baseline)
                    }
                    EventKind::Modify(ModifyKind::Name(mode)) => match mode {
                        RenameMode::Both if event.paths.len() >= 2 => {
                            parsed.renames.push(RenameHint {
                                from: event.paths.first().cloned().unwrap_or_default(),
                                to: event.paths.last().cloned().unwrap_or_default(),
                                is_dir: None,
                                confirmed_pair: true,
                            });
                        }
                        RenameMode::From => {
                            for path in event.paths {
                                rename_from.push_back((tracker, path, before_baseline));
                            }
                        }
                        RenameMode::To => {
                            for path in event.paths {
                                rename_to.push_back((tracker, path, before_baseline));
                            }
                        }
                        RenameMode::Any if event.paths.len() >= 2 => {
                            parsed.renames.push(RenameHint {
                                from: event.paths.first().cloned().unwrap_or_default(),
                                to: event.paths.last().cloned().unwrap_or_default(),
                                is_dir: None,
                                confirmed_pair: true,
                            });
                        }
                        _ => add_path_hints(
                            &mut parsed,
                            event.paths,
                            PathOp::Modify,
                            before_baseline,
                        ),
                    },
                    EventKind::Modify(_) => {
                        add_path_hints(&mut parsed, event.paths, PathOp::Modify, before_baseline)
                    }
                    EventKind::Any | EventKind::Other | EventKind::Access(_) => {}
                }
            }
        }
    }

    let allow_untracked_pair = rename_from.len() == 1 && rename_to.len() == 1;
    while let Some((tracker, from, before)) = rename_from.pop_front() {
        let matched = rename_to.iter().position(|(to_tracker, _, _)| {
            tracker.is_some() && tracker == *to_tracker
                || tracker.is_none() && to_tracker.is_none() && allow_untracked_pair
        });
        if let Some(index) = matched {
            if let Some((_, to, _to_before)) = rename_to.remove(index) {
                parsed.renames.push(RenameHint {
                    from,
                    to,
                    is_dir: None,
                    confirmed_pair: tracker.is_some(),
                });
                continue;
            }
        }
        parsed.paths.push(PathHint {
            path: from,
            op: PathOp::Remove,
            before_baseline: before,
        });
    }
    for (_, to, before) in rename_to {
        parsed.paths.push(PathHint {
            path: to,
            op: PathOp::Create,
            before_baseline: before,
        });
    }
    parsed
}

/// Join consecutive confirmed native/app rename pairs when intermediate destinations do not
/// exist in the final inventory. This recovers A -> B -> C as A -> C without guessing across
/// ambiguous branches, swaps, or an atomic replacement that left B occupied.
fn collapse_confirmed_rename_chains(
    renames: Vec<RenameHint>,
    root: &Path,
    old_scope: &HashMap<String, InventoryEntry>,
    new_scope: &HashMap<String, InventoryEntry>,
) -> Vec<RenameHint> {
    if renames.len() < 2 {
        return renames;
    }

    let mut consumed = HashSet::new();
    let mut collapsed_at = HashMap::<usize, RenameHint>::new();

    for start in 0..renames.len() {
        let first = &renames[start];
        if consumed.contains(&start) || !first.confirmed_pair || !is_visible(root, &first.from) {
            continue;
        }

        let mut chain = vec![start];
        loop {
            let current = &renames[*chain.last().expect("chain is nonempty")];
            let intermediate_key = path_key(&current.to);
            if new_scope.contains_key(&intermediate_key) {
                break;
            }

            let incoming_count = renames
                .iter()
                .filter(|rename| rename.confirmed_pair && path_key(&rename.to) == intermediate_key)
                .count();
            if incoming_count != 1 {
                break;
            }

            let candidates = renames
                .iter()
                .enumerate()
                .filter(|(index, rename)| {
                    !consumed.contains(index)
                        && !chain.contains(index)
                        && rename.confirmed_pair
                        && path_key(&rename.from) == intermediate_key
                        && rename_types_compatible(current.is_dir, rename.is_dir)
                })
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let exact = candidates
                .iter()
                .copied()
                .filter(|index| same_spelling(&renames[*index].from, &current.to))
                .collect::<Vec<_>>();
            let next = match exact.as_slice() {
                [index] => *index,
                [] => match candidates.as_slice() {
                    [index] => *index,
                    _ => break,
                },
                _ => break,
            };
            chain.push(next);
        }

        if chain.len() < 2 {
            continue;
        }
        let first = &renames[chain[0]];
        let last = &renames[*chain.last().expect("chain is nonempty")];
        let final_key = path_key(&last.to);
        let (Some(old_source), Some(new_destination)) = (
            old_scope.get(&path_key(&first.from)),
            new_scope.get(&final_key),
        ) else {
            continue;
        };
        if !is_visible(root, &last.to)
            || old_source.is_dir != new_destination.is_dir
            || chain.iter().any(|index| {
                renames[*index]
                    .is_dir
                    .is_some_and(|is_dir| is_dir != old_source.is_dir)
            })
        {
            continue;
        }

        let combined = RenameHint {
            from: first.from.clone(),
            to: last.to.clone(),
            is_dir: Some(old_source.is_dir),
            confirmed_pair: true,
        };
        consumed.extend(chain.iter().copied());
        collapsed_at.insert(chain[0], combined);
    }

    let mut result = Vec::with_capacity(renames.len());
    for (index, rename) in renames.into_iter().enumerate() {
        if let Some(combined) = collapsed_at.remove(&index) {
            result.push(combined);
        } else if !consumed.contains(&index) {
            result.push(rename);
        }
    }
    result
}

fn rename_types_compatible(left: Option<bool>, right: Option<bool>) -> bool {
    !matches!((left, right), (Some(left), Some(right)) if left != right)
}

fn add_path_hints(
    parsed: &mut ParsedBatch,
    paths: Vec<PathBuf>,
    op: PathOp,
    before_baseline: bool,
) {
    parsed.paths.extend(paths.into_iter().map(|path| PathHint {
        path,
        op,
        before_baseline,
    }));
}

fn mark_move_scope(
    from: &Path,
    to: &Path,
    is_dir: bool,
    old_scope: &HashMap<String, InventoryEntry>,
    new_scope: &HashMap<String, InventoryEntry>,
    handled_old: &mut HashSet<String>,
    handled_new: &mut HashSet<String>,
) {
    let from_key = path_key(from);
    let to_key = path_key(to);
    handled_old.insert(from_key.clone());
    handled_new.insert(to_key.clone());
    if is_dir {
        for (key, entry) in old_scope {
            if key != &from_key && path_is_within(from, &entry.path) {
                handled_old.insert(key.clone());
            }
        }
        for (key, entry) in new_scope {
            if key != &to_key && path_is_within(to, &entry.path) {
                handled_new.insert(key.clone());
            }
        }
    }
}

fn deduplicate_events(events: Vec<WatchEvent>) -> Vec<WatchEvent> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for event in events {
        let key = (
            event.kind,
            path_key(&event.path),
            event.old_path.as_deref().map(path_key),
        );
        if seen.insert(key) {
            unique.push(event);
        }
    }
    let directory_moves = unique
        .iter()
        .filter(|event| event.kind == WatchChangeType::RenameDir)
        .filter_map(|event| {
            event
                .old_path
                .as_ref()
                .map(|from| (from.clone(), event.path.clone()))
        })
        .collect::<Vec<_>>();
    unique.sort_by_key(|event| {
        let path_is_child_delete = matches!(
            event.kind,
            WatchChangeType::Unlink | WatchChangeType::UnlinkDir
        ) && directory_moves.iter().any(|(from, _)| {
            path_key(from) != path_key(&event.path) && path_is_within(from, &event.path)
        });
        let child_directory_move = event.kind == WatchChangeType::RenameDir
            && event.old_path.as_ref().is_some_and(|from| {
                directory_moves.iter().any(|(parent, _)| {
                    path_key(parent) != path_key(from) && path_is_within(parent, from)
                })
            });
        let path_is_new_descendant = matches!(
            event.kind,
            WatchChangeType::Add | WatchChangeType::AddDir | WatchChangeType::Change
        ) && directory_moves.iter().any(|(_, to)| {
            path_key(to) != path_key(&event.path) && path_is_within(to, &event.path)
        });
        if event.kind == WatchChangeType::Rename {
            0
        } else if path_is_child_delete || child_directory_move {
            1
        } else if event.kind == WatchChangeType::RenameDir {
            2
        } else if path_is_new_descendant {
            3
        } else {
            4
        }
    });
    unique
}

mod scan;
use scan::*;
pub use scan::{is_ignored, normalize_path};
#[cfg(unix)]
fn file_identity(_path: &Path, metadata: &Metadata) -> Option<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    Some(FileIdentity(metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn file_identity(path: &Path, _metadata: &Metadata) -> Option<FileIdentity> {
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let wide = mochi_platform::utf16::os_wide_null(path);
    // SAFETY: `wide` 为以 NUL 结尾的有效 UTF-16 路径切片，仅以只读属性模式请求打开现有路径。
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: `BY_HANDLE_FILE_INFORMATION` 为全零合法的 C POD 结构体。
    let mut info = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    // SAFETY: `handle` 已排除 `INVALID_HANDLE_VALUE`，`&mut info` 为栈上有效可写结构体指针。
    let status = unsafe { GetFileInformationByHandle(handle, &mut info) };
    let ok = status != 0;
    // SAFETY: 查询结束后立即关闭 `CreateFileW` 返回的有效句柄且不再复用。
    unsafe {
        CloseHandle(handle);
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    (ok && index != 0).then_some(FileIdentity(u64::from(info.dwVolumeSerialNumber), index))
}

#[cfg(not(any(unix, windows)))]
fn file_identity(_path: &Path, _metadata: &Metadata) -> Option<FileIdentity> {
    None
}

#[cfg(test)]
mod tests;
