use multiplexer_layout::{
    Change, FloatPaneSpec, FloatingBorder, FloatingMoveSpec, FloatingPaneSpec, FloatingPlacement,
    FloatingResize, FocusPolicy, Layout, LayoutError, PaneKey, PaneReserve, Preset, PresetOptions,
    QuirkFix, Rect, ResizeAnchor, RotateDirection, SignedRect, SizeSpec, SplitAxis, SplitOptions,
    SplitScope, SplitSide, ZOrderMove, ZoomPolicy,
};

use crate::{
    events::{EventBytes, StateEvent},
    find::{Direction, Reach, is_adjacent},
    ids::{LinkSlot, PaneId, PaneSlot, SessionId, SessionSlot, WindowId, WindowSlot},
    state::{
        ActivityStamp, BorderStatus, CapacityKind, DetachMode, LinkAlertFlags, MarkedSlot,
        PaneFlags, PaneRecord, PaneRect, State, StateError, WindowRecord, validate_name_len,
        validate_window_index,
    },
};

/// Parameters for [`State::commit_new_floating_pane`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewFloatingPaneSpec {
    pub window: WindowId,
    pub target_pane: PaneId,
    /// Id previously reserved via [`State::allocate_pane_id`].
    pub new_pane: PaneId,
    pub pid: u32,
    pub spec: FloatingPaneSpec,
    /// Sets [`PaneFlags::OVER_ZOOM`] so the pane can float above a zoomed
    /// pane.
    pub over_zoom: bool,
    /// Sets [`PaneFlags::BORDERLESS`] on the new pane.
    pub borderless: bool,
}

/// Parameters for splitting a pane with [`State::commit_split_with`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitPaneWithSpec {
    pub window: WindowId,
    pub target_pane: PaneId,
    pub options: SplitOptions,
    /// Id previously reserved via [`State::allocate_pane_id`].
    pub new_pane: PaneId,
    pub pid: u32,
    /// Sets [`PaneFlags::BORDERLESS`] on the new pane.
    pub borderless: bool,
}

/// Parameters for splitting a tiled pane with [`State::commit_split_pane_ex`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitPaneExSpec {
    pub window: WindowId,
    pub target_pane: PaneId,
    pub axis: SplitAxis,
    pub side: SplitSide,
    /// Requested size for the new pane, or `None` to split evenly.
    pub size: Option<SizeSpec>,
    /// Splits across the whole window (`split-window -f`) instead of
    /// `target_pane`.
    pub full: bool,
    /// Id previously reserved via [`State::allocate_pane_id`].
    pub new_pane: PaneId,
    pub pid: u32,
    pub detach: DetachMode,
}

/// Geometry preview returned by [`State::preview_split_pane_ex`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitPreview {
    /// Cell rectangle the new pane would occupy.
    pub rect: Rect,
    /// Layout quirk fix triggered while computing the split, if any.
    pub fix: Option<QuirkFix>,
}

/// Result of swapping two panes.
///
/// Returned by [`State::swap_pane`] and [`State::swap_pane_with_zoom`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwapPaneOutcome {
    /// Source and destination named the same pane; nothing changed.
    Unchanged,
    /// Both panes belonged to the same window.
    SameWindow,
    /// The panes belonged to different windows; `moved_mark` is `true` if the
    /// marked pane followed one of them.
    CrossWindow { moved_mark: bool },
}

/// Result of [`State::break_pane_single`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakPaneSingleOutcome {
    /// Moved the single-pane window to `new_index` in the destination session.
    Moved { new_index: u32 },
    /// Source and destination are distinct sessions in the same group; nothing
    /// changed.
    SessionsGrouped,
}

#[derive(Clone, Copy)]
enum BreakPaneSource {
    Unlink,
    Keep,
}

/// Parameters for [`State::join_pane`] and [`State::begin_join_pane`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JoinPaneSpec {
    pub src_window: WindowId,
    pub src_pane: PaneId,
    pub dst_session: SessionId,
    pub dst_link_index: u32,
    pub dst_window: WindowId,
    pub dst_pane: PaneId,
    pub axis: SplitAxis,
    pub side: SplitSide,
    /// Requested size for the joined pane, or `None` to split evenly.
    pub size: Option<SizeSpec>,
    /// Splits across the whole destination window instead of `dst_pane`.
    pub full: bool,
    pub detach: DetachMode,
}

/// Result of [`State::join_pane`] or [`State::finish_join_pane`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JoinPaneOutcome {
    /// Layout quirk fix triggered while placing the joined pane, if any.
    pub fix: Option<QuirkFix>,
    /// `true` when `src_pane` was the only pane in `src_window`.
    ///
    /// After [`State::finish_join_pane`], you must also call
    /// [`State::finish_destroy_emptied_window`] for `src_window`.
    /// [`State::join_pane`] already does that for you.
    pub destroyed_src_window: bool,
}

/// In-progress pane join returned by [`State::begin_join_pane`].
///
/// Pass this token to [`State::finish_join_pane`]. Between the two calls, the
/// source cell is already closed in its layout tree and its
/// [`StateEvent::WindowLayoutChanged`] event is queued so you can flush
/// intermediate notifications first. Dropping the token without finishing
/// leaves the source layout out of sync with its pane list.
#[derive(Clone, Debug)]
pub struct PendingJoinCommit(PendingJoinCommitKind);

/// In-progress pane break returned by [`State::begin_break_pane_split`].
///
/// Pass this token to [`State::finish_break_pane_split`]. Between the two
/// calls, the pane has been removed from its source window and the source
/// layout change is queued, while the pane record is not yet attached to a
/// window. Dropping the token without finishing leaves that pane orphaned.
#[derive(Clone, Debug)]
pub struct PendingBreakSplit(PendingBreakSplitInner);

#[derive(Clone, Debug)]
struct PendingBreakSplitInner {
    src_window: WindowId,
    src_pane: PaneId,
    src_pane_slot: PaneSlot,
    dst_session_slot: SessionSlot,
    dst_index: u32,
    new_window_id: WindowId,
    new_window_name: Vec<u8>,
    width: u32,
    height: u32,
    new_layout: Layout,
    old_window_name: EventBytes,
    old_window_index: Option<u32>,
    detach: DetachMode,
}

#[derive(Clone, Debug)]
enum PendingJoinCommitKind {
    SameWindow {
        spec: JoinPaneSpec,
        dst_session_slot: SessionSlot,
        dst_link_slot: LinkSlot,
        dst_window_slot: WindowSlot,
        final_layout: Layout,
        fix: Option<QuirkFix>,
    },
    CrossWindow {
        spec: JoinPaneSpec,
        src_window_slot: WindowSlot,
        src_pane_slot: PaneSlot,
        dst_session_slot: SessionSlot,
        dst_link_slot: LinkSlot,
        dst_window_slot: WindowSlot,
        candidate_dst: Layout,
        destroying_src: bool,
        fix: Option<QuirkFix>,
    },
}

/// Outcome of a layout operation that may record a [`QuirkFix`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutOpOutcome {
    pub fix: Option<QuirkFix>,
}

/// Error from a layout operation paired with any [`QuirkFix`] recorded first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutSelectError {
    pub error: StateError,
    pub fix: Option<QuirkFix>,
}

impl State {
    /// Returns `true` if `a` and `b` are distinct sessions in the same group.
    ///
    /// Returns `false` when `a == b`, when either session does not exist, or
    /// when either is ungrouped.
    pub fn sessions_in_same_group(&self, a: SessionId, b: SessionId) -> bool {
        if a == b {
            return false;
        }
        let (Some(sa), Some(sb)) = (
            self.find_session_slot_by_id(a),
            self.find_session_slot_by_id(b),
        ) else {
            return false;
        };
        let ga = self.session_record(sa).group;
        let gb = self.session_record(sb).group;
        ga.is_some() && ga == gb
    }

    /// Returns the first pane in `window`'s pane order, if `window` exists.
    pub fn window_first_pane(&self, window: WindowId) -> Option<PaneId> {
        let slot = self.find_window_slot_by_id(window)?;
        let first = self.window_record(slot).first_pane;
        Some(self.pane_record(first).id)
    }

    /// Fills `out` with `window`'s most-recent-first last-pane history.
    ///
    /// Clears `out` first; leaves it empty if `window` does not exist.
    pub fn window_last_panes(&self, window: WindowId, out: &mut Vec<PaneId>) {
        out.clear();
        let Some(slot) = self.find_window_slot_by_id(window) else {
            return;
        };
        for &pane_slot in &self.window_record(slot).last_panes {
            out.push(self.pane_record(pane_slot).id);
        }
    }

    /// Formats `window`'s saved layout as a checksummed tmux v1 layout string.
    ///
    /// Returns `None` if `window` does not exist or has no layout.
    pub fn window_layout_v1(&self, window: WindowId) -> Option<String> {
        let slot = self.find_window_slot_by_id(window)?;
        Some(self.window_layout(slot)?.dump_v1())
    }

    /// Formats `window`'s saved layout as a tmux JSON v2 layout string.
    ///
    /// Syncs current focus before dumping and adds `pane_base_index` to pane
    /// positions. Returns `None` if `window` does not exist, has no layout, or
    /// cannot be serialized.
    pub fn window_layout_v2(&self, window: WindowId, pane_base_index: u32) -> Option<String> {
        let slot = self.find_window_slot_by_id(window)?;
        let mut cloned = self.window_layout(slot)?.clone();
        self.apply_focus_to_layout(slot, &mut cloned);
        cloned.dump_v2(pane_base_index)
    }

