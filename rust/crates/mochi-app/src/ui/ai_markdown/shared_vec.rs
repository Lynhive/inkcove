//! Append-only layout storage. Sealed chunks share their payload between revisions.
use std::{
    ops::{Index, IndexMut, Range, RangeFrom},
    rc::Rc,
};

#[derive(Debug)]
enum Tree<T> {
    Leaf(Vec<T>),
    Branch {
        left: Rc<Tree<T>>,
        right: Rc<Tree<T>>,
        len: usize,
        height: u16,
    },
}

impl<T> Tree<T> {
    fn len(&self) -> usize {
        match self {
            Self::Leaf(v) => v.len(),
            Self::Branch { len, .. } => *len,
        }
    }
    fn height(&self) -> u16 {
        match self {
            Self::Leaf(_) => 1,
            Self::Branch { height, .. } => *height,
        }
    }
    fn get(&self, index: usize) -> Option<&T> {
        match self {
            Self::Leaf(v) => v.get(index),
            Self::Branch { left, right, .. } => {
                if index < left.len() {
                    left.get(index)
                } else {
                    right.get(index - left.len())
                }
            }
        }
    }
}

fn branch<T>(left: Rc<Tree<T>>, right: Rc<Tree<T>>) -> Rc<Tree<T>> {
    Rc::new(Tree::Branch {
        len: left.len() + right.len(),
        height: 1 + left.height().max(right.height()),
        left,
        right,
    })
}

fn balance<T>(left: Rc<Tree<T>>, right: Rc<Tree<T>>) -> Rc<Tree<T>> {
    if left.height() > right.height() + 1 {
        let Tree::Branch {
            left: a, right: b, ..
        } = left.as_ref()
        else {
            unreachable!()
        };
        if a.height() >= b.height() {
            return branch(a.clone(), branch(b.clone(), right));
        }
        let Tree::Branch {
            left: c, right: d, ..
        } = b.as_ref()
        else {
            unreachable!()
        };
        return branch(branch(a.clone(), c.clone()), branch(d.clone(), right));
    }
    if right.height() > left.height() + 1 {
        let Tree::Branch {
            left: a, right: b, ..
        } = right.as_ref()
        else {
            unreachable!()
        };
        if b.height() >= a.height() {
            return branch(branch(left, a.clone()), b.clone());
        }
        let Tree::Branch {
            left: c, right: d, ..
        } = a.as_ref()
        else {
            unreachable!()
        };
        return branch(branch(left, c.clone()), branch(d.clone(), b.clone()));
    }
    branch(left, right)
}

fn join<T>(left: Rc<Tree<T>>, right: Rc<Tree<T>>) -> Rc<Tree<T>> {
    if left.height() > right.height() + 1 {
        let Tree::Branch {
            left: a, right: b, ..
        } = left.as_ref()
        else {
            unreachable!()
        };
        return balance(a.clone(), join(b.clone(), right));
    }
    if right.height() > left.height() + 1 {
        let Tree::Branch {
            left: a, right: b, ..
        } = right.as_ref()
        else {
            unreachable!()
        };
        return balance(join(left, a.clone()), b.clone());
    }
    branch(left, right)
}

/// A vector whose sealed prefix is shared without cloning individual entries.
#[derive(Debug)]
pub struct SharedVec<T> {
    root: Option<Rc<Tree<T>>>,
    tail: Vec<T>,
}

impl<T> From<Vec<T>> for SharedVec<T> {
    fn from(tail: Vec<T>) -> Self {
        Self { root: None, tail }
    }
}

impl<T> Default for SharedVec<T> {
    fn default() -> Self {
        Self {
            root: None,
            tail: Vec::new(),
        }
    }
}

impl<T: Clone> Clone for SharedVec<T> {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            tail: self.tail.clone(),
        }
    }
}

impl<T> SharedVec<T> {
    fn prefix_len(&self) -> usize {
        self.root.as_ref().map_or(0, |r| r.len())
    }
    pub fn len(&self) -> usize {
        self.prefix_len() + self.tail.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn capacity(&self) -> usize {
        self.prefix_len() + self.tail.capacity()
    }
    pub fn push(&mut self, value: T) {
        self.tail.push(value);
    }
    pub fn insert(&mut self, index: usize, value: T) {
        self.tail.insert(
            index
                .checked_sub(self.prefix_len())
                .expect("sealed layout prefix"),
            value,
        );
    }
    pub fn splice<I: IntoIterator<Item = T>>(&mut self, range: Range<usize>, replace_with: I) {
        let prefix = self.prefix_len();
        let start = range
            .start
            .checked_sub(prefix)
            .expect("sealed layout prefix");
        let end = range.end.checked_sub(prefix).expect("sealed layout prefix");
        self.tail.splice(start..end, replace_with);
    }
    pub fn get(&self, index: usize) -> Option<&T> {
        let prefix = self.prefix_len();
        if index < prefix {
            self.root.as_ref()?.get(index)
        } else {
            self.tail.get(index - prefix)
        }
    }
    pub fn last(&self) -> Option<&T> {
        self.len().checked_sub(1).and_then(|i| self.get(i))
    }
    pub(super) fn seal(&mut self) {
        if self.tail.is_empty() {
            return;
        }
        let leaf = Rc::new(Tree::Leaf(std::mem::take(&mut self.tail)));
        self.root = Some(match self.root.take() {
            Some(root) => join(root, leaf),
            None => leaf,
        });
    }
    pub fn iter(&self) -> SharedIter<'_, T> {
        SharedIter {
            front: self.root.iter().map(Rc::as_ref).collect(),
            back: self.root.iter().map(Rc::as_ref).collect(),
            front_leaf: [].iter(),
            back_leaf: [].iter(),
            tail: &self.tail,
            front_tail: false,
            back_tail: false,
            remaining: self.len(),
        }
    }
}

