#[derive(Clone, Debug)]
enum Slot<T> {
    Free { next_free: Option<u32> },
    Live(T),
}

#[derive(Clone, Debug)]
pub(crate) struct Pool<T> {
    slots: Vec<Slot<T>>,
    free_head: Option<u32>,
    live_count: u32,
    max_capacity: u32,
}

impl<T> Pool<T> {
    pub(crate) const fn with_capacity(capacity: u32) -> Self {
        Self {
            slots: Vec::new(),
            free_head: None,
            live_count: 0,
            max_capacity: capacity,
        }
    }

    pub(crate) const fn capacity(&self) -> u32 {
        self.max_capacity
    }

    pub(crate) const fn live_count(&self) -> u32 {
        self.live_count
    }

    pub(crate) const fn has_spare(&self, needed: u32) -> bool {
        match self.live_count.checked_add(needed) {
            Some(total) => total <= self.max_capacity,
            None => false,
        }
    }

    pub(crate) fn insert(&mut self, value: T) -> Option<u32> {
        if let Some(index) = self.free_head {
            let slot = &mut self.slots[index as usize];
            let next_free = match slot {
                Slot::Free { next_free } => *next_free,
                Slot::Live(_) => unreachable!("free list head must point to a free slot"),
            };
            *slot = Slot::Live(value);
            self.free_head = next_free;
            self.live_count += 1;
            return Some(index);
        }
        if self.slots.len() >= self.max_capacity as usize {
            return None;
        }
        let index = u32::try_from(self.slots.len()).expect("pool index fits in u32");
        self.slots.push(Slot::Live(value));
        self.live_count += 1;
        Some(index)
    }

    pub(crate) fn remove(&mut self, index: u32) -> T {
        let slot = &mut self.slots[index as usize];
        let previous = std::mem::replace(
            slot,
            Slot::Free {
                next_free: self.free_head,
            },
        );
        self.free_head = Some(index);
        self.live_count = self
            .live_count
            .checked_sub(1)
            .expect("live count cannot underflow on remove");
        match previous {
            Slot::Live(value) => value,
            Slot::Free { .. } => unreachable!("removing a free slot is a bug"),
        }
    }

    pub(crate) fn get(&self, index: u32) -> Option<&T> {
        match self.slots.get(index as usize)? {
            Slot::Live(value) => Some(value),
            Slot::Free { .. } => None,
        }
    }

    pub(crate) fn get_mut(&mut self, index: u32) -> Option<&mut T> {
        match self.slots.get_mut(index as usize)? {
            Slot::Live(value) => Some(value),
            Slot::Free { .. } => None,
        }
    }

    pub(crate) fn iter_live(&self) -> impl Iterator<Item = (u32, &T)> {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            let Slot::Live(value) = slot else {
                return None;
            };
            let idx = u32::try_from(index).expect("pool index fits in u32");
            Some((idx, value))
        })
    }

    pub(crate) fn validate_freelist(&self) -> bool {
        if self.slots.len() > self.max_capacity as usize {
            return false;
        }
        let mut seen = vec![false; self.slots.len()];
        let mut current = self.free_head;
        let mut free_count = 0_u32;
        while let Some(index) = current {
            let idx = index as usize;
            if idx >= self.slots.len() || seen[idx] {
                return false;
            }
            seen[idx] = true;
            free_count += 1;
            match self.slots[idx] {
                Slot::Free { next_free } => current = next_free,
                Slot::Live(_) => return false,
            }
        }
        let actual_live = self
            .slots
            .iter()
            .filter(|slot| matches!(slot, Slot::Live(_)))
            .count();
        let expected_live = self.live_count as usize;
        let allocated = u32::try_from(self.slots.len()).expect("pool length fits in u32");
        actual_live == expected_live && self.live_count + free_count == allocated
    }
}
