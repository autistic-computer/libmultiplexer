#[derive(Clone, Debug)]
enum Slot<T> {
    Free { next_free: Option<u32> },
    Live(T),
}

#[derive(Clone, Debug)]
pub(crate) struct Pool<T> {
    slots: Box<[Slot<T>]>,
    free_head: Option<u32>,
    live_count: u32,
}

impl<T> Pool<T> {
    pub(crate) fn with_capacity(capacity: u32) -> Self {
        let count = capacity as usize;
        let mut slots = Vec::with_capacity(count);
        for index in 0..capacity {
            let next_free = if index + 1 < capacity {
                Some(index + 1)
            } else {
                None
            };
            slots.push(Slot::Free { next_free });
        }
        let free_head = (capacity > 0).then_some(0);
        Self {
            slots: slots.into_boxed_slice(),
            free_head,
            live_count: 0,
        }
    }

    pub(crate) fn capacity(&self) -> u32 {
        u32::try_from(self.slots.len()).expect("pool capacity fits in u32")
    }

    pub(crate) const fn live_count(&self) -> u32 {
        self.live_count
    }

    pub(crate) fn has_spare(&self, needed: u32) -> bool {
        self.live_count
            .checked_add(needed)
            .is_some_and(|total| total <= self.capacity())
    }

    pub(crate) fn insert(&mut self, value: T) -> Option<u32> {
        let index = self.free_head?;
        let slot = &mut self.slots[index as usize];
        let next_free = match slot {
            Slot::Free { next_free } => *next_free,
            Slot::Live(_) => unreachable!("free list head must point to a free slot"),
        };
        *slot = Slot::Live(value);
        self.free_head = next_free;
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
        actual_live == expected_live && self.live_count + free_count == self.capacity()
    }
}