    /// Previews a new floating pane's rectangle without mutating state.
    ///
    /// # Errors
    ///
    /// Returns [`StateError`] if `window` or `target_pane` is missing, pane
    /// limits are reached, or the layout rejects `spec`.
    pub fn preview_new_floating_pane(
        &self,
        window: WindowId,
        target_pane: PaneId,
        spec: FloatingPaneSpec,
    ) -> Result<SignedRect, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, target_pane)
            .ok_or(StateError::PaneNotFound { id: target_pane })?;
        self.check_split_pane_capacity_slot(window_slot)?;
        let mut cloned = self
            .window_layout(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .clone();
        self.apply_focus_to_layout(window_slot, &mut cloned);
        let temp_key =
            next_temp_pane_key(&cloned).ok_or(StateError::Layout(LayoutError::PaneIdExhausted))?;
        cloned
            .set_next_pane_key(Some(temp_key))
            .map_err(StateError::Layout)?;
        let new_key = cloned
            .add_floating_pane(PaneKey::new(target_pane.raw()), spec)
            .into_result()
            .map_err(StateError::Layout)?;
        cloned
            .pane_signed_rect(new_key)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))
    }

    /// Creates a new floating pane in `spec.window` using an allocated id.
    ///
    /// Reserve `spec.new_pane` first with [`State::allocate_pane_id`]. Updates
    /// pane flags, z-order, focus and layout, and records creation and layout
    /// events.
    ///
    /// # Errors
    ///
    /// Returns [`StateError`] if `window` or `target_pane` is missing,
    /// `new_pane` is invalid or duplicate, pane limits are reached, or layout
    /// placement fails.
    pub fn commit_new_floating_pane(
        &mut self,
        spec: NewFloatingPaneSpec,
    ) -> Result<(), StateError> {
        self.commit_new_floating_pane_at(spec, None, None)
    }

    /// Creates a floating pane and inserts it before `before` in window pane
    /// order. An absent `before` appends the pane.
    ///
    /// `previously_zoomed` is the pane that was zoomed before the caller
    /// unzoomed the window for this call. A creation that keeps the zoom
    /// gives it back to that pane when a pane that floats over zoom is
    /// active.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::commit_new_floating_pane`], including
    /// [`StateError::PaneNotFound`] if `before` is absent from the window.
    pub fn commit_new_floating_pane_at(
        &mut self,
        spec: NewFloatingPaneSpec,
        before: Option<PaneId>,
        previously_zoomed: Option<PaneId>,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(spec.window)
            .ok_or(StateError::WindowNotFound { id: spec.window })?;
        self.find_pane_in_window(window_slot, spec.target_pane)
            .ok_or(StateError::PaneNotFound {
                id: spec.target_pane,
            })?;
        if let Some(pane) = before {
            self.find_pane_in_window(window_slot, pane)
                .ok_or(StateError::PaneNotFound { id: pane })?;
        }
        self.validate_new_pane_id(spec.new_pane)?;
        self.check_split_pane_capacity_slot(window_slot)?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let window_rect = {
            let w = self.window_record(window_slot);
            PaneRect {
                x: 0,
                y: 0,
                width: w.width,
                height: w.height,
            }
        };
        let _ =
            self.apply_layout_new_floating_pane(window_slot, spec, before, previously_zoomed)?;
        let mut flags = PaneFlags::DEFAULT_TILED.union(PaneFlags::FLOATING);
        if spec.over_zoom {
            flags = flags.union(PaneFlags::OVER_ZOOM);
        }
        if spec.borderless {
            flags = flags.union(PaneFlags::BORDERLESS);
        }
        let pane_index = self
            .panes
            .insert(PaneRecord {
                id: spec.new_pane,
                window: window_slot,
                prev_in_window: None,
                next_in_window: None,
                pid: spec.pid,
                active_point: 0,
                raw: window_rect,
                full: window_rect,
                tty: Vec::new(),
                flags,
            })
            .expect("pane capacity checked");
        let new_slot = PaneSlot::from_index(pane_index);
        self.register_pane_slot(spec.new_pane, new_slot);
        let window = self.window_record_mut(window_slot);
        window.pane_count += 1;
        window.z_order.push(new_slot);
        self.rebuild_window_list_and_rects(window_slot);
        self.events.push(StateEvent::PaneCreated {
            window: spec.window,
            pane: spec.new_pane,
            respawn: false,
        });
        self.rebuild_window_focus_from_layout(window_slot, None);
        self.emit_spawn_layout_and_zoom(window_slot, zoom_before);
        self.last_committed_pane_id = Some(spec.new_pane.raw());
        Ok(())
    }

    fn apply_layout_new_floating_pane(
        &mut self,
        window_slot: WindowSlot,
        spec: NewFloatingPaneSpec,
        before: Option<PaneId>,
        previously_zoomed: Option<PaneId>,
    ) -> Result<SignedRect, StateError> {
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .set_next_pane_key(Some(PaneKey::new(spec.new_pane.raw())))
            .map_err(StateError::Layout)?;
        let new_key = layout
            .add_floating_pane_at(
                PaneKey::new(spec.target_pane.raw()),
                spec.spec,
                before.map(|pane| PaneKey::new(pane.raw())),
                previously_zoomed.map(|pane| PaneKey::new(pane.raw())),
            )
            .into_result()
            .map_err(StateError::Layout)?;
        Ok(layout
            .pane_signed_rect(new_key)
            .expect("committed floating pane exists in layout"))
    }

    /// Previews a [`SplitOptions`] split without mutating state.
    ///
    /// Returns the new pane's rectangle and any [`QuirkFix`] triggered.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if `window` or `target_pane` is missing,
    /// pane limits are reached, or the layout rejects `options`.
    pub fn preview_split_with(
        &self,
        window: WindowId,
        target_pane: PaneId,
        options: SplitOptions,
    ) -> Result<(SignedRect, Option<QuirkFix>), LayoutSelectError> {
        let (cloned, new_key, fix) = self.preview_split_layout(window, target_pane, options)?;
        let rect = cloned.pane_signed_rect(new_key).ok_or(LayoutSelectError {
            error: StateError::Layout(LayoutError::InvalidLayout),
            fix,
        })?;
        Ok((rect, fix))
    }

    /// Reports whether a [`SplitOptions`] split of a floating `target_pane`
    /// would move or resize it, without mutating state.
    ///
    /// A floating pane split near a window edge first moves back inside the
    /// window margins, then shares its size with the new pane when there is
    /// no room beside it. Returns `false` for a tiled target and for a split
    /// the layout would refuse.
    pub fn split_moves_floating_target(
        &self,
        window: WindowId,
        target_pane: PaneId,
        options: SplitOptions,
    ) -> bool {
        if !self.pane_is_floating_with_hidden(window, target_pane) {
            return false;
        }
        let Some(layout) = self
            .find_window_slot_by_id(window)
            .and_then(|slot| self.window_layout(slot))
        else {
            return false;
        };
        let Ok((cloned, _, _)) = self.preview_split_layout(window, target_pane, options) else {
            return false;
        };
        let key = PaneKey::new(target_pane.raw());
        layout.pane_unzoomed_signed_rect(key) != cloned.pane_unzoomed_signed_rect(key)
            || layout.pane_signed_rect(key) != cloned.pane_signed_rect(key)
    }

    fn preview_split_layout(
        &self,
        window: WindowId,
        target_pane: PaneId,
        options: SplitOptions,
    ) -> Result<(Layout, PaneKey, Option<QuirkFix>), LayoutSelectError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(LayoutSelectError {
                error: StateError::WindowNotFound { id: window },
                fix: None,
            })?;
        self.find_pane_in_window(window_slot, target_pane)
            .ok_or(LayoutSelectError {
                error: StateError::PaneNotFound { id: target_pane },
                fix: None,
            })?;
        self.check_split_pane_capacity_slot(window_slot)
            .map_err(|error| LayoutSelectError { error, fix: None })?;
        let mut cloned = self
            .window_layout(window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?
            .clone();
        self.apply_focus_to_layout(window_slot, &mut cloned);
        let temp_key = next_temp_pane_key(&cloned).ok_or(LayoutSelectError {
            error: StateError::Layout(LayoutError::PaneIdExhausted),
            fix: None,
        })?;
        cloned
            .set_next_pane_key(Some(temp_key))
            .map_err(|err| LayoutSelectError {
                error: StateError::Layout(err),
                fix: None,
            })?;
        let report = cloned.split_with(PaneKey::new(target_pane.raw()), options);
        let fix = report.fix();
        let new_key = report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        Ok((cloned, new_key, fix))
    }

    /// Splits a pane using full [`SplitOptions`] and an allocated [`PaneId`].
    ///
    /// Reserve `spec.new_pane` first with [`State::allocate_pane_id`]. Returns
    /// any [`QuirkFix`] triggered by the layout split.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if `window` or `target_pane` is missing,
    /// `new_pane` is invalid or duplicate, pane limits are reached, or the
    /// layout rejects `spec.options`.
    pub fn commit_split_with(
        &mut self,
        spec: SplitPaneWithSpec,
    ) -> Result<Option<QuirkFix>, LayoutSelectError> {
        self.commit_split_with_prior_zoom(spec, None)
    }

    /// Commits a split with the pane that was zoomed before the caller
    /// temporarily unzoomed the window. A preserving split can restore it if
    /// an overlay holds focus.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::commit_split_with`].
    pub fn commit_split_with_prior_zoom(
        &mut self,
        spec: SplitPaneWithSpec,
        previously_zoomed: Option<PaneId>,
    ) -> Result<Option<QuirkFix>, LayoutSelectError> {
        let window_slot = self
            .find_window_slot_by_id(spec.window)
            .ok_or(LayoutSelectError {
                error: StateError::WindowNotFound { id: spec.window },
                fix: None,
            })?;
        self.find_pane_in_window(window_slot, spec.target_pane)
            .ok_or(LayoutSelectError {
                error: StateError::PaneNotFound {
                    id: spec.target_pane,
                },
                fix: None,
            })?;
        self.validate_new_pane_id(spec.new_pane)
            .map_err(|error| LayoutSelectError { error, fix: None })?;
        self.check_split_pane_capacity_slot(window_slot)
            .map_err(|error| LayoutSelectError { error, fix: None })?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let (_new_rect, fix) =
            self.apply_layout_split_with(window_slot, spec, previously_zoomed)?;
        self.insert_split_with_pane_record(
            window_slot,
            spec.new_pane,
            spec.pid,
            spec.borderless,
            zoom_before,
        );
        Ok(fix)
    }

    fn apply_layout_split_with(
        &mut self,
        window_slot: WindowSlot,
        spec: SplitPaneWithSpec,
        previously_zoomed: Option<PaneId>,
    ) -> Result<(SignedRect, Option<QuirkFix>), LayoutSelectError> {
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?;
        layout
            .set_next_pane_key(Some(PaneKey::new(spec.new_pane.raw())))
            .map_err(|err| LayoutSelectError {
                error: StateError::Layout(err),
                fix: None,
            })?;
        let report = layout.split_with_prior_zoom(
            PaneKey::new(spec.target_pane.raw()),
            spec.options,
            previously_zoomed.map(|pane| PaneKey::new(pane.raw())),
        );
        let fix = report.fix();
        let new_key = report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        let rect = layout
            .pane_signed_rect(new_key)
            .expect("committed split pane exists in layout");
        Ok((rect, fix))
    }

    fn insert_split_with_pane_record(
        &mut self,
        window_slot: WindowSlot,
        new_pane: PaneId,
        pid: u32,
        borderless: bool,
        zoom_before: (bool, Option<PaneKey>),
    ) {
        let (window_id, window_rect) = {
            let w = self.window_record(window_slot);
            (
                w.id,
                PaneRect {
                    x: 0,
                    y: 0,
                    width: w.width,
                    height: w.height,
                },
            )
        };
        let mut flags = PaneFlags::DEFAULT_TILED;
        if borderless {
            flags = flags.union(PaneFlags::BORDERLESS);
        }
        let pane_index = self
            .panes
            .insert(PaneRecord {
                id: new_pane,
                window: window_slot,
                prev_in_window: None,
                next_in_window: None,
                pid,
                active_point: 0,
                raw: window_rect,
                full: window_rect,
                tty: Vec::new(),
                flags,
            })
            .expect("pane capacity checked");
        let new_slot = PaneSlot::from_index(pane_index);
        self.register_pane_slot(new_pane, new_slot);
        let window = self.window_record_mut(window_slot);
        window.pane_count += 1;
        window.z_order.push(new_slot);
        let events_before = self.events.len();
        self.record_split_fit_under_zoom(window_slot, new_pane);
        self.rebuild_window_list_and_rects(window_slot);
        let placed = self.events.events()[events_before..].iter().any(
            |event| matches!(event, StateEvent::PaneResized { pane, .. } if *pane == new_pane),
        );
        if !placed {
            self.events.push(StateEvent::PaneResized {
                window: window_id,
                pane: new_pane,
                old_width: window_rect.width,
                old_height: window_rect.height,
                width: window_rect.width,
                height: window_rect.height,
            });
        }
        self.events.push(StateEvent::PaneCreated {
            window: window_id,
            pane: new_pane,
            respawn: false,
        });
        self.rebuild_window_focus_from_layout(window_slot, None);
        self.emit_spawn_layout_and_zoom(window_slot, zoom_before);
        self.last_committed_pane_id = Some(new_pane.raw());
    }

    fn record_split_fit_under_zoom(&mut self, window_slot: WindowSlot, new_pane: PaneId) {
        let layout = self.window_layout(window_slot).expect("window has layout");
        let Some(zoomed) = layout.zoomed_pane() else {
            return;
        };
        if zoomed.raw() == new_pane.raw() {
            return;
        }
        let Some((width, height)) = layout.pane_unzoomed_size(zoomed) else {
            return;
        };
        let pane = PaneId::new(zoomed.raw());
        let window = self.window_record(window_slot).id;
        let pane_slot = self
            .find_pane_slot_by_id(pane)
            .expect("layout pane exists in pool");
        let record = self.pane_record_mut(pane_slot);
        let (old_width, old_height) = (record.raw.width, record.raw.height);
        if (old_width, old_height) == (width, height) {
            return;
        }
        record.raw.width = width;
        record.raw.height = height;
        record.full = record.raw;
        self.events.push(StateEvent::PaneResized {
            window,
            pane,
            old_width,
            old_height,
            width,
            height,
        });
    }

    /// Previews a tiled split without mutating state.
    ///
    /// Returns the new pane's rectangle and any [`QuirkFix`] triggered in a
    /// [`SplitPreview`].
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if `window` or `target_pane` is missing,
    /// pane limits are reached, or the layout rejects the split.
    pub fn preview_split_pane_ex(
        &self,
        window: WindowId,
        target_pane: PaneId,
        axis: SplitAxis,
        side: SplitSide,
        requested_size: Option<SizeSpec>,
        full: bool,
    ) -> Result<SplitPreview, LayoutSelectError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(LayoutSelectError {
                error: StateError::WindowNotFound { id: window },
                fix: None,
            })?;
        self.find_pane_in_window(window_slot, target_pane)
            .ok_or(LayoutSelectError {
                error: StateError::PaneNotFound { id: target_pane },
                fix: None,
            })?;
        self.check_split_pane_capacity_slot(window_slot)
            .map_err(|error| LayoutSelectError { error, fix: None })?;
        let mut cloned = self
            .window_layout(window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?
            .clone();
        let temp_key = next_temp_pane_key(&cloned).ok_or(LayoutSelectError {
            error: StateError::Layout(LayoutError::PaneIdExhausted),
            fix: None,
        })?;
        cloned
            .set_next_pane_key(Some(temp_key))
            .map_err(|err| LayoutSelectError {
                error: StateError::Layout(err),
                fix: None,
            })?;
        let report = if full {
            cloned.split_full(axis, side, requested_size, FocusPolicy::Detach)
        } else {
            cloned.split_pane(
                PaneKey::new(target_pane.raw()),
                axis,
                side,
                requested_size,
                FocusPolicy::Detach,
            )
        };
        let fix = report.fix();
        let new_key = report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        let rect = cloned.pane_rect(new_key).ok_or(LayoutSelectError {
            error: StateError::Layout(LayoutError::InvalidLayout),
            fix,
        })?;
        Ok(SplitPreview { rect, fix })
    }

    /// Splits a tiled pane with explicit side, size, scope and focus policy.
    ///
    /// Reserve `spec.new_pane` first with [`State::allocate_pane_id`]. Returns
    /// any [`QuirkFix`] triggered by the layout split.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_layout::{Rect, SplitAxis, SplitSide};
    /// use multiplexer_state::{
    ///     DetachMode, Limits, NewSessionSpec, SplitPaneExSpec, State,
    /// };
    ///
    /// # let limits = Limits {
    /// #     sessions: 4,
    /// #     windows: 4,
    /// #     links: 4,
    /// #     panes: 4,
    /// #     panes_per_window: 4,
    /// #     queue_depth: 4,
    /// # };
    /// let mut state = State::try_new(limits)?;
    /// let s = state.allocate_session_id()?;
    /// let w = state.allocate_window_id()?;
    /// let p0 = state.allocate_pane_id()?;
    /// state.commit_new_session(NewSessionSpec {
    ///     id: s,
    ///     name: b"s0".to_vec(),
    ///     window_id: w,
    ///     window_name: b"w0".to_vec(),
    ///     pane_id: p0,
    ///     pid: 100,
    ///     width: 80,
    ///     height: 24,
    ///     now_ms: 1,
    /// })?;
    ///
    /// let preview = state
    ///     .preview_split_pane_ex(
    ///         w,
    ///         p0,
    ///         SplitAxis::LeftRight,
    ///         SplitSide::After,
    ///         None,
    ///         false,
    ///     )
    ///     .unwrap();
    /// let p1 = state.allocate_pane_id()?;
    /// let fix = state
    ///     .commit_split_pane_ex(SplitPaneExSpec {
    ///         window: w,
    ///         target_pane: p0,
    ///         axis: SplitAxis::LeftRight,
    ///         side: SplitSide::After,
    ///         size: None,
    ///         full: false,
    ///         new_pane: p1,
    ///         pid: 101,
    ///         detach: DetachMode::Select,
    ///     })
    ///     .unwrap();
    /// assert_eq!(fix, None);
    /// assert_eq!(
    ///     preview.rect,
    ///     Rect {
    ///         x: 41,
    ///         y: 0,
    ///         width: 39,
    ///         height: 24,
    ///     },
    /// );
    /// assert_eq!(state.pane(p1).unwrap().rect, preview.rect);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if `window` or `target_pane` is missing,
    /// `new_pane` is invalid or duplicate, pane limits are reached, or the
    /// layout rejects the split.
    pub fn commit_split_pane_ex(
        &mut self,
        spec: SplitPaneExSpec,
    ) -> Result<Option<QuirkFix>, LayoutSelectError> {
        let window_slot = self.validate_split_commit(spec)?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let (_new_rect, fix) = self.apply_split_to_layout(window_slot, spec)?;
        let window_rect = {
            let w = self.window_record(window_slot);
            PaneRect {
                x: 0,
                y: 0,
                width: w.width,
                height: w.height,
            }
        };
        let pane_index = self
            .panes
            .insert(PaneRecord {
                id: spec.new_pane,
                window: window_slot,
                prev_in_window: None,
                next_in_window: None,
                pid: spec.pid,
                active_point: 0,
                raw: window_rect,
                full: window_rect,
                tty: Vec::new(),
                flags: PaneFlags::DEFAULT_TILED,
            })
            .expect("pane capacity checked");
        let new_slot = PaneSlot::from_index(pane_index);
        self.register_pane_slot(spec.new_pane, new_slot);
        let window = self.window_record_mut(window_slot);
        window.pane_count += 1;
        window.z_order.push(new_slot);
        self.rebuild_window_list_and_rects(window_slot);
        self.events.push(StateEvent::PaneCreated {
            window: spec.window,
            pane: spec.new_pane,
            respawn: false,
        });
        self.rebuild_window_focus_from_layout(window_slot, None);
        self.emit_spawn_layout_and_zoom(window_slot, zoom_before);
        self.last_committed_pane_id = Some(spec.new_pane.raw());
        Ok(fix)
    }

    fn validate_split_commit(
        &self,
        spec: SplitPaneExSpec,
    ) -> Result<WindowSlot, LayoutSelectError> {
        let window_slot = self
            .find_window_slot_by_id(spec.window)
            .ok_or(LayoutSelectError {
                error: StateError::WindowNotFound { id: spec.window },
                fix: None,
            })?;
        self.find_pane_in_window(window_slot, spec.target_pane)
            .ok_or(LayoutSelectError {
                error: StateError::PaneNotFound {
                    id: spec.target_pane,
                },
                fix: None,
            })?;
        self.validate_new_pane_id(spec.new_pane)
            .map_err(|error| LayoutSelectError { error, fix: None })?;
        self.check_split_pane_capacity_slot(window_slot)
            .map_err(|error| LayoutSelectError { error, fix: None })?;
        Ok(window_slot)
    }

    fn apply_split_to_layout(
        &mut self,
        window_slot: WindowSlot,
        spec: SplitPaneExSpec,
    ) -> Result<(Rect, Option<QuirkFix>), LayoutSelectError> {
        let focus_policy = focus_policy_from_detach(spec.detach);
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?;
        layout
            .set_next_pane_key(Some(PaneKey::new(spec.new_pane.raw())))
            .map_err(|err| LayoutSelectError {
                error: StateError::Layout(err),
                fix: None,
            })?;
        let report = if spec.full {
            layout.split_full(spec.axis, spec.side, spec.size, focus_policy)
        } else {
            layout.split_pane(
                PaneKey::new(spec.target_pane.raw()),
                spec.axis,
                spec.side,
                spec.size,
                focus_policy,
            )
        };
        let fix = report.fix();
        let new_key = report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        let rect = layout
            .pane_rect(new_key)
            .expect("committed split pane exists in layout");
        Ok((rect, fix))
    }

    /// Closes `pane`'s layout cell as the first step of a two-phase kill.
    ///
    /// Unzooms `window` if needed, closes `pane`'s layout cell and queues
    /// [`StateEvent::WindowLayoutChanged`], leaving the pane record alive so
    /// you can flush intermediate notifications before calling
    /// [`State::finish_kill_pane`]. For a single-step kill that also closes
    /// single-pane windows, use [`State::kill_pane`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`] (`LayoutError::LastPane` when `pane` is the
    /// only pane in `window`).
    pub fn close_pane_layout(&mut self, window: WindowId, pane: PaneId) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        if self.window_record(window_slot).pane_count <= 1 {
            return Err(StateError::Layout(LayoutError::LastPane));
        }
        self.sync_layout_focus_from_window(window_slot);
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .close_pane_cell(PaneKey::new(pane.raw()))
            .map_err(StateError::Layout)?;
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(())
    }

    /// Completes removing `pane` after [`State::close_pane_layout`].
    ///
    /// Deletes the pane record, clears any mark on `pane`, appends `pane` to
    /// `closed_panes` (without clearing `closed_panes`), emits
    /// [`StateEvent::PaneClosed`] and updates pane rects and focus.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn finish_kill_pane(
        &mut self,
        window: WindowId,
        pane: PaneId,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .finish_remove_pane(PaneKey::new(pane.raw()))
            .map_err(StateError::Layout)?;
        if self.marked.is_some_and(|mark| mark.pane == pane_slot) {
            self.set_marked_slot(None);
        }
        let removed_active =
            (self.window_record(window_slot).active_pane == pane_slot).then_some(pane);
        let window_rec = self.window_record_mut(window_slot);
        window_rec.z_order.retain(|&slot| slot != pane_slot);
        if window_rec.modal_pane == Some(pane_slot) {
            window_rec.modal_pane = None;
        }
        window_rec.pane_count = window_rec
            .pane_count
            .checked_sub(1)
            .expect("pane count cannot underflow");
        self.unregister_pane_slot(pane);
        let _removed = self.panes.remove(pane_slot.index());
        self.events.push(StateEvent::PaneClosed { window, pane });
        closed_panes.push(pane);
        self.rebuild_window_list_and_rects(window_slot);
        self.rebuild_window_focus_from_layout(window_slot, removed_active);
        Ok(())
    }

    /// Removes `pane` from `window` and appends closed ids to `closed_panes`.
    ///
    /// Returns `Ok(true)` when `pane` was the only pane in `window`, causing
    /// `window` (and any session left with no windows) to be destroyed.
    /// Returns `Ok(false)` when `window` stays alive. Does not clear
    /// `closed_panes` first.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_layout::SplitAxis;
    /// use multiplexer_state::{
    ///     DetachMode, Limits, NewSessionSpec, SplitPaneSpec, State,
    /// };
    ///
    /// # let limits = Limits {
    /// #     sessions: 4,
    /// #     windows: 4,
    /// #     links: 4,
    /// #     panes: 4,
    /// #     panes_per_window: 4,
    /// #     queue_depth: 4,
    /// # };
    /// let mut state = State::try_new(limits)?;
    /// let s = state.allocate_session_id()?;
    /// let w = state.allocate_window_id()?;
    /// let p0 = state.allocate_pane_id()?;
    /// state.commit_new_session(NewSessionSpec {
    ///     id: s,
    ///     name: b"s0".to_vec(),
    ///     window_id: w,
    ///     window_name: b"w0".to_vec(),
    ///     pane_id: p0,
    ///     pid: 100,
    ///     width: 80,
    ///     height: 24,
    ///     now_ms: 1,
    /// })?;
    /// let p1 = state.allocate_pane_id()?;
    /// state.commit_split_pane(SplitPaneSpec {
    ///     window: w,
    ///     target_pane: p0,
    ///     axis: SplitAxis::LeftRight,
    ///     new_pane: p1,
    ///     pid: 101,
    ///     detach: DetachMode::Select,
    /// })?;
    ///
    /// let mut closed = Vec::new();
    /// assert!(!state.kill_pane(w, p1, &mut closed)?);
    /// assert!(state.kill_pane(w, p0, &mut closed)?);
    /// assert_eq!(closed, vec![p1, p0]);
    /// assert_eq!(state.window(w), None);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn kill_pane(
        &mut self,
        window: WindowId,
        pane: PaneId,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        if self.window_record(window_slot).pane_count == 1 {
            let mut destroyed = Vec::new();
            self.kill_window_slot(window_slot, &mut destroyed);
            closed_panes.extend_from_slice(&destroyed);
            return Ok(true);
        }
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .remove(PaneKey::new(pane.raw()))
            .map_err(StateError::Layout)?;
        if self.marked.is_some_and(|mark| mark.pane == pane_slot) {
            self.set_marked_slot(None);
        }
        let removed_active =
            (self.window_record(window_slot).active_pane == pane_slot).then_some(pane);
        let window_rec = self.window_record_mut(window_slot);
        window_rec.z_order.retain(|&slot| slot != pane_slot);
        if window_rec.modal_pane == Some(pane_slot) {
            window_rec.modal_pane = None;
        }
        window_rec.pane_count = window_rec
            .pane_count
            .checked_sub(1)
            .expect("pane count cannot underflow");
        self.unregister_pane_slot(pane);
        let _removed = self.panes.remove(pane_slot.index());
        self.events.push(StateEvent::PaneClosed { window, pane });
        closed_panes.push(pane);
        self.rebuild_window_list_and_rects(window_slot);
        let zoom_after = self.window_zoom_snapshot(window_slot);
        if zoom_before.0 && !zoom_after.0 {
            self.events.push(StateEvent::WindowUnzoomed { window });
        }
        self.events.push(StateEvent::WindowLayoutChanged { window });
        self.rebuild_window_focus_from_layout(window_slot, removed_active);
        if !zoom_before.0 && zoom_after.0 {
            self.events.push(StateEvent::WindowZoomed { window });
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        Ok(false)
    }

    /// Selects `pane` as `window`'s active pane under `zoom`.
    ///
    /// Returns `Ok(true)` if the active pane changed and `Ok(false)` otherwise
    /// (for example when `pane` was already active or a modal pane held
    /// focus).
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn select_pane_with_zoom(
        &mut self,
        window: WindowId,
        pane: PaneId,
        zoom: ZoomPolicy,
    ) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        let before = self.window_record(window_slot).active_pane;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .select_pane_with_zoom(PaneKey::new(pane.raw()), zoom)
            .into_result()
            .map_err(StateError::Layout)?;
        self.rebuild_window_from_layout(window_slot);
        self.record_zoom_transition(window_slot, zoom_before, true);
        Ok(self.window_record(window_slot).active_pane != before && before != pane_slot)
    }

    /// Selects the previous pane in `window`'s last-pane history under `zoom`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`]
    /// (`LayoutError::NoLastPane` when no last pane is recorded).
    pub fn select_last_pane_with_zoom(
        &mut self,
        window: WindowId,
        zoom: ZoomPolicy,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .select_last_pane(zoom)
            .into_result()
            .map_err(StateError::Layout)?;
        self.rebuild_window_from_layout(window_slot);
        self.record_zoom_transition(window_slot, zoom_before, true);
        Ok(())
    }

    /// Zooms `pane` to fill `window`.
    ///
    /// Returns `Ok(true)` if `window` became zoomed, or `Ok(false)` without
    /// error when `window` is already zoomed, has a single pane, has no
    /// layout, or `Layout::zoom` declines.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or
    /// [`StateError::PaneNotInWindow`].
    pub fn zoom_pane(&mut self, window: WindowId, pane: PaneId) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        if self
            .window_layout(window_slot)
            .is_none_or(|layout| layout.is_zoomed() || layout.pane_count() <= 1)
        {
            return Ok(false);
        }
        self.sync_layout_focus_from_window(window_slot);
        let applied = self
            .window_layout_mut(window_slot)
            .is_some_and(|layout| layout.zoom(PaneKey::new(pane.raw())).result.is_ok());
        if applied {
            self.rebuild_window_from_layout(window_slot);
            self.events.push(StateEvent::WindowZoomed { window });
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        Ok(applied)
    }

    /// Toggles zoom on `pane` within `window`, returning `Ok(true)` on change.
    ///
    /// Returns `Ok(false)` on a no-op such as a single-pane window.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_layout::SplitAxis;
    /// use multiplexer_state::{
    ///     DetachMode, Limits, NewSessionSpec, SplitPaneSpec, State,
    /// };
    ///
    /// # let limits = Limits {
    /// #     sessions: 4,
    /// #     windows: 4,
    /// #     links: 4,
    /// #     panes: 4,
    /// #     panes_per_window: 4,
    /// #     queue_depth: 4,
    /// # };
    /// let mut state = State::try_new(limits)?;
    /// let s = state.allocate_session_id()?;
    /// let w = state.allocate_window_id()?;
    /// let p0 = state.allocate_pane_id()?;
    /// state.commit_new_session(NewSessionSpec {
    ///     id: s,
    ///     name: b"s0".to_vec(),
    ///     window_id: w,
    ///     window_name: b"w0".to_vec(),
    ///     pane_id: p0,
    ///     pid: 100,
    ///     width: 80,
    ///     height: 24,
    ///     now_ms: 1,
    /// })?;
    /// let p1 = state.allocate_pane_id()?;
    /// state.commit_split_pane(SplitPaneSpec {
    ///     window: w,
    ///     target_pane: p0,
    ///     axis: SplitAxis::LeftRight,
    ///     new_pane: p1,
    ///     pid: 101,
    ///     detach: DetachMode::Select,
    /// })?;
    ///
    /// assert!(state.toggle_zoom_window(w, p1)?);
    /// assert_eq!(state.pane(p1).unwrap().rect.width, 80);
    /// assert_eq!(state.pane_unzoomed_size(w, p1), Some((39, 24)));
    /// assert!(state.toggle_zoom_window(w, p1)?);
    /// assert_eq!(state.pane(p1).unwrap().rect.width, 39);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn toggle_zoom_window(
        &mut self,
        window: WindowId,
        pane: PaneId,
    ) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let change = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .toggle_zoom(PaneKey::new(pane.raw()))
            .into_result()
            .map_err(StateError::Layout)?;
        if change == Change::Applied {
            self.rebuild_window_from_layout(window_slot);
            self.record_zoom_transition(window_slot, zoom_before, true);
        }
        Ok(change == Change::Applied)
    }

    /// Unzooms `window` if currently zoomed, returning `Ok(true)` if it was.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn unzoom_window(&mut self, window: WindowId) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let is_zoomed = self
            .window_layout(window_slot)
            .is_some_and(Layout::is_zoomed);
        if !is_zoomed {
            return Ok(false);
        }
        self.sync_layout_focus_from_window(window_slot);
        let _ = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .unzoom();
        self.rebuild_window_from_layout(window_slot);
        self.events.push(StateEvent::WindowUnzoomed { window });
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(true)
    }

    /// Returns `pane`'s unzoomed `(width, height)` in cells, if known.
    pub fn pane_unzoomed_size(&self, window: WindowId, pane: PaneId) -> Option<(u32, u32)> {
        let window_slot = self.find_window_slot_by_id(window)?;
        let layout = self.window_layout(window_slot)?;
        layout.pane_unzoomed_size(PaneKey::new(pane.raw()))
    }

    /// Returns `pane`'s unzoomed rectangle and saved floating flag.
    ///
    /// For a non-floating pane while `window` is zoomed, `(x, y)` comes from
    /// the saved layout tree; otherwise `(x, y)` comes from the pane's current
    /// rectangle. `saved_floating` is `true` if `pane` floats when unzoomed.
    pub fn pane_unzoomed_rect(&self, window: WindowId, pane: PaneId) -> Option<(PaneRect, bool)> {
        let window_slot = self.find_window_slot_by_id(window)?;
        let layout = self.window_layout(window_slot)?;
        let key = PaneKey::new(pane.raw());
        let st = layout.pane_state(key)?;
        let (x, y) = if !st.saved_floating && layout.is_zoomed() {
            layout
                .pane_unzoomed_signed_rect(key)
                .map_or((st.rect.x, st.rect.y), |r| (r.x, r.y))
        } else {
            (st.rect.x, st.rect.y)
        };
        Some((
            PaneRect {
                x,
                y,
                width: st.unzoomed_width,
                height: st.unzoomed_height,
            },
            st.saved_floating,
        ))
    }

    /// Advances `window`'s floating-pane cascade and returns default offsets.
    ///
    /// Returns `None` if `window` does not exist or has no layout. Returns
    /// `Some((None, None))` without moving the cascade when `saved_pane` has
    /// [`PaneFlags::SAVED_FLOATING_GEOM`]. Resets the cascade to `(0, 0)` when
    /// no floating pane is visible, then steps non-explicit axes by `+4`
    /// columns and `+2` rows, wrapping back to `4` or `2` when
    /// `offset + size + pad` exceeds the window's extent.
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors tmux layout_floating_args_parse cascade update"
    )]
    pub fn window_advance_float_cascade(
        &mut self,
        window: WindowId,
        saved_pane: Option<PaneId>,
        sx: i32,
        sy: i32,
        pad: i32,
        explicit_x: bool,
        explicit_y: bool,
    ) -> Option<(Option<i32>, Option<i32>)> {
        let window_slot = self.find_window_slot_by_id(window)?;
        if let Some(pid) = saved_pane
            && let Some(pslot) = self.find_pane_in_window(window_slot, pid)
            && self
                .pane_record(pslot)
                .flags
                .contains(PaneFlags::SAVED_FLOATING_GEOM)
        {
            return Some((None, None));
        }
        let has_visible_floating = {
            let layout = self.window_layout(window_slot)?;
            layout
                .pane_states()
                .into_iter()
                .any(|st| st.floating && st.visible)
        };
        let win = self.window_record_mut(window_slot);
        let win_w = i64::from(win.width);
        let win_h = i64::from(win.height);
        if !has_visible_floating {
            win.float_cascade = (0, 0);
        }
        let next_x = if explicit_x {
            None
        } else {
            let ox = if win.float_cascade.0 == 0 {
                4
            } else {
                let cand = win.float_cascade.0.saturating_add(4);
                if i64::from(cand) + i64::from(sx) + i64::from(pad) > win_w {
                    4
                } else {
                    cand
                }
            };
            win.float_cascade.0 = ox;
            Some(ox)
        };
        let next_y = if explicit_y {
            None
        } else {
            let oy = if win.float_cascade.1 == 0 {
                2
            } else {
                let cand = win.float_cascade.1.saturating_add(2);
                if i64::from(cand) + i64::from(sy) + i64::from(pad) > win_h {
                    2
                } else {
                    cand
                }
            };
            win.float_cascade.1 = oy;
            Some(oy)
        };
        Some((next_x, next_y))
    }

    /// Finds the pane adjacent to `source_pane` in `window`'s unzoomed layout.
    ///
    /// Delegates to [`resolve_neighbor`] when `window` is not zoomed; when
    /// zoomed, evaluates adjacency on a cloned unzoomed layout and breaks ties
    /// by highest `active_point`.
    ///
    /// [`resolve_neighbor`]: crate::find::resolve_neighbor
    pub fn resolve_neighbor_unzoomed(
        &self,
        window: WindowId,
        source_pane: PaneId,
        direction: Direction,
    ) -> Option<PaneId> {
        let window_slot = self.find_window_slot_by_id(window)?;
        let layout = self.window_layout(window_slot)?;
        if !layout.is_zoomed() {
            return crate::find::resolve_neighbor(self, window, source_pane, direction);
        }
        let mut cloned = layout.clone();
        let _ = cloned.unzoom();
        let source = Reach::in_layout(&cloned, PaneKey::new(source_pane.raw()))?;
        let win = self.window_record(window_slot);
        let mut best: Option<(PaneId, u32)> = None;
        let mut cursor = Some(win.first_pane);
        while let Some(slot) = cursor {
            let cand = self.pane_record(slot);
            if cand.id != source_pane
                && let Some(reach) = Reach::in_layout(&cloned, PaneKey::new(cand.id.raw()))
                && is_adjacent(win, source, direction, reach)
            {
                let better = match best {
                    None => true,
                    Some((_, best_pt)) => best_pt < cand.active_point,
                };
                if better {
                    best = Some((cand.id, cand.active_point));
                }
            }
            cursor = cand.next_in_window;
        }
        best.map(|(id, _)| id)
    }

    /// Converts tiled `pane` into a floating pane according to `spec`.
    ///
    /// Sets [`PaneFlags::BORDERLESS`] when `borderless` is `true` and leaves
    /// existing flags intact when `false`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn float_pane(
        &mut self,
        window: WindowId,
        pane: PaneId,
        spec: FloatPaneSpec,
        borderless: bool,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.sync_layout_focus_from_window(window_slot);
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .float_pane(PaneKey::new(pane.raw()), spec)
            .into_result()
            .map_err(StateError::Layout)?;
        if borderless {
            let rec = self.pane_record_mut(pane_slot);
            rec.flags = rec.flags.union(PaneFlags::BORDERLESS);
        }
        self.rebuild_window_from_layout(window_slot);
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(())
    }

    /// Returns floating `pane` to `window`'s tiled layout tree.
    ///
    /// Sets [`PaneFlags::SAVED_FLOATING_GEOM`] so floating `pane` again can reuse
    /// its previous geometry.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if `window` or `pane` is missing or the
    /// layout cannot retile `pane`.
    pub fn retile_pane(
        &mut self,
        window: WindowId,
        pane: PaneId,
        detach: DetachMode,
    ) -> Result<LayoutOpOutcome, LayoutSelectError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(LayoutSelectError {
                error: StateError::WindowNotFound { id: window },
                fix: None,
            })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(LayoutSelectError {
                error: StateError::PaneNotInWindow { pane, window },
                fix: None,
            })?;
        self.sync_layout_focus_from_window(window_slot);
        let report = self
            .window_layout_mut(window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?
            .retile_pane(PaneKey::new(pane.raw()), focus_policy_from_detach(detach));
        let fix = report.fix();
        report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        let rec = self.pane_record_mut(pane_slot);
        rec.flags = rec.flags.union(PaneFlags::SAVED_FLOATING_GEOM);
        self.rebuild_window_from_layout(window_slot);
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(LayoutOpOutcome { fix })
    }

    /// Moves floating `pane` according to `spec`.
    ///
    /// Records [`StateEvent::WindowLayoutChanged`] only when `(x, y)` changes.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn move_floating_pane(
        &mut self,
        window: WindowId,
        pane: PaneId,
        spec: FloatingMoveSpec,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        let old_pos = {
            let rec = self.pane_record(pane_slot);
            (rec.raw.x, rec.raw.y)
        };
        self.sync_layout_focus_from_window(window_slot);
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .move_floating_pane(PaneKey::new(pane.raw()), spec)
            .into_result()
            .map_err(StateError::Layout)?;
        self.sync_window_geometry_from_layout(window_slot);
        let new_pos = {
            let rec = self.pane_record(pane_slot);
            (rec.raw.x, rec.raw.y)
        };
        if new_pos != old_pos {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        Ok(())
    }

    /// Places floating `pane` at a named `placement` anchor inside `window`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn place_floating_pane(
        &mut self,
        window: WindowId,
        pane: PaneId,
        placement: FloatingPlacement,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.sync_layout_focus_from_window(window_slot);
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .place_floating_pane(PaneKey::new(pane.raw()), placement)
            .into_result()
            .map_err(StateError::Layout)?;
        self.sync_window_geometry_from_layout(window_slot);
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(())
    }

    /// Reorders floating `pane` in `window`'s z-order.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn reorder_floating_pane(
        &mut self,
        window: WindowId,
        pane: PaneId,
        movement: ZOrderMove,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.sync_layout_focus_from_window(window_slot);
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .reorder_floating_pane(PaneKey::new(pane.raw()), movement)
            .into_result()
            .map_err(StateError::Layout)?;
        self.sync_window_geometry_from_layout(window_slot);
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(())
    }

    /// Sets floating `pane`'s rank in `window`'s z-order to `z_index`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn set_floating_z_index(
        &mut self,
        window: WindowId,
        pane: PaneId,
        z_index: u32,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.sync_layout_focus_from_window(window_slot);
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .set_floating_z_index(PaneKey::new(pane.raw()), z_index)
            .into_result()
            .map_err(StateError::Layout)?;
        self.sync_window_geometry_from_layout(window_slot);
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(())
    }

    /// Records [`StateEvent::WindowLayoutChanged`] if `window` exists.
    pub fn record_window_layout_changed(&mut self, window: WindowId) {
        if self.find_window_slot_by_id(window).is_some() {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
    }

    fn tiled_pane_count_slot(&self, window_slot: WindowSlot) -> u32 {
        let mut count = 0_u32;
        let mut cursor = Some(self.window_record(window_slot).first_pane);
        while let Some(pane_slot) = cursor {
            let pane = self.pane_record(pane_slot);
            if !pane.flags.contains(PaneFlags::FLOATING) {
                count += 1;
            }
            cursor = pane.next_in_window;
        }
        count
    }

    /// Resizes floating `pane` by `delta` cells along `axis` from `anchor`.
    ///
    /// Syncs pane geometry without pushing [`StateEvent::WindowLayoutChanged`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn resize_floating_pane_delta(
        &mut self,
        window: WindowId,
        pane: PaneId,
        axis: SplitAxis,
        delta: i64,
        anchor: ResizeAnchor,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .resize_floating_pane(PaneKey::new(pane.raw()), axis, delta, anchor)
            .into_result()
            .map_err(StateError::Layout)?;
        self.sync_window_geometry_from_layout(window_slot);
        Ok(())
    }

    /// Resizes floating `pane` along `axis` to an explicit `size`.
    ///
    /// Syncs pane geometry without pushing [`StateEvent::WindowLayoutChanged`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn resize_floating_pane_to(
        &mut self,
        window: WindowId,
        pane: PaneId,
        axis: SplitAxis,
        size: SizeSpec,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .resize_floating_pane_to(PaneKey::new(pane.raw()), axis, size)
            .into_result()
            .map_err(StateError::Layout)?;
        self.sync_window_geometry_from_layout(window_slot);
        Ok(())
    }

    /// Resizes a floating layout cell, leaving the pane's fitted rectangle in
    /// place until [`Self::fit_floating_pane_resize`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`]
    /// or [`StateError::Layout`].
    pub fn edit_floating_pane_cell(
        &mut self,
        window: WindowId,
        pane: PaneId,
        resize: FloatingResize,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .edit_floating_pane_cell(PaneKey::new(pane.raw()), resize)
            .map_err(StateError::Layout)
    }

    /// Fits and syncs pane rectangles after editing a floating cell.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn fit_floating_pane_resize(
        &mut self,
        window: WindowId,
        pane: PaneId,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .fit_floating_pane_resize(PaneKey::new(pane.raw()));
        self.sync_window_geometry_from_layout(window_slot);
        Ok(())
    }

    /// Fits every visible pane of `window` to its layout cell and records a
    /// [`StateEvent::PaneResized`] for each pane whose size changed.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn fit_window_panes(&mut self, window: WindowId) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .fit_panes();
        self.sync_window_geometry_from_layout(window_slot);
        Ok(())
    }

    /// Updates `pane`'s layout border and [`PaneFlags::BORDERLESS`] flag.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or
    /// [`StateError::PaneNotInWindow`].
    pub fn set_pane_layout_border(
        &mut self,
        window: WindowId,
        pane: PaneId,
        border: FloatingBorder,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        if let Some(layout) = self.window_layout_mut(window_slot) {
            drop(layout.set_pane_border(PaneKey::new(pane.raw()), border));
        }
        let rec = self.pane_record_mut(pane_slot);
        rec.flags = match border {
            FloatingBorder::None => rec.flags.union(PaneFlags::BORDERLESS),
            FloatingBorder::Bordered => rec.flags.difference(PaneFlags::BORDERLESS),
        };
        Ok(())
    }

    /// Sets the columns `pane`'s scrollbar takes in `window`'s layout: its
    /// width plus its padding.
    ///
    /// The layout reads the value of the active pane as the extra width every
    /// tiled pane keeps, and the value of a split's target as the room the
    /// split needs, when the window's reserve
    /// ([`Self::set_window_pane_reserve`]) always shows scrollbars.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or
    /// [`StateError::PaneNotInWindow`].
    pub fn set_pane_layout_scrollbar(
        &mut self,
        window: WindowId,
        pane: PaneId,
        columns: u32,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        if let Some(layout) = self.window_layout_mut(window_slot) {
            layout
                .set_pane_scrollbar(PaneKey::new(pane.raw()), columns)
                .map_err(StateError::Layout)?;
        }
        Ok(())
    }

    /// Returns the room `window`'s tiled panes keep beyond the smallest pane
    /// size, or `None` if `window` is not live.
    pub fn window_pane_reserve(&self, window: WindowId) -> Option<PaneReserve> {
        let window_slot = self.find_window_slot_by_id(window)?;
        Some(self.window_layout(window_slot)?.pane_reserve())
    }

    /// Sets the room `window`'s tiled panes keep beyond the smallest pane
    /// size: scrollbar columns and the pane status row.
    ///
    /// Does not resize any pane on its own; later layout changes and window
    /// resizes honor it.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] if `window` is not live.
    pub fn set_window_pane_reserve(
        &mut self,
        window: WindowId,
        reserve: PaneReserve,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        if let Some(layout) = self.window_layout_mut(window_slot) {
            layout.set_pane_reserve(reserve);
        }
        Ok(())
    }

    /// Pins the pane whose scrollbar columns set the smallest pane width in
    /// `window`, or follows the active pane again with `None`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] if `window` is not live.
    pub fn set_window_reserve_pane(
        &mut self,
        window: WindowId,
        pane: Option<PaneId>,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        if let Some(layout) = self.window_layout_mut(window_slot) {
            layout.set_reserve_pane(pane.map(|pane| PaneKey::new(pane.raw())));
        }
        Ok(())
    }

    /// Swaps two panes within one window or across windows under `zoom`.
    ///
    /// When `src_window == dst_window`, the session and link parameters are
    /// ignored. Across windows, modal panes are rejected and any mark on
    /// either pane moves to its new `(session, link, window)`
    /// ([`SwapPaneOutcome::CrossWindow`]).
    ///
    /// # Errors
    ///
    /// Returns [`StateError`] if a referenced session, link, window or pane is
    /// missing, or if the layout rejects the swap.
    #[expect(
        clippy::too_many_arguments,
        reason = "carries full source and destination target coordinates and zoom policy"
    )]
    pub fn swap_pane_with_zoom(
        &mut self,
        src_session: SessionId,
        src_link: u32,
        src_window: WindowId,
        src_pane: PaneId,
        dst_session: SessionId,
        dst_link: u32,
        dst_window: WindowId,
        dst_pane: PaneId,
        detach: DetachMode,
        zoom: ZoomPolicy,
    ) -> Result<SwapPaneOutcome, StateError> {
        if src_window == dst_window {
            return self.swap_pane_same_window_zoom(dst_window, src_pane, dst_pane, detach, zoom);
        }
        let moved_mark = self.swap_pane_cross_window_zoom(
            src_session,
            src_link,
            src_window,
            src_pane,
            dst_session,
            dst_link,
            dst_window,
            dst_pane,
            detach,
            zoom,
        )?;
        Ok(SwapPaneOutcome::CrossWindow { moved_mark })
    }

    fn swap_pane_same_window_zoom(
        &mut self,
        window: WindowId,
        src_pane: PaneId,
        dst_pane: PaneId,
        detach: DetachMode,
        zoom: ZoomPolicy,
    ) -> Result<SwapPaneOutcome, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, src_pane)
            .ok_or(StateError::PaneNotInWindow {
                pane: src_pane,
                window,
            })?;
        self.find_pane_in_window(window_slot, dst_pane)
            .ok_or(StateError::PaneNotInWindow {
                pane: dst_pane,
                window,
            })?;
        self.sync_layout_focus_from_window(window_slot);
        let old_active = self
            .pane_record(self.window_record(window_slot).active_pane)
            .id;
        let had_modal = self.window_record(window_slot).modal_pane.is_some();
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let events_before = self.events.len();
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .swap_panes_with_zoom(
                PaneKey::new(src_pane.raw()),
                PaneKey::new(dst_pane.raw()),
                focus_policy_from_detach(detach),
                zoom,
            )
            .into_result()
            .map_err(StateError::Layout)?;
        self.rebuild_window_from_layout(window_slot);
        self.lead_with_resize_events(events_before, &[src_pane, dst_pane]);
        if src_pane != dst_pane
            && detach == DetachMode::Detached
            && old_active == src_pane
            && !had_modal
        {
            self.events.push(StateEvent::WindowPaneChanged {
                window,
                old_pane: src_pane,
                new_pane: dst_pane,
            });
            self.events.push(StateEvent::WindowPaneChanged {
                window,
                old_pane: dst_pane,
                new_pane: src_pane,
            });
        }
        self.record_zoom_transition(window_slot, zoom_before, false);
        if src_pane != dst_pane {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        Ok(if src_pane == dst_pane {
            SwapPaneOutcome::Unchanged
        } else {
            SwapPaneOutcome::SameWindow
        })
    }

    /// Swaps tiled `target` with the adjacent tiled pane in pane order.
    ///
    /// Wraps around the ends of `window`'s tiled pane list.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`] (such as `LayoutError::AlreadyFloating` or
    /// `LayoutError::PaneIsModal`).
    pub fn swap_pane_step(
        &mut self,
        window: WindowId,
        target: PaneId,
        direction: RotateDirection,
        detach: DetachMode,
        zoom: ZoomPolicy,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, target)
            .ok_or(StateError::PaneNotInWindow {
                pane: target,
                window,
            })?;
        let tiled_count = self.tiled_pane_count_slot(window_slot);
        let old_active = self
            .pane_record(self.window_record(window_slot).active_pane)
            .id;
        let had_modal = self.window_record(window_slot).modal_pane.is_some();
        let src_pane = self.step_tiled_pane_slot(window_slot, target, direction);
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let events_before = self.events.len();
        let change = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .swap_pane_step(
                PaneKey::new(target.raw()),
                direction,
                focus_policy_from_detach(detach),
                zoom,
            )
            .into_result()
            .map_err(StateError::Layout)?;
        self.rebuild_window_from_layout(window_slot);
        if let Some(src) = src_pane {
            self.lead_with_resize_events(events_before, &[src, target]);
        }
        if let Some(src) = src_pane
            && src != target
            && detach == DetachMode::Detached
            && old_active == src
            && !had_modal
        {
            self.events.push(StateEvent::WindowPaneChanged {
                window,
                old_pane: src,
                new_pane: target,
            });
            self.events.push(StateEvent::WindowPaneChanged {
                window,
                old_pane: target,
                new_pane: src,
            });
        }
        self.record_zoom_transition(window_slot, zoom_before, false);
        if change == Change::Applied && tiled_count > 1 {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        Ok(())
    }

    fn step_tiled_pane_slot(
        &self,
        window_slot: WindowSlot,
        target: PaneId,
        direction: RotateDirection,
    ) -> Option<PaneId> {
        let mut tiled = Vec::new();
        let mut cursor = Some(self.window_record(window_slot).first_pane);
        while let Some(pane_slot) = cursor {
            let pane = self.pane_record(pane_slot);
            if !pane.flags.contains(PaneFlags::FLOATING) {
                tiled.push(pane.id);
            }
            cursor = pane.next_in_window;
        }
        if tiled.len() <= 1 {
            return None;
        }
        let pos = tiled.iter().position(|&id| id == target)?;
        let len = tiled.len();
        let next_pos = match direction {
            RotateDirection::Down => (pos + 1) % len,
            RotateDirection::Up => (pos + len - 1) % len,
        };
        Some(tiled[next_pos])
    }

    /// Rotates every pane in `window` one step in `direction` under `zoom`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn rotate_window_with_zoom(
        &mut self,
        window: WindowId,
        direction: RotateDirection,
        zoom: ZoomPolicy,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let events_before = self.events.len();
        self.window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .rotate_with_zoom(direction, zoom)
            .into_result()
            .map_err(StateError::Layout)?;
        self.rebuild_window_from_layout(window_slot);
        if direction == RotateDirection::Up {
            self.reverse_resize_events(events_before);
        }
        self.record_zoom_transition(window_slot, zoom_before, true);
        Ok(())
    }

    fn lead_with_resize_events(&mut self, start: usize, order: &[PaneId]) {
        let recorded = self.events.since_mut(start);
        let mut next = 0;
        for &pane in order {
            let found = recorded[next..].iter().position(|event| {
                matches!(event, StateEvent::PaneResized { pane: resized, .. } if *resized == pane)
            });
            if let Some(offset) = found {
                recorded[next..=next + offset].rotate_right(1);
                next += 1;
            }
        }
    }

    fn reverse_resize_events(&mut self, start: usize) {
        let recorded = self.events.since_mut(start);
        let mut low = 0;
        let mut high = recorded.len();
        while low < high {
            if !matches!(recorded[low], StateEvent::PaneResized { .. }) {
                low += 1;
            } else if !matches!(recorded[high - 1], StateEvent::PaneResized { .. }) {
                high -= 1;
            } else {
                recorded.swap(low, high - 1);
                low += 1;
                high -= 1;
            }
        }
    }

    /// Makes `pane` active in `window` without changing zoom state.
    ///
    /// Returns `Ok(true)` if the active pane changed and `Ok(false)` if `pane`
    /// was already active. Bumps `active_point` on change and syncs layout
    /// focus.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or
    /// [`StateError::PaneNotInWindow`].
    pub fn select_pane_by_id(
        &mut self,
        window: WindowId,
        pane: PaneId,
    ) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        let changed = self.window_record(window_slot).active_pane != pane_slot;
        if changed {
            self.select_pane_in_window(window_slot, pane_slot);
            self.bump_pane_active_point(window_slot, pane_slot);
        }
        self.sync_layout_focus_from_window(window_slot);
        Ok(changed)
    }

    /// Returns the most recently active previous pane in `window`, if any.
    ///
    /// If `window`'s last-pane history is empty and `window` has exactly two
    /// panes, falls back to the inactive pane.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] if `window` does not exist.
    pub fn resolve_last_pane(&self, window: WindowId) -> Result<Option<PaneId>, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let rec = self.window_record(window_slot);
        if let Some(&last_slot) = rec.last_panes.first() {
            return Ok(Some(self.pane_record(last_slot).id));
        }
        if rec.pane_count == 2 {
            let active = self.pane_record(rec.active_pane);
            let other = active.prev_in_window.or(active.next_in_window);
            return Ok(other.map(|slot| self.pane_record(slot).id));
        }
        Ok(None)
    }

    /// Same as [`State::swap_pane_with_zoom`] with [`ZoomPolicy::Unzoom`].
    ///
    /// Returns `Ok(SwapPaneOutcome::Unchanged)` immediately when
    /// `src_pane == dst_pane` without checking whether the targets exist.
    ///
    /// # Errors
    ///
    /// Returns [`StateError`] if a referenced session, link, window or pane is
    /// missing, or if the layout rejects the swap.
    #[expect(
        clippy::too_many_arguments,
        reason = "carries full source and destination target coordinates for pane swap"
    )]
    pub fn swap_pane(
        &mut self,
        src_session: SessionId,
        src_link: u32,
        src_window: WindowId,
        src_pane: PaneId,
        dst_session: SessionId,
        dst_link: u32,
        dst_window: WindowId,
        dst_pane: PaneId,
        detach: DetachMode,
    ) -> Result<SwapPaneOutcome, StateError> {
        if src_pane == dst_pane {
            return Ok(SwapPaneOutcome::Unchanged);
        }
        if src_window == dst_window {
            self.swap_pane_same_window(dst_window, src_pane, dst_pane, detach)?;
            return Ok(SwapPaneOutcome::SameWindow);
        }
        let moved_mark = self.swap_pane_cross_window(
            src_session,
            src_link,
            src_window,
            src_pane,
            dst_session,
            dst_link,
            dst_window,
            dst_pane,
            detach,
        )?;
        Ok(SwapPaneOutcome::CrossWindow { moved_mark })
    }

    /// Same as [`State::rotate_window_with_zoom`] with [`ZoomPolicy::Unzoom`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn rotate_window(
        &mut self,
        window: WindowId,
        direction: RotateDirection,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let events_before = self.events.len();
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .rotate(direction)
            .into_result()
            .map_err(StateError::Layout)?;
        self.rebuild_window_from_layout(window_slot);
        if direction == RotateDirection::Up {
            self.reverse_resize_events(events_before);
        }
        self.record_zoom_transition(window_slot, zoom_before, true);
        Ok(())
    }

    /// Resizes tiled `pane` by `delta` cells along `axis`.
    ///
    /// Records [`StateEvent::WindowLayoutChanged`] only when the layout
    /// changes.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn resize_pane_delta(
        &mut self,
        window: WindowId,
        pane: PaneId,
        axis: SplitAxis,
        delta: i64,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        let change = layout
            .resize_pane(PaneKey::new(pane.raw()), axis, delta)
            .into_result()
            .map_err(StateError::Layout)?;
        let _ = self.sync_window_geometry_from_layout(window_slot);
        if change == Change::Applied {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        Ok(())
    }

    /// Drags a pane border from `(lx, ly)` to `(x, y)` in cell coordinates.
    ///
    /// Returns `Ok(true)` if the border moved, or `Ok(false)` on a no-op (such
    /// as when `window` is zoomed or no border lies at `(lx, ly)`).
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn resize_window_by_border(
        &mut self,
        window: WindowId,
        lx: u32,
        ly: u32,
        x: u32,
        y: u32,
    ) -> Result<bool, StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        let change = layout
            .resize_by_border(lx, ly, x, y)
            .into_result()
            .map_err(StateError::Layout)?;
        if change != multiplexer_layout::Change::Applied {
            return Ok(false);
        }
        let _ = self.sync_window_geometry_from_layout(window_slot);
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(true)
    }

    /// Resizes tiled `pane` along `axis` to an explicit `size`.
    ///
    /// Records [`StateEvent::WindowLayoutChanged`] only when the layout
    /// changes.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`], [`StateError::PaneNotInWindow`],
    /// or [`StateError::Layout`].
    pub fn resize_pane_to(
        &mut self,
        window: WindowId,
        pane: PaneId,
        axis: SplitAxis,
        size: SizeSpec,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        let change = layout
            .resize_pane_to(PaneKey::new(pane.raw()), axis, size)
            .into_result()
            .map_err(StateError::Layout)?;
        let _ = self.sync_window_geometry_from_layout(window_slot);
        if change == Change::Applied {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        Ok(())
    }

    /// Resizes `window` and its layout to `width` by `height` cells.
    ///
    /// Also records `(width, height)` as the window's manual size.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`] (for
    /// example when dimensions lie outside
    /// [`PANE_SIZE_MIN`]..=[`WINDOW_SIZE_MAX`]).
    ///
    /// [`PANE_SIZE_MIN`]: crate::PANE_SIZE_MIN
    /// [`WINDOW_SIZE_MAX`]: crate::WINDOW_SIZE_MAX
    pub fn resize_window(
        &mut self,
        window: WindowId,
        width: u32,
        height: u32,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .resize_window(width, height)
            .into_result()
            .map_err(StateError::Layout)?;
        let _ = self.sync_window_geometry_from_layout(window_slot);
        let rec = self.window_record_mut(window_slot);
        rec.manual_width = width;
        rec.manual_height = height;
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(())
    }

    /// Sets [`PresetOptions`] for [`State::apply_window_preset`] on `window`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::WindowNotFound`] or [`StateError::Layout`].
    pub fn set_window_preset_options(
        &mut self,
        window: WindowId,
        options: PresetOptions,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout.set_preset_options(options);
        Ok(())
    }

    /// Arranges `window`'s tiled panes into one of tmux's [`Preset`] layouts.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if `window` is missing or applying the
    /// preset fails.
    pub fn apply_window_preset(
        &mut self,
        window: WindowId,
        preset: Preset,
    ) -> Result<LayoutOpOutcome, LayoutSelectError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(LayoutSelectError {
                error: StateError::WindowNotFound { id: window },
                fix: None,
            })?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let report = self
            .window_layout_mut(window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?
            .select_preset(preset);
        let fix = report.fix();
        report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        let _ = self.sync_window_geometry_from_layout(window_slot);
        self.record_zoom_transition(window_slot, zoom_before, false);
        if self.tiled_pane_count_slot(window_slot) > 1 {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(LayoutOpOutcome { fix })
    }

    /// Spreads `pane` and its siblings evenly (`select-layout -E`).
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if `window` or `pane` is missing or
    /// spreading fails.
    pub fn spread_window_pane(
        &mut self,
        window: WindowId,
        pane: PaneId,
    ) -> Result<LayoutOpOutcome, LayoutSelectError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(LayoutSelectError {
                error: StateError::WindowNotFound { id: window },
                fix: None,
            })?;
        self.find_pane_in_window(window_slot, pane)
            .ok_or(LayoutSelectError {
                error: StateError::PaneNotInWindow { pane, window },
                fix: None,
            })?;
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let report = self
            .window_layout_mut(window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?
            .spread(PaneKey::new(pane.raw()));
        let fix = report.fix();
        report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        let _ = self.sync_window_geometry_from_layout(window_slot);
        self.record_zoom_transition(window_slot, zoom_before, false);
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(LayoutOpOutcome { fix })
    }

    /// Applies a checksummed v1 layout string or a JSON v2 layout to `window`.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if `window` is missing or `raw` cannot be
    /// parsed or applied.
    pub fn apply_window_layout_string(
        &mut self,
        window: WindowId,
        raw: &[u8],
    ) -> Result<LayoutOpOutcome, LayoutSelectError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(LayoutSelectError {
                error: StateError::WindowNotFound { id: window },
                fix: None,
            })?;
        self.sync_layout_focus_from_window(window_slot);
        let zoom_before = self.window_zoom_snapshot(window_slot);
        let report = self
            .window_layout_mut(window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?
            .select_layout(raw);
        let fix = report.fix();
        report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        self.rebuild_window_from_layout(window_slot);
        self.record_zoom_transition(window_slot, zoom_before, false);
        if !raw.starts_with(b"{") {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(LayoutOpOutcome { fix })
    }

    /// Moves a single-pane window link to `(dst_session, dst_index)`.
    ///
    /// Optionally renames the window to `new_name` and syncs any session
    /// groups containing `src_session` or `dst_session`. If `src_session` and
    /// `dst_session` are distinct sessions in the same group, returns
    /// `Ok(BreakPaneSingleOutcome::SessionsGrouped)` without modifying state.
    /// Records [`StateEvent::PaneMoved`] with `old_window == new_window`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError`] on an out-of-range `dst_index`, an overlong
    /// `new_name`, a missing session or link, an occupied `dst_index`
    /// ([`StateError::SameWindowIndex`] or [`StateError::WindowIndexInUse`]),
    /// or link capacity exhaustion.
    pub fn break_pane_single(
        &mut self,
        src_session: SessionId,
        src_index: u32,
        dst_session: SessionId,
        dst_index: u32,
        new_name: Option<Vec<u8>>,
        detach: DetachMode,
    ) -> Result<BreakPaneSingleOutcome, StateError> {
        self.break_pane_single_with_source(
            src_session,
            src_index,
            dst_session,
            dst_index,
            new_name,
            detach,
            BreakPaneSource::Unlink,
        )
    }

    /// Links the single-pane window at its destination and keeps the source link.
    /// The caller completes source session teardown when it is ready to dispose
    /// of the attached clients.
    ///
    /// # Errors
    ///
    /// Same as [`Self::break_pane_single`].
    pub fn break_pane_single_keep_source(
        &mut self,
        src_session: SessionId,
        src_index: u32,
        dst_session: SessionId,
        dst_index: u32,
        new_name: Option<Vec<u8>>,
        detach: DetachMode,
    ) -> Result<BreakPaneSingleOutcome, StateError> {
        self.break_pane_single_with_source(
            src_session,
            src_index,
            dst_session,
            dst_index,
            new_name,
            detach,
            BreakPaneSource::Keep,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "keeps source unlinking separate from destination selection"
    )]
    fn break_pane_single_with_source(
        &mut self,
        src_session: SessionId,
        src_index: u32,
        dst_session: SessionId,
        dst_index: u32,
        new_name: Option<Vec<u8>>,
        detach: DetachMode,
        source: BreakPaneSource,
    ) -> Result<BreakPaneSingleOutcome, StateError> {
        validate_window_index(dst_index)?;
        if let Some(ref name) = new_name {
            validate_name_len("window", name)?;
        }
        if self.sessions_in_same_group(src_session, dst_session) {
            return Ok(BreakPaneSingleOutcome::SessionsGrouped);
        }
        let src_session_slot = self
            .find_session_slot_by_id(src_session)
            .ok_or(StateError::SessionNotFound { id: src_session })?;
        let src_link_slot = self
            .find_link_in_session(src_session_slot, src_index)
            .ok_or(StateError::LinkNotFound {
                session: src_session,
                index: src_index,
            })?;
        let window_slot = self.link_record(src_link_slot).window;
        let dst_session_slot = self
            .find_session_slot_by_id(dst_session)
            .ok_or(StateError::SessionNotFound { id: dst_session })?;
        if let Some(existing) = self.find_link_in_session(dst_session_slot, dst_index) {
            if self.link_record(existing).window == window_slot {
                return Err(StateError::SameWindowIndex { index: dst_index });
            }
            return Err(StateError::WindowIndexInUse { index: dst_index });
        }
        self.check_link_window_capacity()?;
        let window_id = self.window_record(window_slot).id;
        let pane_id = self
            .pane_record(self.window_record(window_slot).first_pane)
            .id;
        let old_name = self.push_window_name_bytes(window_slot);
        let new_link = self.attach_link(dst_session_slot, window_slot, dst_index);
        let mut group_closed = Vec::new();
        self.sync_group_from(dst_session_slot, &mut group_closed);
        match detach {
            DetachMode::Select => self.select_link(dst_session_slot, new_link),
            DetachMode::Detached => {}
        }
        if let Some(name) = new_name {
            self.window_record_mut(window_slot).name = name;
            self.events.push(StateEvent::WindowRenamed {
                window: window_id,
                old_name,
            });
        }
        if matches!(source, BreakPaneSource::Unlink) {
            let mut ignored = Vec::new();
            self.detach_link(src_session_slot, src_link_slot, &mut ignored);
            if self.sessions.get(src_session_slot.index()).is_some() {
                self.sync_group_from(src_session_slot, &mut ignored);
            }
        }
        self.events.push(StateEvent::PaneMoved {
            pane: pane_id,
            old_window: window_id,
            old_window_name: old_name,
            old_window_index: Some(src_index),
            new_window: window_id,
            new_window_index: Some(dst_index),
        });
        Ok(BreakPaneSingleOutcome::Moved {
            new_index: dst_index,
        })
    }

    /// Breaks `src_pane` out of multi-pane `src_window` into a new window.
    ///
    /// Convenience wrapper around [`State::begin_break_pane_split`] and
    /// [`State::finish_break_pane_split`]. Reserve `new_window_id` first via
    /// [`State::allocate_window_id`]. The new window inherits `src_window`'s
    /// dimensions, clears [`PaneFlags::FLOATING`], sets
    /// [`PaneFlags::VISIBLE`], and clears any mark on `src_pane`.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_layout::SplitAxis;
    /// use multiplexer_state::{
    ///     DetachMode, Limits, NewSessionSpec, SplitPaneSpec, State,
    /// };
    ///
    /// # let limits = Limits {
    /// #     sessions: 4,
    /// #     windows: 4,
    /// #     links: 4,
    /// #     panes: 4,
    /// #     panes_per_window: 4,
    /// #     queue_depth: 4,
    /// # };
    /// let mut state = State::try_new(limits)?;
    /// let s = state.allocate_session_id()?;
    /// let w0 = state.allocate_window_id()?;
    /// let p0 = state.allocate_pane_id()?;
    /// state.commit_new_session(NewSessionSpec {
    ///     id: s,
    ///     name: b"s0".to_vec(),
    ///     window_id: w0,
    ///     window_name: b"w0".to_vec(),
    ///     pane_id: p0,
    ///     pid: 100,
    ///     width: 80,
    ///     height: 24,
    ///     now_ms: 1,
    /// })?;
    /// let p1 = state.allocate_pane_id()?;
    /// state.commit_split_pane(SplitPaneSpec {
    ///     window: w0,
    ///     target_pane: p0,
    ///     axis: SplitAxis::LeftRight,
    ///     new_pane: p1,
    ///     pid: 101,
    ///     detach: DetachMode::Select,
    /// })?;
    ///
    /// let w1 = state.allocate_window_id()?;
    /// state.break_pane_split(
    ///     w0,
    ///     p1,
    ///     s,
    ///     1,
    ///     w1,
    ///     b"broken".to_vec(),
    ///     DetachMode::Select,
    /// )?;
    /// assert_eq!(state.window(w0).unwrap().pane_count, 1);
    /// assert_eq!(state.window(w1).unwrap().pane_count, 1);
    /// assert_eq!(state.pane(p1).unwrap().window, w1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`StateError`] on an invalid index, name length or window id, a
    /// missing source or destination, an occupied `dst_index`, capacity
    /// exhaustion, a single-pane source (`LayoutError::LastPane`), or a modal
    /// source pane (`LayoutError::PaneIsModal`).
    #[expect(
        clippy::too_many_arguments,
        reason = "breaks a pane from a multi-pane window into a fresh window"
    )]
    pub fn break_pane_split(
        &mut self,
        src_window: WindowId,
        src_pane: PaneId,
        dst_session: SessionId,
        dst_index: u32,
        new_window_id: WindowId,
        new_window_name: Vec<u8>,
        detach: DetachMode,
    ) -> Result<(), StateError> {
        let pending = self.begin_break_pane_split(
            src_window,
            src_pane,
            dst_session,
            dst_index,
            new_window_id,
            new_window_name,
            detach,
        )?;
        self.finish_break_pane_split(pending);
        Ok(())
    }

    /// Starts breaking `src_pane` out of multi-pane `src_window`.
    ///
    /// Validates all parameters, unzooms `src_window` if needed, removes
    /// `src_pane` from `src_window`, clears any mark on `src_pane`, and queues
    /// `src_window`'s layout change. Pass the returned [`PendingBreakSplit`]
    /// to [`State::finish_break_pane_split`]; dropping it leaves `src_pane`
    /// orphaned.
    ///
    /// # Errors
    ///
    /// Same as [`State::break_pane_split`].
    #[expect(
        clippy::too_many_arguments,
        reason = "validates and detaches broken pane from source window before creating target window"
    )]
    pub fn begin_break_pane_split(
        &mut self,
        src_window: WindowId,
        src_pane: PaneId,
        dst_session: SessionId,
        dst_index: u32,
        new_window_id: WindowId,
        new_window_name: Vec<u8>,
        detach: DetachMode,
    ) -> Result<PendingBreakSplit, StateError> {
        let (src_window_slot, src_pane_slot, dst_session_slot, width, height) = self
            .validate_break_pane_split(
                src_window,
                src_pane,
                dst_session,
                dst_index,
                new_window_id,
                &new_window_name,
            )?;
        if self.window_record(src_window_slot).modal_pane == Some(src_pane_slot) {
            return Err(StateError::Layout(LayoutError::PaneIsModal));
        }
        let new_layout = Layout::try_new(PaneKey::new(src_pane.raw()), width, height)
            .map_err(StateError::Layout)?;
        self.sync_layout_focus_from_window(src_window_slot);
        let src_zoom_before = self.window_zoom_snapshot(src_window_slot);
        let mut src_layout_after = self
            .window_layout(src_window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .clone();
        let _ = src_layout_after.unzoom();
        src_layout_after
            .remove(PaneKey::new(src_pane.raw()))
            .map_err(StateError::Layout)?;
        let old_window_name = self.push_window_name_bytes(src_window_slot);
        let old_window_index = self
            .find_first_link_for_window(dst_session_slot, src_window_slot)
            .or(self.window_record(src_window_slot).first_link)
            .map(|slot| self.link_record(slot).index);
        self.detach_broken_pane_from_source(
            src_window_slot,
            src_pane_slot,
            src_window,
            src_zoom_before,
            src_layout_after,
        );
        Ok(PendingBreakSplit(PendingBreakSplitInner {
            src_window,
            src_pane,
            src_pane_slot,
            dst_session_slot,
            dst_index,
            new_window_id,
            new_window_name,
            width,
            height,
            new_layout,
            old_window_name,
            old_window_index,
            detach,
        }))
    }

    /// Finishes a pane break started by [`State::begin_break_pane_split`].
    ///
    /// Creates and links the new single-pane window, syncs the destination
    /// session's group, records [`StateEvent::WindowCreated`],
    /// [`StateEvent::PaneResized`] (if dimensions changed) and
    /// [`StateEvent::PaneMoved`], and selects the new link for
    /// [`DetachMode::Select`].
    pub fn finish_break_pane_split(&mut self, pending: PendingBreakSplit) {
        let p = pending.0;
        let full_rect = PaneRect::from_layout_rect(
            p.new_layout
                .pane_rect(PaneKey::new(p.src_pane.raw()))
                .expect("fresh single-pane layout contains its pane"),
        )
        .expect("a pane's rectangle lies inside the window size limit");
        let new_window_slot = self.install_broken_window(
            p.new_window_id,
            p.new_window_name,
            p.width,
            p.height,
            p.src_pane_slot,
            full_rect,
            p.new_layout,
        );
        let new_link = self.attach_link(p.dst_session_slot, new_window_slot, p.dst_index);
        let mut group_closed = Vec::new();
        self.sync_group_from(p.dst_session_slot, &mut group_closed);
        self.events.push(StateEvent::PaneMoved {
            pane: p.src_pane,
            old_window: p.src_window,
            old_window_name: p.old_window_name,
            old_window_index: p.old_window_index,
            new_window: p.new_window_id,
            new_window_index: Some(p.dst_index),
        });
        match p.detach {
            DetachMode::Select => self.select_link(p.dst_session_slot, new_link),
            DetachMode::Detached => {}
        }
        self.last_committed_window_id = Some(p.new_window_id.raw());
    }

    fn detach_broken_pane_from_source(
        &mut self,
        src_window_slot: WindowSlot,
        src_pane_slot: PaneSlot,
        src_window: WindowId,
        src_zoom_before: (bool, Option<PaneKey>),
        src_layout_after: Layout,
    ) {
        if self.marked.is_some_and(|mark| mark.pane == src_pane_slot) {
            self.set_marked_slot(None);
        }
        self.set_window_layout(src_window_slot, src_layout_after);
        let src_rec = self.window_record_mut(src_window_slot);
        src_rec.z_order.retain(|&slot| slot != src_pane_slot);
        if src_rec.modal_pane == Some(src_pane_slot) {
            src_rec.modal_pane = None;
        }
        src_rec.pane_count -= 1;
        self.rebuild_window_from_layout(src_window_slot);
        self.record_zoom_transition(src_window_slot, src_zoom_before, false);
        self.events
            .push(StateEvent::WindowLayoutChanged { window: src_window });
    }

    fn validate_break_pane_split(
        &self,
        src_window: WindowId,
        src_pane: PaneId,
        dst_session: SessionId,
        dst_index: u32,
        new_window_id: WindowId,
        new_window_name: &[u8],
    ) -> Result<(WindowSlot, PaneSlot, SessionSlot, u32, u32), StateError> {
        validate_window_index(dst_index)?;
        validate_name_len("window", new_window_name)?;
        self.validate_new_window_id(new_window_id)?;
        let src_window_slot = self
            .find_window_slot_by_id(src_window)
            .ok_or(StateError::WindowNotFound { id: src_window })?;
        let src_pane_slot = self.find_pane_in_window(src_window_slot, src_pane).ok_or(
            StateError::PaneNotInWindow {
                pane: src_pane,
                window: src_window,
            },
        )?;
        let dst_session_slot = self
            .find_session_slot_by_id(dst_session)
            .ok_or(StateError::SessionNotFound { id: dst_session })?;
        if self
            .find_link_in_session(dst_session_slot, dst_index)
            .is_some()
        {
            return Err(StateError::WindowIndexInUse { index: dst_index });
        }
        self.check_break_window_capacity(dst_session_slot)?;
        let src = self.window_record(src_window_slot);
        if src.pane_count <= 1 {
            return Err(StateError::Layout(LayoutError::LastPane));
        }
        Ok((
            src_window_slot,
            src_pane_slot,
            dst_session_slot,
            src.width,
            src.height,
        ))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "creates window record and assigns pane for break_pane_split"
    )]
    fn install_broken_window(
        &mut self,
        new_window_id: WindowId,
        new_window_name: Vec<u8>,
        width: u32,
        height: u32,
        pane_slot: PaneSlot,
        full_rect: PaneRect,
        new_layout: Layout,
    ) -> WindowSlot {
        let new_window_index = self
            .windows
            .insert(WindowRecord {
                id: new_window_id,
                name: new_window_name,
                width,
                height,
                manual_width: width,
                manual_height: height,
                pane_base_index: 0,
                border_status: BorderStatus::Off,
                alert_flags: LinkAlertFlags::NONE,
                created: ActivityStamp::ZERO,
                activity: ActivityStamp::ZERO,
                first_link: None,
                link_count: 0,
                first_pane: pane_slot,
                pane_count: 1,
                active_pane: pane_slot,
                modal_pane: None,
                float_cascade: (0, 0),
                last_panes: Vec::new(),
                z_order: vec![pane_slot],
            })
            .expect("window capacity checked");
        let new_window_slot = WindowSlot::from_index(new_window_index);
        self.set_window_layout(new_window_slot, new_layout);
        self.register_window_slot(new_window_id, new_window_slot);
        let pane_rec = self.pane_record_mut(pane_slot);
        let pane_id = pane_rec.id;
        let old_w = pane_rec.raw.width;
        let old_h = pane_rec.raw.height;
        pane_rec.window = new_window_slot;
        pane_rec.prev_in_window = None;
        pane_rec.next_in_window = None;
        pane_rec.raw = full_rect;
        pane_rec.full = full_rect;
        pane_rec.flags = pane_rec
            .flags
            .difference(PaneFlags::FLOATING)
            .union(PaneFlags::VISIBLE);
        let created_name = self.push_window_name_bytes(new_window_slot);
        self.events.push(StateEvent::WindowCreated {
            window: new_window_id,
            name: created_name,
        });
        if old_w != full_rect.width || old_h != full_rect.height {
            self.events.push(StateEvent::PaneResized {
                window: new_window_id,
                pane: pane_id,
                old_width: old_w,
                old_height: old_h,
                width: full_rect.width,
                height: full_rect.height,
            });
        }
        new_window_slot
    }

    /// Starts joining `spec.src_pane` into `spec.dst_window`.
    ///
    /// Validates endpoints, rejects modal panes and per-window pane capacity
    /// overflow, plans the destination layout, and (unless `src_pane` is the
    /// only pane in a different window) closes the source cell and queues
    /// [`StateEvent::WindowLayoutChanged`]. Pass the returned
    /// [`PendingJoinCommit`] to [`State::finish_join_pane`]; dropping it
    /// leaves the source layout out of sync.
    ///
    /// # Errors
    ///
    /// Returns [`LayoutSelectError`] if any endpoint is missing, `dst_window`
    /// is at `panes_per_window` capacity, a pane is modal, or the layout
    /// rejects the split.
    pub fn begin_join_pane(
        &mut self,
        spec: JoinPaneSpec,
    ) -> Result<PendingJoinCommit, LayoutSelectError> {
        let (
            src_window_slot,
            src_pane_slot,
            dst_session_slot,
            dst_link_slot,
            dst_window_slot,
            dst_pane_slot,
        ) = self.resolve_join_slots(spec)?;
        if self.window_record(src_window_slot).modal_pane == Some(src_pane_slot)
            || self.window_record(dst_window_slot).modal_pane == Some(dst_pane_slot)
        {
            return Err(LayoutSelectError {
                error: StateError::Layout(LayoutError::PaneIsModal),
                fix: None,
            });
        }
        let options = SplitOptions {
            axis: spec.axis,
            side: spec.side,
            scope: if spec.full {
                SplitScope::Full
            } else {
                SplitScope::Target
            },
            size: spec.size,
            focus: focus_policy_from_detach(spec.detach),
            zoom: ZoomPolicy::Unzoom,
            border: FloatingBorder::Bordered,
        };
        if src_window_slot == dst_window_slot {
            return self.begin_join_pane_same_window(
                spec,
                dst_session_slot,
                dst_link_slot,
                dst_window_slot,
                options,
            );
        }
        self.begin_join_pane_cross_window(
            spec,
            src_window_slot,
            src_pane_slot,
            dst_session_slot,
            dst_link_slot,
            dst_window_slot,
            options,
        )
    }

    /// Completes a pane join started by [`State::begin_join_pane`].
    ///
    /// Commits the destination layout, moves the pane record (clearing
    /// [`PaneFlags::FLOATING`], setting [`PaneFlags::VISIBLE`], and clearing
    /// any mark on `src_pane`), and queues move and layout events.
    ///
    /// When [`JoinPaneOutcome::destroyed_src_window`] is `true`, `src_window`
    /// is left with zero panes and still linked; call
    /// [`State::finish_destroy_emptied_window`] for `src_window` before
    /// expecting invariants to hold again.
    pub fn finish_join_pane(&mut self, pending: PendingJoinCommit) -> JoinPaneOutcome {
        match pending.0 {
            PendingJoinCommitKind::SameWindow {
                spec,
                dst_session_slot,
                dst_link_slot,
                dst_window_slot,
                final_layout,
                fix,
            } => {
                self.set_window_layout(dst_window_slot, final_layout);
                self.rebuild_window_from_layout(dst_window_slot);
                if spec.detach == DetachMode::Select {
                    self.select_link(dst_session_slot, dst_link_slot);
                }
                self.events.push(StateEvent::WindowLayoutChanged {
                    window: spec.dst_window,
                });
                self.events.push(StateEvent::WindowLayoutChanged {
                    window: spec.dst_window,
                });
                JoinPaneOutcome {
                    fix,
                    destroyed_src_window: false,
                }
            }
            PendingJoinCommitKind::CrossWindow {
                spec,
                src_window_slot,
                src_pane_slot,
                dst_session_slot,
                dst_link_slot,
                dst_window_slot,
                candidate_dst,
                destroying_src,
                fix,
            } => {
                let src_layout_after = if destroying_src {
                    None
                } else {
                    let mut layout = self
                        .take_window_layout(src_window_slot)
                        .expect("non-emptied join source has layout");
                    layout
                        .finish_remove_pane(PaneKey::new(spec.src_pane.raw()))
                        .expect("closed join source pane finishes removal");
                    Some(layout)
                };
                let rec = self.pane_record_mut(src_pane_slot);
                rec.flags = rec
                    .flags
                    .difference(PaneFlags::FLOATING)
                    .union(PaneFlags::VISIBLE);
                self.commit_join_cross_window_layout(
                    src_window_slot,
                    src_pane_slot,
                    dst_session_slot,
                    dst_link_slot,
                    dst_window_slot,
                    spec.detach,
                    candidate_dst,
                    src_layout_after,
                );
                JoinPaneOutcome {
                    fix,
                    destroyed_src_window: destroying_src,
                }
            }
        }
    }

    /// Moves `spec.src_pane` into `spec.dst_window` in one step.
    ///
    /// Runs [`State::begin_join_pane`], [`State::finish_join_pane`], and (when
    /// `src_window` is emptied) [`State::finish_destroy_emptied_window`] plus
    /// a final [`StateEvent::WindowLayoutChanged`] on `spec.dst_window`.
    ///
    /// # Example
    ///
    /// ```
    /// use multiplexer_layout::{SplitAxis, SplitSide};
    /// use multiplexer_state::{
    ///     DetachMode, JoinPaneSpec, Limits, NewSessionSpec, NewWindowSpec,
    ///     State,
    /// };
    ///
    /// # let limits = Limits {
    /// #     sessions: 4,
    /// #     windows: 4,
    /// #     links: 4,
    /// #     panes: 4,
    /// #     panes_per_window: 4,
    /// #     queue_depth: 4,
    /// # };
    /// let mut state = State::try_new(limits)?;
    /// let s = state.allocate_session_id()?;
    /// let w0 = state.allocate_window_id()?;
    /// let p0 = state.allocate_pane_id()?;
    /// state.commit_new_session(NewSessionSpec {
    ///     id: s,
    ///     name: b"s0".to_vec(),
    ///     window_id: w0,
    ///     window_name: b"w0".to_vec(),
    ///     pane_id: p0,
    ///     pid: 100,
    ///     width: 80,
    ///     height: 24,
    ///     now_ms: 1,
    /// })?;
    /// let w1 = state.allocate_window_id()?;
    /// let p1 = state.allocate_pane_id()?;
    /// state.commit_new_window(NewWindowSpec {
    ///     session: s,
    ///     index: 1,
    ///     window_id: w1,
    ///     window_name: b"w1".to_vec(),
    ///     pane_id: p1,
    ///     pid: 101,
    ///     width: 80,
    ///     height: 24,
    ///     detach: DetachMode::Detached,
    /// })?;
    ///
    /// let outcome = state
    ///     .join_pane(JoinPaneSpec {
    ///         src_window: w1,
    ///         src_pane: p1,
    ///         dst_session: s,
    ///         dst_link_index: 0,
    ///         dst_window: w0,
    ///         dst_pane: p0,
    ///         axis: SplitAxis::LeftRight,
    ///         side: SplitSide::After,
    ///         size: None,
    ///         full: false,
    ///         detach: DetachMode::Select,
    ///     })
    ///     .unwrap();
    /// assert!(outcome.destroyed_src_window);
    /// assert_eq!(state.window(w1), None);
    /// assert_eq!(state.window(w0).unwrap().pane_count, 2);
    /// assert_eq!(state.pane(p1).unwrap().window, w0);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Same as [`State::begin_join_pane`].
    pub fn join_pane(&mut self, spec: JoinPaneSpec) -> Result<JoinPaneOutcome, LayoutSelectError> {
        let pending = self.begin_join_pane(spec)?;
        let outcome = self.finish_join_pane(pending);
        if outcome.destroyed_src_window {
            self.finish_destroy_emptied_window(spec.src_window);
            self.events.push(StateEvent::WindowLayoutChanged {
                window: spec.dst_window,
            });
        }
        Ok(outcome)
    }

    /// Unlinks and destroys a window emptied by [`State::finish_join_pane`].
    ///
    /// Detaches every session link to `window` (closing any session that had
    /// no other links and clearing its clients) and destroys `window`. Does
    /// nothing if `window` no longer exists.
    pub fn finish_destroy_emptied_window(&mut self, window: WindowId) {
        if let Some(window_slot) = self.find_window_slot_by_id(window) {
            self.destroy_emptied_window_slot(window_slot);
        }
    }

    fn begin_join_pane_same_window(
        &mut self,
        spec: JoinPaneSpec,
        dst_session_slot: SessionSlot,
        dst_link_slot: LinkSlot,
        dst_window_slot: WindowSlot,
        options: SplitOptions,
    ) -> Result<PendingJoinCommit, LayoutSelectError> {
        self.sync_layout_focus_from_window(dst_window_slot);
        let report = self
            .window_layout_mut(dst_window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?
            .begin_join_pane_same_window(
                PaneKey::new(spec.src_pane.raw()),
                PaneKey::new(spec.dst_pane.raw()),
                options,
            );
        let fix = report.fix();
        let final_layout = report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        self.events.push(StateEvent::WindowLayoutChanged {
            window: spec.dst_window,
        });
        Ok(PendingJoinCommit(PendingJoinCommitKind::SameWindow {
            spec,
            dst_session_slot,
            dst_link_slot,
            dst_window_slot,
            final_layout,
            fix,
        }))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "prepares a cross-window join_pane and emits the pre-move source layout change"
    )]
    fn begin_join_pane_cross_window(
        &mut self,
        spec: JoinPaneSpec,
        src_window_slot: WindowSlot,
        src_pane_slot: PaneSlot,
        dst_session_slot: SessionSlot,
        dst_link_slot: LinkSlot,
        dst_window_slot: WindowSlot,
        options: SplitOptions,
    ) -> Result<PendingJoinCommit, LayoutSelectError> {
        let mut candidate_dst = self
            .window_layout(dst_window_slot)
            .ok_or(LayoutSelectError {
                error: StateError::Layout(LayoutError::InvalidLayout),
                fix: None,
            })?
            .clone();
        self.apply_focus_to_layout(dst_window_slot, &mut candidate_dst);
        let report = candidate_dst.join_external_pane(
            PaneKey::new(spec.src_pane.raw()),
            PaneKey::new(spec.dst_pane.raw()),
            options,
        );
        let fix = report.fix();
        report.into_result().map_err(|err| LayoutSelectError {
            error: StateError::Layout(err),
            fix,
        })?;
        let destroying_src = self.window_record(src_window_slot).pane_count == 1;
        if !destroying_src {
            self.sync_layout_focus_from_window(src_window_slot);
            self.window_layout_mut(src_window_slot)
                .ok_or(LayoutSelectError {
                    error: StateError::Layout(LayoutError::InvalidLayout),
                    fix,
                })?
                .close_pane_cell(PaneKey::new(spec.src_pane.raw()))
                .map_err(|err| LayoutSelectError {
                    error: StateError::Layout(err),
                    fix,
                })?;
            self.events.push(StateEvent::WindowLayoutChanged {
                window: spec.src_window,
            });
        }
        Ok(PendingJoinCommit(PendingJoinCommitKind::CrossWindow {
            spec,
            src_window_slot,
            src_pane_slot,
            dst_session_slot,
            dst_link_slot,
            dst_window_slot,
            candidate_dst,
            destroying_src,
            fix,
        }))
    }

    fn resolve_join_slots(
        &self,
        spec: JoinPaneSpec,
    ) -> Result<
        (
            WindowSlot,
            PaneSlot,
            SessionSlot,
            LinkSlot,
            WindowSlot,
            PaneSlot,
        ),
        LayoutSelectError,
    > {
        let src_window_slot =
            self.find_window_slot_by_id(spec.src_window)
                .ok_or(LayoutSelectError {
                    error: StateError::WindowNotFound {
                        id: spec.src_window,
                    },
                    fix: None,
                })?;
        let src_pane_slot = self
            .find_pane_in_window(src_window_slot, spec.src_pane)
            .ok_or(LayoutSelectError {
                error: StateError::PaneNotInWindow {
                    pane: spec.src_pane,
                    window: spec.src_window,
                },
                fix: None,
            })?;
        let dst_session_slot =
            self.find_session_slot_by_id(spec.dst_session)
                .ok_or(LayoutSelectError {
                    error: StateError::SessionNotFound {
                        id: spec.dst_session,
                    },
                    fix: None,
                })?;
        let dst_link_slot = self
            .find_link_in_session(dst_session_slot, spec.dst_link_index)
            .ok_or(LayoutSelectError {
                error: StateError::LinkNotFound {
                    session: spec.dst_session,
                    index: spec.dst_link_index,
                },
                fix: None,
            })?;
        let dst_window_slot =
            self.find_window_slot_by_id(spec.dst_window)
                .ok_or(LayoutSelectError {
                    error: StateError::WindowNotFound {
                        id: spec.dst_window,
                    },
                    fix: None,
                })?;
        let dst_pane_slot = self
            .find_pane_in_window(dst_window_slot, spec.dst_pane)
            .ok_or(LayoutSelectError {
                error: StateError::PaneNotInWindow {
                    pane: spec.dst_pane,
                    window: spec.dst_window,
                },
                fix: None,
            })?;
        if src_window_slot != dst_window_slot
            && self.window_record(dst_window_slot).pane_count >= self.limits.panes_per_window
        {
            return Err(LayoutSelectError {
                error: StateError::CapacityExceeded {
                    kind: CapacityKind::PanesPerWindow,
                    max: self.limits.panes_per_window,
                },
                fix: None,
            });
        }
        Ok((
            src_window_slot,
            src_pane_slot,
            dst_session_slot,
            dst_link_slot,
            dst_window_slot,
            dst_pane_slot,
        ))
    }

    /// Updates `pane`'s process id and records a respawn event.
    ///
    /// Queues [`StateEvent::PaneCreated`] with `respawn: true`.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::PaneNotFound`] if `pane` does not exist.
    pub fn set_pane_pid(&mut self, pane: PaneId, pid: u32) -> Result<(), StateError> {
        let slot = self
            .find_pane_slot_by_id(pane)
            .ok_or(StateError::PaneNotFound { id: pane })?;
        let window_slot = self.pane_record(slot).window;
        let window = self.window_record(window_slot).id;
        self.pane_record_mut(slot).pid = pid;
        self.events.push(StateEvent::PaneCreated {
            window,
            pane,
            respawn: true,
        });
        Ok(())
    }

    /// Sets `pane`'s tty path, for matching inside-pane and nested clients.
    ///
    /// Queues no event.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::PaneNotFound`] if `pane` does not exist, or
    /// [`StateError::NameTooLong`] if `tty` exceeds [`NAME_BYTES_MAX`].
    ///
    /// [`NAME_BYTES_MAX`]: crate::NAME_BYTES_MAX
    pub fn set_pane_tty(&mut self, pane: PaneId, tty: &[u8]) -> Result<(), StateError> {
        crate::state::validate_name_len("pane tty", tty)?;
        let slot = self
            .find_pane_slot_by_id(pane)
            .ok_or(StateError::PaneNotFound { id: pane })?;
        let record_tty = &mut self.pane_record_mut(slot).tty;
        record_tty.clear();
        record_tty.extend_from_slice(tty);
        Ok(())
    }

    /// Clears `pane`'s tty name, for a pane left with no process.
    ///
    /// Queues no event.
    ///
    /// # Errors
    ///
    /// Returns [`StateError::PaneNotFound`] if `pane` does not exist.
    pub fn clear_pane_tty(&mut self, pane: PaneId) -> Result<(), StateError> {
        let slot = self
            .find_pane_slot_by_id(pane)
            .ok_or(StateError::PaneNotFound { id: pane })?;
        self.pane_record_mut(slot).tty.clear();
        Ok(())
    }

    /// Respawns `window` as a single pane using its first pane and new `pid`.
    ///
    /// Closes every other pane in `window` (appending their ids to
    /// `closed_panes` without clearing it, and clearing any mark on them),
    /// resets floating and modal state, replaces the layout with a fresh
    /// single-pane tree, selects `(session, link_index)`, and returns the
    /// surviving [`PaneId`].
    ///
    /// # Errors
    ///
    /// Returns [`StateError::SessionNotFound`], [`StateError::LinkNotFound`],
    /// [`StateError::WindowNotFound`], or [`StateError::Layout`].
    pub fn commit_respawn_window(
        &mut self,
        session: SessionId,
        link_index: u32,
        window: WindowId,
        pid: u32,
        closed_panes: &mut Vec<PaneId>,
    ) -> Result<PaneId, StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let link_slot = self.find_link_in_session(session_slot, link_index).ok_or(
            StateError::LinkNotFound {
                session,
                index: link_index,
            },
        )?;
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let (first_slot, width, height) = {
            let rec = self.window_record(window_slot);
            (rec.first_pane, rec.width, rec.height)
        };
        let first_id = self.pane_record(first_slot).id;
        let first_key = PaneKey::new(first_id.raw());
        let mut fresh_layout =
            Layout::try_new(first_key, width, height).map_err(StateError::Layout)?;
        if let Some(old_layout) = self.window_layout(window_slot) {
            fresh_layout.set_pane_reserve(old_layout.pane_reserve());
            let scrollbar = old_layout.pane_scrollbar(first_key).unwrap_or(0);
            fresh_layout
                .set_pane_scrollbar(first_key, scrollbar)
                .map_err(StateError::Layout)?;
        }
        let full_rect = PaneRect::from_layout_rect(
            fresh_layout
                .pane_rect(PaneKey::new(first_id.raw()))
                .expect("fresh single-pane layout contains first pane"),
        )
        .expect("a pane's rectangle lies inside the window size limit");
        self.remove_extra_respawn_panes(window, first_slot, closed_panes);
        let (old_w, old_h) = {
            let first = self.pane_record_mut(first_slot);
            let old = (first.raw.width, first.raw.height);
            first.pid = pid;
            first.prev_in_window = None;
            first.next_in_window = None;
            first.raw = full_rect;
            first.full = full_rect;
            first.flags = first
                .flags
                .difference(PaneFlags::FLOATING.union(PaneFlags::OVER_ZOOM))
                .union(PaneFlags::VISIBLE);
            old
        };
        let rec = self.window_record_mut(window_slot);
        rec.pane_count = 1;
        rec.active_pane = first_slot;
        rec.modal_pane = None;
        rec.last_panes.clear();
        rec.z_order.clear();
        rec.z_order.push(first_slot);
        self.set_window_layout(window_slot, fresh_layout);
        self.record_respawn_window_events(window, first_id, (old_w, old_h), full_rect);
        self.select_link(session_slot, link_slot);
        Ok(first_id)
    }

    fn remove_extra_respawn_panes(
        &mut self,
        window: WindowId,
        first_slot: PaneSlot,
        closed_panes: &mut Vec<PaneId>,
    ) {
        let mut cursor = self.pane_record(first_slot).next_in_window;
        while let Some(pane_slot) = cursor {
            let pane = self.pane_record(pane_slot);
            let pane_id = pane.id;
            let next = pane.next_in_window;
            if self.marked.is_some_and(|mark| mark.pane == pane_slot) {
                self.set_marked_slot(None);
            }
            self.unregister_pane_slot(pane_id);
            let _removed = self.panes.remove(pane_slot.index());
            self.events.push(StateEvent::PaneClosed {
                window,
                pane: pane_id,
            });
            closed_panes.push(pane_id);
            cursor = next;
        }
    }

    fn record_respawn_window_events(
        &mut self,
        window: WindowId,
        first_id: PaneId,
        old_size: (u32, u32),
        full_rect: PaneRect,
    ) {
        self.events.push(StateEvent::PaneCreated {
            window,
            pane: first_id,
            respawn: true,
        });
        let resized = old_size.0 != full_rect.width || old_size.1 != full_rect.height;
        if resized {
            self.events.push(StateEvent::PaneResized {
                window,
                pane: first_id,
                old_width: old_size.0,
                old_height: old_size.1,
                width: full_rect.width,
                height: full_rect.height,
            });
        }
    }

    fn swap_pane_same_window(
        &mut self,
        window: WindowId,
        src_pane: PaneId,
        dst_pane: PaneId,
        detach: DetachMode,
    ) -> Result<(), StateError> {
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let src_slot =
            self.find_pane_in_window(window_slot, src_pane)
                .ok_or(StateError::PaneNotInWindow {
                    pane: src_pane,
                    window,
                })?;
        let dst_slot =
            self.find_pane_in_window(window_slot, dst_pane)
                .ok_or(StateError::PaneNotInWindow {
                    pane: dst_pane,
                    window,
                })?;
        self.sync_layout_focus_from_window(window_slot);
        let events_before = self.events.len();
        let layout = self
            .window_layout_mut(window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?;
        layout
            .swap_panes(
                PaneKey::new(src_pane.raw()),
                PaneKey::new(dst_pane.raw()),
                focus_policy_from_detach(detach),
            )
            .into_result()
            .map_err(StateError::Layout)?;
        let z_order = &mut self.window_record_mut(window_slot).z_order;
        if let (Some(src_pos), Some(dst_pos)) = (
            z_order.iter().position(|&s| s == src_slot),
            z_order.iter().position(|&s| s == dst_slot),
        ) {
            z_order.swap(src_pos, dst_pos);
        }
        self.rebuild_window_from_layout(window_slot);
        self.lead_with_resize_events(events_before, &[src_pane, dst_pane]);
        self.events.push(StateEvent::WindowLayoutChanged { window });
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "swaps two panes across distinct windows with zoom preservation and mark metadata"
    )]
    fn swap_pane_cross_window_zoom(
        &mut self,
        src_session: SessionId,
        src_link: u32,
        src_window: WindowId,
        src_pane: PaneId,
        dst_session: SessionId,
        dst_link: u32,
        dst_window: WindowId,
        dst_pane: PaneId,
        detach: DetachMode,
        zoom: ZoomPolicy,
    ) -> Result<bool, StateError> {
        let (src_session_slot, src_link_slot, src_window_slot, src_slot) =
            self.resolve_swap_endpoint(src_session, src_link, src_window, src_pane)?;
        let (dst_session_slot, dst_link_slot, dst_window_slot, dst_slot) =
            self.resolve_swap_endpoint(dst_session, dst_link, dst_window, dst_pane)?;
        if self.window_record(src_window_slot).modal_pane == Some(src_slot)
            || self.window_record(dst_window_slot).modal_pane == Some(dst_slot)
        {
            return Err(StateError::Layout(LayoutError::PaneIsModal));
        }
        let src_was_zoomed = self
            .window_layout(src_window_slot)
            .is_some_and(Layout::is_zoomed);
        let dst_was_zoomed = self
            .window_layout(dst_window_slot)
            .is_some_and(Layout::is_zoomed);
        let (new_src_layout, new_dst_layout) =
            self.build_cross_swap_layouts(src_window_slot, dst_window_slot, src_pane, dst_pane)?;
        let src_window_name = self.push_window_name_bytes(src_window_slot);
        let dst_window_name = self.push_window_name_bytes(dst_window_slot);

        let events_before = self.events.len();
        self.apply_cross_swap_updates(
            src_window_slot,
            src_slot,
            dst_window_slot,
            dst_slot,
            new_src_layout,
            new_dst_layout,
            detach,
        );
        self.lead_with_resize_events(events_before, &[src_pane, dst_pane]);
        self.finish_cross_swap_zoom(
            src_window_slot,
            src_window,
            src_was_zoomed,
            dst_window_slot,
            dst_window,
            dst_was_zoomed,
            zoom,
        );
        self.record_cross_swap_events(
            src_pane,
            src_window,
            src_window_name,
            src_link,
            dst_pane,
            dst_window,
            dst_window_name,
            dst_link,
        );

        Ok(self.relocate_mark_after_cross_swap(
            src_session_slot,
            src_link_slot,
            src_window_slot,
            src_slot,
            dst_session_slot,
            dst_link_slot,
            dst_window_slot,
            dst_slot,
        ))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "commits layouts, z-order, focus, and geometry for both windows of a cross-window swap"
    )]
    fn apply_cross_swap_updates(
        &mut self,
        src_window_slot: WindowSlot,
        src_slot: PaneSlot,
        dst_window_slot: WindowSlot,
        dst_slot: PaneSlot,
        new_src_layout: Layout,
        new_dst_layout: Layout,
        detach: DetachMode,
    ) {
        self.set_window_layout(src_window_slot, new_src_layout);
        self.set_window_layout(dst_window_slot, new_dst_layout);
        self.pane_record_mut(src_slot).window = dst_window_slot;
        self.pane_record_mut(dst_slot).window = src_window_slot;
        replace_slot_in_vec(
            &mut self.window_record_mut(src_window_slot).z_order,
            src_slot,
            dst_slot,
        );
        replace_slot_in_vec(
            &mut self.window_record_mut(dst_window_slot).z_order,
            dst_slot,
            src_slot,
        );
        self.apply_cross_swap_focus(src_window_slot, src_slot, dst_slot, detach);
        self.apply_cross_swap_focus(dst_window_slot, dst_slot, src_slot, detach);
        self.rebuild_window_list_and_rects(src_window_slot);
        self.rebuild_window_list_and_rects(dst_window_slot);
        self.sync_layout_focus_from_window(src_window_slot);
        self.sync_layout_focus_from_window(dst_window_slot);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "emits unzoom and optional re-zoom for both windows of a cross-window swap"
    )]
    fn finish_cross_swap_zoom(
        &mut self,
        src_window_slot: WindowSlot,
        src_window: WindowId,
        src_was_zoomed: bool,
        dst_window_slot: WindowSlot,
        dst_window: WindowId,
        dst_was_zoomed: bool,
        zoom: ZoomPolicy,
    ) {
        if src_was_zoomed {
            self.events
                .push(StateEvent::WindowUnzoomed { window: src_window });
        }
        if dst_was_zoomed {
            self.events
                .push(StateEvent::WindowUnzoomed { window: dst_window });
        }
        if zoom == ZoomPolicy::Preserve {
            self.re_zoom_active_if_needed(src_window_slot, src_was_zoomed);
            self.re_zoom_active_if_needed(dst_window_slot, dst_was_zoomed);
        }
    }

    fn build_cross_swap_layouts(
        &mut self,
        src_window_slot: WindowSlot,
        dst_window_slot: WindowSlot,
        src_pane: PaneId,
        dst_pane: PaneId,
    ) -> Result<(Layout, Layout), StateError> {
        self.sync_layout_focus_from_window(src_window_slot);
        self.sync_layout_focus_from_window(dst_window_slot);
        let mut src_unzoomed = self
            .window_layout(src_window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .clone();
        let mut dst_unzoomed = self
            .window_layout(dst_window_slot)
            .ok_or(StateError::Layout(LayoutError::InvalidLayout))?
            .clone();
        let _ = src_unzoomed.unzoom();
        let _ = dst_unzoomed.unzoom();
        let src_key = PaneKey::new(src_pane.raw());
        let dst_key = PaneKey::new(dst_pane.raw());
        let mut new_src_layout =
            remap_layout_keys_any(&src_unzoomed, src_key, dst_key).map_err(StateError::Layout)?;
        let mut new_dst_layout =
            remap_layout_keys_any(&dst_unzoomed, dst_key, src_key).map_err(StateError::Layout)?;
        new_src_layout.fix_panes();
        new_dst_layout.fix_panes();
        Ok((new_src_layout, new_dst_layout))
    }

    fn re_zoom_active_if_needed(&mut self, window_slot: WindowSlot, was_zoomed: bool) {
        if !was_zoomed {
            return;
        }
        let window = self.window_record(window_slot).id;
        let active_id = self
            .pane_record(self.window_record(window_slot).active_pane)
            .id;
        let zoomed = self
            .window_layout_mut(window_slot)
            .is_some_and(|layout| layout.zoom(PaneKey::new(active_id.raw())).result.is_ok());
        self.rebuild_window_from_layout(window_slot);
        if zoomed {
            self.events.push(StateEvent::WindowZoomed { window });
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "swaps two panes across distinct windows and updates mark metadata"
    )]
    fn swap_pane_cross_window(
        &mut self,
        src_session: SessionId,
        src_link: u32,
        src_window: WindowId,
        src_pane: PaneId,
        dst_session: SessionId,
        dst_link: u32,
        dst_window: WindowId,
        dst_pane: PaneId,
        detach: DetachMode,
    ) -> Result<bool, StateError> {
        self.swap_pane_cross_window_zoom(
            src_session,
            src_link,
            src_window,
            src_pane,
            dst_session,
            dst_link,
            dst_window,
            dst_pane,
            detach,
            ZoomPolicy::Unzoom,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "records pane-moved and layout-changed events for cross-window swap"
    )]
    fn record_cross_swap_events(
        &mut self,
        src_pane: PaneId,
        src_window: WindowId,
        src_window_name: crate::events::EventBytes,
        src_link: u32,
        dst_pane: PaneId,
        dst_window: WindowId,
        dst_window_name: crate::events::EventBytes,
        dst_link: u32,
    ) {
        self.events.push(StateEvent::PaneMoved {
            pane: src_pane,
            old_window: src_window,
            old_window_name: src_window_name,
            old_window_index: Some(src_link),
            new_window: dst_window,
            new_window_index: Some(dst_link),
        });
        self.events.push(StateEvent::PaneMoved {
            pane: dst_pane,
            old_window: dst_window,
            old_window_name: dst_window_name,
            old_window_index: Some(dst_link),
            new_window: src_window,
            new_window_index: Some(src_link),
        });
        self.events
            .push(StateEvent::WindowLayoutChanged { window: src_window });
        self.events
            .push(StateEvent::WindowLayoutChanged { window: dst_window });
    }

    fn resolve_swap_endpoint(
        &self,
        session: SessionId,
        link_index: u32,
        window: WindowId,
        pane: PaneId,
    ) -> Result<(SessionSlot, LinkSlot, WindowSlot, PaneSlot), StateError> {
        let session_slot = self
            .find_session_slot_by_id(session)
            .ok_or(StateError::SessionNotFound { id: session })?;
        let link_slot = self.find_link_in_session(session_slot, link_index).ok_or(
            StateError::LinkNotFound {
                session,
                index: link_index,
            },
        )?;
        let window_slot = self
            .find_window_slot_by_id(window)
            .ok_or(StateError::WindowNotFound { id: window })?;
        let pane_slot = self
            .find_pane_in_window(window_slot, pane)
            .ok_or(StateError::PaneNotInWindow { pane, window })?;
        Ok((session_slot, link_slot, window_slot, pane_slot))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "updates marked pane coordinates after cross-window swap"
    )]
    fn relocate_mark_after_cross_swap(
        &mut self,
        src_session_slot: SessionSlot,
        src_link_slot: LinkSlot,
        src_window_slot: WindowSlot,
        src_slot: PaneSlot,
        dst_session_slot: SessionSlot,
        dst_link_slot: LinkSlot,
        dst_window_slot: WindowSlot,
        dst_slot: PaneSlot,
    ) -> bool {
        let Some(mark) = self.marked else {
            return false;
        };
        if mark.pane == src_slot {
            self.set_marked_slot(Some(MarkedSlot {
                session: dst_session_slot,
                link: dst_link_slot,
                window: dst_window_slot,
                pane: src_slot,
            }));
            return true;
        }
        if mark.pane == dst_slot {
            self.set_marked_slot(Some(MarkedSlot {
                session: src_session_slot,
                link: src_link_slot,
                window: src_window_slot,
                pane: dst_slot,
            }));
            return true;
        }
        false
    }

    fn apply_cross_swap_focus(
        &mut self,
        window_slot: WindowSlot,
        outgoing: PaneSlot,
        incoming: PaneSlot,
        detach: DetachMode,
    ) {
        let should_select = match detach {
            DetachMode::Select => true,
            DetachMode::Detached => self.window_record(window_slot).active_pane == outgoing,
        };
        if should_select && self.window_record(window_slot).modal_pane.is_none() {
            self.select_pane_in_window(window_slot, incoming);
            self.bump_pane_active_point(window_slot, incoming);
        }
        self.window_record_mut(window_slot)
            .last_panes
            .retain(|&slot| slot != outgoing);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "commits a cross-window join_pane atomically from Layout::join_external_pane"
    )]
    fn commit_join_cross_window_layout(
        &mut self,
        src_window_slot: WindowSlot,
        src_pane_slot: PaneSlot,
        dst_session_slot: SessionSlot,
        dst_link_slot: LinkSlot,
        dst_window_slot: WindowSlot,
        detach: DetachMode,
        new_dst_layout: Layout,
        src_layout_after: Option<Layout>,
    ) {
        let src_pane = self.pane_record(src_pane_slot).id;
        let src_window = self.window_record(src_window_slot).id;
        let dst_window = self.window_record(dst_window_slot).id;
        let dst_link_index = self.link_record(dst_link_slot).index;
        let src_window_name = self.push_window_name_bytes(src_window_slot);
        let src_window_index = self
            .find_first_link_for_window(dst_session_slot, src_window_slot)
            .or(self.window_record(src_window_slot).first_link)
            .map(|slot| self.link_record(slot).index);
        if self.marked.is_some_and(|mark| mark.pane == src_pane_slot) {
            self.set_marked_slot(None);
        }
        let src_zoom_before = self.window_zoom_snapshot(src_window_slot);
        let dst_zoom_before = self.window_zoom_snapshot(dst_window_slot);
        let destroying_src = src_layout_after.is_none();
        if let Some(src_layout) = src_layout_after {
            self.set_window_layout(src_window_slot, src_layout);
            let src_rec = self.window_record_mut(src_window_slot);
            src_rec.z_order.retain(|&slot| slot != src_pane_slot);
            if src_rec.modal_pane == Some(src_pane_slot) {
                src_rec.modal_pane = None;
            }
            src_rec.pane_count -= 1;
            self.rebuild_window_from_layout(src_window_slot);
            self.record_zoom_transition(src_window_slot, src_zoom_before, false);
        }
        self.pane_record_mut(src_pane_slot).window = dst_window_slot;
        self.set_window_layout(dst_window_slot, new_dst_layout);
        let dst_rec = self.window_record_mut(dst_window_slot);
        dst_rec.z_order.push(src_pane_slot);
        dst_rec.pane_count += 1;
        self.rebuild_window_from_layout(dst_window_slot);
        self.record_zoom_transition(dst_window_slot, dst_zoom_before, false);
        if detach == DetachMode::Select {
            self.select_link(dst_session_slot, dst_link_slot);
        }
        self.events.push(StateEvent::PaneMoved {
            pane: src_pane,
            old_window: src_window,
            old_window_name: src_window_name,
            old_window_index: src_window_index,
            new_window: dst_window,
            new_window_index: Some(dst_link_index),
        });
        if destroying_src {
            self.window_record_mut(src_window_slot).pane_count = 0;
        } else {
            self.events
                .push(StateEvent::WindowLayoutChanged { window: src_window });
            self.events
                .push(StateEvent::WindowLayoutChanged { window: dst_window });
        }
    }

    fn destroy_emptied_window_slot(&mut self, window_slot: WindowSlot) {
        let mut session_idx = 0;
        while session_idx < self.session_order.len()
            && self.windows.get(window_slot.index()).is_some()
        {
            let session_slot = self.session_order[session_idx];
            let mut session_destroyed = false;
            while let Some(link_slot) = self.find_first_link_for_window(session_slot, window_slot) {
                session_destroyed = self.session_record(session_slot).link_count == 1;
                self.detach_link_without_panes(session_slot, link_slot);
                if session_destroyed || self.windows.get(window_slot.index()).is_none() {
                    break;
                }
            }
            if !session_destroyed {
                session_idx += 1;
            }
        }
    }

    fn detach_link_without_panes(&mut self, session_slot: SessionSlot, link_slot: LinkSlot) {
        let link = *self.link_record(link_slot);
        let destroying_session = self.session_record(session_slot).link_count == 1;
        if destroying_session {
            if self
                .marked
                .is_some_and(|mark| mark.link == link_slot || mark.session == session_slot)
            {
                self.set_marked_slot(None);
            }
            let session = self.session_record(session_slot).id;
            let name = self.push_session_name_bytes(session_slot);
            self.events
                .push(StateEvent::SessionClosed { session, name });
            self.detach_clients_of_session(session_slot);
            self.remove_session_from_group(session_slot, true);
            self.push_window_unlinked(session_slot, link, true);
            self.unlink_from_session(session_slot, link_slot, link);
            self.unlink_from_window(link.window, link_slot, link);
            let _removed = self.links.remove(link_slot.index());
            self.session_order.retain(|&slot| slot != session_slot);
            let _removed = self.sessions.remove(session_slot.index());
        } else {
            if self.marked.is_some_and(|mark| mark.link == link_slot) {
                self.set_marked_slot(None);
            }
            if self.session_record(session_slot).current_link == link_slot {
                let replacement = self.fallback_link_in_session(session_slot, link_slot);
                self.select_link(session_slot, replacement);
            }
            self.push_window_unlinked(session_slot, link, false);
            self.unlink_from_session(session_slot, link_slot, link);
            self.unlink_from_window(link.window, link_slot, link);
            let _removed = self.links.remove(link_slot.index());
            let mut group_closed = Vec::new();
            self.sync_group_from(session_slot, &mut group_closed);
        }
        if self.windows.get(link.window.index()).is_some()
            && self.window_record(link.window).link_count == 0
        {
            if self.marked.is_some_and(|mark| mark.window == link.window) {
                self.set_marked_slot(None);
            }
            let window_id = self.window_record(link.window).id;
            let name = self.push_window_name_bytes(link.window);
            self.clear_window_layout(link.window);
            self.unregister_window_slot(window_id);
            let _removed = self.windows.remove(link.window.index());
            self.events.push(StateEvent::WindowClosed {
                window: window_id,
                name,
            });
        }
    }

    fn window_zoom_snapshot(&self, window_slot: WindowSlot) -> (bool, Option<PaneKey>) {
        self.window_layout(window_slot)
            .map_or((false, None), |layout| {
                (layout.is_zoomed(), layout.zoomed_pane())
            })
    }

    fn emit_spawn_layout_and_zoom(
        &mut self,
        window_slot: WindowSlot,
        zoom_before: (bool, Option<PaneKey>),
    ) {
        let after = self.window_zoom_snapshot(window_slot);
        let window = self.window_record(window_slot).id;
        if !zoom_before.0 && after.0 {
            self.events.push(StateEvent::WindowLayoutChanged { window });
            self.events.push(StateEvent::WindowZoomed { window });
            self.events.push(StateEvent::WindowLayoutChanged { window });
        } else if zoom_before.0 && !after.0 {
            self.events.push(StateEvent::WindowUnzoomed { window });
            self.events.push(StateEvent::WindowLayoutChanged { window });
        } else if zoom_before.0 && after.0 {
            self.events.push(StateEvent::WindowLayoutChanged { window });
            if zoom_before != after {
                self.events.push(StateEvent::WindowZoomed { window });
                self.events.push(StateEvent::WindowLayoutChanged { window });
            }
        } else {
            self.events.push(StateEvent::WindowLayoutChanged { window });
        }
    }

    fn record_zoom_transition(
        &mut self,
        window_slot: WindowSlot,
        before: (bool, Option<PaneKey>),
        emit_layout_changed: bool,
    ) {
        let after = self.window_zoom_snapshot(window_slot);
        if before == after {
            return;
        }
        let window = self.window_record(window_slot).id;
        if before.0 {
            self.events.push(StateEvent::WindowUnzoomed { window });
            if emit_layout_changed {
                self.events.push(StateEvent::WindowLayoutChanged { window });
            }
        }
        if after.0 {
            self.events.push(StateEvent::WindowZoomed { window });
            if emit_layout_changed {
                self.events.push(StateEvent::WindowLayoutChanged { window });
            }
        }
    }

    fn check_break_window_capacity(&self, dst_session_slot: SessionSlot) -> Result<(), StateError> {
        if !self.windows.has_spare(1) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Windows,
                max: self.limits.windows,
            });
        }
        let needed_links = self.session_group_size(dst_session_slot);
        if !self.links.has_spare(needed_links) {
            return Err(StateError::CapacityExceeded {
                kind: CapacityKind::Links,
                max: self.limits.links,
            });
        }
        Ok(())
    }

    fn apply_focus_to_layout(&self, window_slot: WindowSlot, layout: &mut Layout) {
        let rec = self.window_record(window_slot);
        let active_key = PaneKey::new(self.pane_record(rec.active_pane).id.raw());
        let last_keys: Vec<PaneKey> = rec
            .last_panes
            .iter()
            .map(|&slot| PaneKey::new(self.pane_record(slot).id.raw()))
            .collect();
        layout
            .set_focus(active_key, &last_keys)
            .expect("window focus matches layout panes");
    }

    fn sync_layout_focus_from_window(&mut self, window_slot: WindowSlot) {
        let rec = self.window_record(window_slot);
        let active_key = PaneKey::new(self.pane_record(rec.active_pane).id.raw());
        let last_keys: Vec<PaneKey> = rec
            .last_panes
            .iter()
            .map(|&slot| PaneKey::new(self.pane_record(slot).id.raw()))
            .collect();
        if let Some(layout) = self.window_layout_mut(window_slot) {
            layout
                .set_focus(active_key, &last_keys)
                .expect("window focus matches layout panes");
        }
    }

    fn sync_window_geometry_from_layout(&mut self, window_slot: WindowSlot) -> (bool, bool) {
        let (width, height) = {
            let layout = self.window_layout(window_slot).expect("window has layout");
            (layout.width(), layout.height())
        };
        let (window_id, old_w, old_h) = {
            let window = self.window_record_mut(window_slot);
            let old = (window.id, window.width, window.height);
            window.width = width;
            window.height = height;
            old
        };
        let window_changed = old_w != width || old_h != height;
        if window_changed {
            self.events.push(StateEvent::WindowResized {
                window: window_id,
                old_width: old_w,
                old_height: old_h,
                width,
                height,
            });
        }
        let panes_changed = self.sync_window_pane_rects_from_layout(window_slot);
        (window_changed, panes_changed)
    }

    fn rebuild_window_list_and_rects(&mut self, window_slot: WindowSlot) {
        let (width, height, order) = {
            let layout = self.window_layout(window_slot).expect("window has layout");
            (
                layout.width(),
                layout.height(),
                layout.pane_order().to_vec(),
            )
        };
        let mut slots = Vec::with_capacity(order.len());
        for key in order {
            let slot = self
                .find_pane_slot_by_id(PaneId::new(key.raw()))
                .expect("layout pane exists in pool");
            slots.push(slot);
        }
        for (idx, &slot) in slots.iter().enumerate() {
            let prev = idx.checked_sub(1).map(|p| slots[p]);
            let next = slots.get(idx + 1).copied();
            let pane = self.pane_record_mut(slot);
            pane.prev_in_window = prev;
            pane.next_in_window = next;
        }
        let (window_id, old_w, old_h) = {
            let window = self.window_record_mut(window_slot);
            let old = (window.id, window.width, window.height);
            window.width = width;
            window.height = height;
            window.first_pane = slots[0];
            old
        };
        if old_w != width || old_h != height {
            self.events.push(StateEvent::WindowResized {
                window: window_id,
                old_width: old_w,
                old_height: old_h,
                width,
                height,
            });
        }
        let _ = self.sync_window_pane_rects_from_layout(window_slot);
    }

    fn rebuild_window_from_layout(&mut self, window_slot: WindowSlot) {
        self.rebuild_window_from_layout_with_old_active(window_slot, None);
    }

    fn rebuild_window_from_layout_with_old_active(
        &mut self,
        window_slot: WindowSlot,
        removed_active: Option<PaneId>,
    ) {
        self.rebuild_window_list_and_rects(window_slot);
        self.rebuild_window_focus_from_layout(window_slot, removed_active);
    }

    fn rebuild_window_focus_from_layout(
        &mut self,
        window_slot: WindowSlot,
        removed_active: Option<PaneId>,
    ) {
        let (active_key, last_keys) = {
            let layout = self.window_layout(window_slot).expect("window has layout");
            (layout.active_pane(), layout.last_panes().to_vec())
        };
        let new_active = self
            .find_pane_slot_by_id(PaneId::new(active_key.raw()))
            .expect("layout active pane exists");
        let new_last: Vec<PaneSlot> = last_keys
            .into_iter()
            .map(|key| {
                self.find_pane_slot_by_id(PaneId::new(key.raw()))
                    .expect("layout last pane exists")
            })
            .collect();
        let old_active = self.window_record(window_slot).active_pane;
        let active_changed = removed_active.is_some() || old_active != new_active;
        let window_id = self.window_record(window_slot).id;
        let old_pane = removed_active.unwrap_or_else(|| self.pane_record(old_active).id);
        let new_pane = self.pane_record(new_active).id;
        let window = self.window_record_mut(window_slot);
        window.active_pane = new_active;
        window.last_panes = new_last;
        if active_changed {
            self.bump_pane_active_point(window_slot, new_active);
            self.events.push(StateEvent::WindowPaneChanged {
                window: window_id,
                old_pane,
                new_pane,
            });
        }
    }

    fn bump_pane_active_point(&mut self, window_slot: WindowSlot, target: PaneSlot) {
        let mut max_point = 0_u32;
        let mut cursor = Some(self.window_record(window_slot).first_pane);
        while let Some(slot) = cursor {
            let pane = self.pane_record(slot);
            if pane.active_point > max_point {
                max_point = pane.active_point;
            }
            cursor = pane.next_in_window;
        }
        if let Some(next) = max_point.checked_add(1) {
            self.pane_record_mut(target).active_point = next;
            return;
        }
        let mut ranked = Vec::new();
        let mut cur = Some(self.window_record(window_slot).first_pane);
        while let Some(slot) = cur {
            let pane = self.pane_record(slot);
            ranked.push((pane.active_point, slot));
            cur = pane.next_in_window;
        }
        crate::small_sort::sort_unstable_by_key(&mut ranked, |&(point, _)| point);
        let mut next = 1_u32;
        for (_, slot) in ranked {
            if slot != target {
                self.pane_record_mut(slot).active_point = next;
                next += 1;
            }
        }
        self.pane_record_mut(target).active_point = next;
    }
}

const fn focus_policy_from_detach(detach: DetachMode) -> FocusPolicy {
    match detach {
        DetachMode::Select => FocusPolicy::Attach,
        DetachMode::Detached => FocusPolicy::Detach,
    }
}

fn next_temp_pane_key(layout: &Layout) -> Option<PaneKey> {
    let max_raw = layout
        .pane_order()
        .iter()
        .map(|key| key.raw())
        .max()
        .unwrap_or(0);
    max_raw.checked_add(1).map(PaneKey::new)
}

fn replace_slot_in_vec(items: &mut [PaneSlot], old: PaneSlot, new: PaneSlot) {
    for item in items.iter_mut() {
        if *item == old {
            *item = new;
        }
    }
}

fn remap_layout_keys_any(
    layout: &Layout,
    from: PaneKey,
    to: PaneKey,
) -> Result<Layout, LayoutError> {
    let mut cloned = layout.clone();
    cloned.remap_pane_key(from, to)?;
    Ok(cloned)
}
