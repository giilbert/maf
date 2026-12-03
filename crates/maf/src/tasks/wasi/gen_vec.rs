/// Vector with generational indices
#[derive(Debug, Clone)]
pub struct GenVec<T> {
    storage: Vec<GenEntry<T>>,
    free_list: Vec<u32>,
}

#[derive(Debug, Clone)]
struct GenEntry<T> {
    generation: u32,
    item: Option<T>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GenIdx {
    generation: u32,
    index: u32,
}

impl<T> GenVec<T> {
    pub fn new() -> Self {
        Self {
            storage: Vec::new(),
            free_list: Vec::new(),
        }
    }

    /// Returns the number of items in the vector, excluding free indices.
    #[allow(dead_code)]
    pub fn items(&self) -> usize {
        self.storage.len() - self.free_list.len()
    }

    /// Replaces the item at the given raw index with a new item, returning the new [`GenIdx`] or
    /// `None` if the index is invalid.
    ///
    /// # Panics
    ///
    /// Panic if the index is out of bounds
    pub fn replace_index(&mut self, idx: u32, item: T) -> GenIdx {
        self.storage
            .get_mut(idx as usize)
            .map(|old_entry| {
                old_entry.generation += 1;
                old_entry.item = Some(item);

                GenIdx {
                    generation: old_entry.generation,
                    index: idx,
                }
            })
            .expect("index out of bounds")
    }

    /// Pushes an item to the end of the vector, without reusing a free index.
    pub fn push_end(&mut self, item: T) -> GenIdx {
        let index = self.storage.len() as u32;
        self.storage.push(GenEntry {
            generation: 0,
            item: Some(item),
        });

        GenIdx {
            generation: 0,
            index,
        }
    }

    /// Pushes an item into the vector, possibly reusing a free index.
    ///
    /// - If the vector is empty, it will push the item to the end.
    /// - If the vector is not empty, it will reuse a free index if available. If no free index is
    ///   available, it will push the item to the end.
    pub fn push(&mut self, item: T) -> GenIdx {
        match self.free_list.pop() {
            Some(index) => self.replace_index(index, item),
            None => self.push_end(item),
        }
    }

    /// Borrows the item at the given index, or `None` if the index is invalid.
    pub fn get(&self, idx: GenIdx) -> Option<&T> {
        let entry = self.storage.get(idx.index as usize)?;
        if entry.generation == idx.generation {
            entry.item.as_ref()
        } else {
            None
        }
    }

    /// Mutably borrows the item at the given index, or `None` if the index is invalid.
    #[allow(dead_code)]
    pub fn get_mut(&mut self, idx: GenIdx) -> Option<&mut T> {
        let entry = self.storage.get_mut(idx.index as usize)?;
        if entry.generation == idx.generation {
            entry.item.as_mut()
        } else {
            None
        }
    }

    /// Returns the item at the given index, or `None` if the index is invalid.
    pub fn remove(&mut self, idx: GenIdx) -> Option<T> {
        let entry = self.storage.get_mut(idx.index as usize)?;

        if entry.generation != idx.generation {
            return None;
        }

        // Only free the slot if it was occupied: removing twice must not put the same index on
        // the free list twice, or two later pushes would share a slot.
        let item = entry.item.take()?;
        self.free_list.push(idx.index);
        Some(item)
    }

    #[allow(dead_code)]
    pub fn iter(&self) -> Iter<'_, T> {
        Iter {
            storage: &self.storage,
            current: 0,
        }
    }

    #[allow(dead_code)]
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (GenIdx, &mut T)> {
        self.storage
            .iter_mut()
            .enumerate()
            .filter_map(|(index, entry)| {
                let idx = GenIdx {
                    generation: entry.generation,
                    index: index as u32,
                };
                entry.item.as_mut().map(|item| (idx, item))
            })
    }
}

pub struct Iter<'a, T> {
    storage: &'a Vec<GenEntry<T>>,
    current: usize,
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = (GenIdx, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        while self.current < self.storage.len() {
            let entry = &self.storage[self.current];
            self.current += 1;

            if let Some(item) = &entry.item {
                return Some((
                    GenIdx {
                        generation: entry.generation,
                        index: self.current as u32 - 1,
                    },
                    item,
                ));
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_twice_does_not_double_free_slot() {
        let mut vec = GenVec::new();
        let a = vec.push("a");

        assert_eq!(vec.remove(a), Some("a"));
        assert_eq!(vec.remove(a), None);

        let b = vec.push("b");
        let c = vec.push("c");
        assert_ne!(b, c);
        assert_eq!(vec.get(b), Some(&"b"));
        assert_eq!(vec.get(c), Some(&"c"));
    }

    #[test]
    fn stale_index_is_rejected_after_reuse() {
        let mut vec = GenVec::new();
        let a = vec.push(1);
        vec.remove(a);
        let b = vec.push(2);

        assert_eq!(vec.get(a), None);
        assert_eq!(vec.get(b), Some(&2));
    }

    #[test]
    fn iter_mut_skips_free_slots() {
        let mut vec = GenVec::new();
        let a = vec.push(1);
        vec.push(2);
        vec.remove(a);

        for (_, item) in vec.iter_mut() {
            *item *= 10;
        }
        assert_eq!(vec.iter().map(|(_, v)| *v).collect::<Vec<_>>(), vec![20]);
    }
}
