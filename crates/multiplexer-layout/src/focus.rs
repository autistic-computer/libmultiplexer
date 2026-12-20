use crate::{FocusPolicy, PaneKey, RotateDirection};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Focus {
    pub(crate) active: PaneKey,
    pub(crate) last: Vec<PaneKey>,
}

impl Focus {
    pub(crate) fn new(active: PaneKey) -> Self {
        Self {
            active,
            last: Vec::new(),
        }
    }

    pub(crate) fn select(&mut self, pane: PaneKey) {
        if pane == self.active {
            return;
        }
        let previous = self.active;
        self.last.retain(|&id| id != pane && id != previous);
        self.last.insert(0, previous);
        self.active = pane;
    }

    pub(crate) fn select_with_modal(&mut self, pane: PaneKey, modal: Option<PaneKey>) -> bool {
        if pane == self.active {
            return false;
        }
        if let Some(modal_pane) = modal
            && pane != modal_pane
        {
            return false;
        }
        self.select(pane);
        true
    }

    pub(crate) fn last_candidate(&self, pane_order: &[PaneKey]) -> Option<PaneKey> {
        if let Some(&first) = self.last.first() {
            return Some(first);
        }
        if pane_order.len() == 2 {
            let pos = pane_order.iter().position(|&id| id == self.active)?;
            return if pos > 0 {
                pane_order.get(pos - 1).copied()
            } else {
                pane_order.get(pos + 1).copied()
            };
        }
        None
    }

    pub(crate) fn remove_with_modal(
        &mut self,
        before: &[PaneKey],
        after: &[PaneKey],
        removed: PaneKey,
        modal: &mut Option<PaneKey>,
        modal_last: &mut Option<PaneKey>,
    ) {
        if *modal_last == Some(removed) {
            *modal_last = None;
        }
        self.last.retain(|&id| id != removed);
        if removed != self.active {
            if *modal == Some(removed) {
                *modal = None;
                *modal_last = None;
            }
            return;
        }
        let mut preferred = None;
        if *modal == Some(removed) {
            preferred = *modal_last;
            *modal = None;
            *modal_last = None;
        }
        let predecessor = before
            .iter()
            .copied()
            .take_while(|&id| id != removed)
            .last();
        let next = preferred
            .filter(|id| after.contains(id))
            .or_else(|| self.last.first().copied())
            .or(predecessor)
            .or_else(|| after.first().copied())
            .unwrap_or(self.active);
        self.last.retain(|&id| id != next);
        self.active = next;
    }

    pub(crate) fn on_split(
        &mut self,
        new_pane: PaneKey,
        policy: FocusPolicy,
        modal: Option<PaneKey>,
    ) {
        if modal.is_some() {
            return;
        }
        match policy {
            FocusPolicy::Attach => self.select(new_pane),
            FocusPolicy::Detach => {}
        }
    }

    pub(crate) fn on_swap(
        &mut self,
        source: PaneKey,
        target: PaneKey,
        policy: FocusPolicy,
        modal: Option<PaneKey>,
    ) {
        if source == target {
            return;
        }
        match policy {
            FocusPolicy::Attach => {
                let _ = self.select_with_modal(target, modal);
            }
            FocusPolicy::Detach => {
                if self.active == source {
                    let _ = self.select_with_modal(target, modal);
                }
                if self.active == target {
                    let _ = self.select_with_modal(source, modal);
                }
            }
        }
    }

    pub(crate) fn on_rotate(
        &mut self,
        before: &[PaneKey],
        direction: RotateDirection,
        modal: Option<PaneKey>,
    ) {
        let rotated = rotate_pane_key(before, direction, self.active);
        let _ = self.select_with_modal(rotated, modal);
    }
}

pub(crate) fn rotate_pane_key(
    order: &[PaneKey],
    direction: RotateDirection,
    pane: PaneKey,
) -> PaneKey {
    let Some(pos) = order.iter().position(|&id| id == pane) else {
        return pane;
    };
    let len = order.len();
    if len <= 1 {
        return pane;
    }
    match direction {
        RotateDirection::Up => order[(pos + 1) % len],
        RotateDirection::Down => order[(pos + len - 1) % len],
    }
}