pub struct SharedIter<'a, T> {
    front: Vec<&'a Tree<T>>,
    back: Vec<&'a Tree<T>>,
    front_leaf: std::slice::Iter<'a, T>,
    back_leaf: std::slice::Iter<'a, T>,
    tail: &'a [T],
    front_tail: bool,
    back_tail: bool,
    remaining: usize,
}

impl<'a, T> Iterator for SharedIter<'a, T> {
    type Item = &'a T;
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        loop {
            if let Some(value) = self.front_leaf.next() {
                self.remaining -= 1;
                return Some(value);
            }
            match self.front.pop() {
                Some(Tree::Leaf(v)) => self.front_leaf = v.iter(),
                Some(Tree::Branch { left, right, .. }) => {
                    self.front.push(right);
                    self.front.push(left);
                }
                None if !self.front_tail => {
                    self.front_tail = true;
                    self.front_leaf = self.tail.iter();
                }
                None => return None,
            }
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<T> DoubleEndedIterator for SharedIter<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        if !self.back_tail {
            self.back_tail = true;
            self.back_leaf = self.tail.iter();
        }
        loop {
            if let Some(value) = self.back_leaf.next_back() {
                self.remaining -= 1;
                return Some(value);
            }
            match self.back.pop() {
                Some(Tree::Leaf(v)) => self.back_leaf = v.iter(),
                Some(Tree::Branch { left, right, .. }) => {
                    self.back.push(left);
                    self.back.push(right);
                }
                None => return None,
            }
        }
    }
}
impl<T> ExactSizeIterator for SharedIter<'_, T> {}
impl<'a, T> IntoIterator for &'a SharedVec<T> {
    type Item = &'a T;
    type IntoIter = SharedIter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<T> Index<usize> for SharedVec<T> {
    type Output = T;
    fn index(&self, index: usize) -> &T {
        self.get(index).expect("layout index")
    }
}
impl<T> Index<Range<usize>> for SharedVec<T> {
    type Output = [T];
    fn index(&self, range: Range<usize>) -> &[T] {
        let n = self.prefix_len();
        &self.tail[range.start.checked_sub(n).expect("sealed layout prefix")
            ..range.end.checked_sub(n).expect("sealed layout prefix")]
    }
}
impl<T> Index<RangeFrom<usize>> for SharedVec<T> {
    type Output = [T];
    fn index(&self, range: RangeFrom<usize>) -> &[T] {
        &self.tail[range
            .start
            .checked_sub(self.prefix_len())
            .expect("sealed layout prefix")..]
    }
}
impl<T> IndexMut<RangeFrom<usize>> for SharedVec<T> {
    fn index_mut(&mut self, range: RangeFrom<usize>) -> &mut [T] {
        let n = self.prefix_len();
        &mut self.tail[range.start.checked_sub(n).expect("sealed layout prefix")..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sealed_revisions_share_entries_and_iterate_in_both_directions() {
        let mut values = SharedVec::default();
        for i in 0..2000 {
            values.push(i);
            values.seal();
        }
        let old = values.clone();
        assert!(std::ptr::eq(
            old.get(1000).unwrap(),
            values.get(1000).unwrap()
        ));
        values.push(2000);
        assert_eq!(old.len(), 2000);
        assert_eq!(
            values.iter().copied().collect::<Vec<_>>(),
            (0..2001).collect::<Vec<_>>()
        );
        assert_eq!(
            values.iter().rev().copied().collect::<Vec<_>>(),
            (0..2001).rev().collect::<Vec<_>>()
        );
        let mut iter = values.iter();
        for i in 0..1000 {
            assert_eq!(iter.next(), Some(&i));
            assert_eq!(iter.next_back(), Some(&(2000 - i)));
        }
        assert_eq!(iter.next(), Some(&1000));
        assert_eq!(iter.next_back(), None);
    }
}
