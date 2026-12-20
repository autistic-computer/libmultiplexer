use std::{
    any::Any,
    cell::Cell,
    fmt,
    mem::{self, MaybeUninit},
    panic::{self, AssertUnwindSafe},
    thread,
};

use multiplexer_layout::{
    Change, FloatPaneSpec, FloatingBorder, FloatingMoveSpec, FloatingPaneSpec, FloatingPlacement,
    FocusPolicy, Layout, OperationReport, PaneKey, Preset, PresetOptions, QuirkFix, ResizeAnchor,
    RotateDirection, SizeSpec, SplitAxis, SplitOptions, WINDOW_PANES_MAX, ZOrderMove, ZoomPolicy,
};

use crate::layout_abi::{
    ByteOut, DecodedSplit, LAYOUT_FIXES_MAX, LayoutFailure, LayoutOutcome, LayoutStatus,
    MuxLayoutPane, MuxLayoutPaneState, MuxLayoutPresetOptions, SliceOut, encode_pane,
    encode_pane_state, encode_preset, encode_preset_options,
};

const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<MuxLayout>();
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Health {
    Live,
    Panicked,
}

/// Opaque C handle to a standalone pane-layout tree.
///
/// Create one with [`mux_layout_create`] and release it with
/// [`mux_layout_free`].
///
/// `MuxLayout` is `Send` and not `Sync`. Calls on one handle must never
/// overlap, and moving a handle between threads requires external
/// synchronization between every two calls, including `*const` reads. A caught
/// panic poisons the handle so later calls return `-2` (`MUX_PANIC`) except
/// [`mux_layout_last_error`] and [`mux_layout_free`].
///
/// [`mux_layout_create`]: crate::mux_layout_create
/// [`mux_layout_free`]: crate::mux_layout_free
/// [`mux_layout_last_error`]: crate::mux_layout_last_error
pub struct MuxLayout {
    layout: Layout,
    last_fixes: Vec<QuirkFix>,
    health: Cell<Health>,
    last_error: Cell<Option<Vec<u8>>>,
}

impl fmt::Debug for MuxLayout {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MuxLayout")
            .field("health", &self.health.get())
            .field("pane_count", &self.layout.pane_count())
            .field("last_fixes", &self.last_fixes.len())
            .finish_non_exhaustive()
    }
}

impl MuxLayout {
    pub(crate) fn create(
        width: u32,
        height: u32,
        first_pane_id: u32,
    ) -> Result<Self, LayoutFailure> {
        let layout = Layout::try_new(PaneKey::new(first_pane_id), width, height)
            .map_err(LayoutFailure::from_layout_error)?;
        Ok(Self {
            layout,
            last_fixes: Vec::with_capacity(LAYOUT_FIXES_MAX),
            health: Cell::new(Health::Live),
            last_error: Cell::new(None),
        })
    }

    pub(crate) fn enter(
        layout: Option<&Self>,
        call: impl FnOnce(&Self) -> Result<LayoutOutcome, LayoutFailure>,
    ) -> i32 {
        let Some(layout) = layout else {
            return LayoutStatus::BadArgument.status();
        };
        if let Err(stopped) = layout.alive() {
            return stopped.status();
        }
        let result = panic::catch_unwind(AssertUnwindSafe(|| call(layout)));
        layout.settle(result)
    }

    pub(crate) fn enter_mut(
        layout: Option<&mut Self>,
        call: impl FnOnce(&mut Self) -> Result<LayoutOutcome, LayoutFailure>,
    ) -> i32 {
        let Some(layout) = layout else {
            return LayoutStatus::BadArgument.status();
        };
        if let Err(stopped) = layout.alive() {
            return stopped.status();
        }
        layout.last_fixes.clear();
        let result = panic::catch_unwind(AssertUnwindSafe(|| call(&mut *layout)));
        layout.settle(result)
    }

    pub(crate) fn split(
        &mut self,
        target_pane: u32,
        options: DecodedSplit,
        out_pane_id: &mut MaybeUninit<u32>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.split_pane(
            PaneKey::new(target_pane),
            options.axis,
            options.side,
            options.size,
            options.focus,
        );
        let new_pane = self.finish_report(report)?;
        out_pane_id.write(new_pane.raw());
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn split_full(
        &mut self,
        options: DecodedSplit,
        out_pane_id: &mut MaybeUninit<u32>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report =
            self.layout
                .split_full(options.axis, options.side, options.size, options.focus);
        let new_pane = self.finish_report(report)?;
        out_pane_id.write(new_pane.raw());
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn resize_pane(
        &mut self,
        target_pane: u32,
        axis: SplitAxis,
        delta: i64,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .resize_pane(PaneKey::new(target_pane), axis, delta);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn resize_pane_to(
        &mut self,
        target_pane: u32,
        axis: SplitAxis,
        size: SizeSpec,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .resize_pane_to(PaneKey::new(target_pane), axis, size);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn resize_window(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.resize_window(width, height);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn remove(&mut self, pane_id: u32) -> Result<LayoutOutcome, LayoutFailure> {
        self.layout
            .remove(PaneKey::new(pane_id))
            .map_err(LayoutFailure::from_layout_error)?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn swap_panes(
        &mut self,
        source_pane: u32,
        target_pane: u32,
        focus: FocusPolicy,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report =
            self.layout
                .swap_panes(PaneKey::new(source_pane), PaneKey::new(target_pane), focus);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn rotate(
        &mut self,
        direction: RotateDirection,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.rotate(direction);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn spread(&mut self, target_pane: u32) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.spread(PaneKey::new(target_pane));
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn select_pane(&mut self, pane_id: u32) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.select_pane(PaneKey::new(pane_id));
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn select_preset(&mut self, preset: Preset) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.select_preset(preset);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn select_next_preset(
        &mut self,
        out_preset: &mut MaybeUninit<u32>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.select_next_preset();
        let preset = self.finish_report(report)?;
        out_preset.write(encode_preset(preset));
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn select_previous_preset(
        &mut self,
        out_preset: &mut MaybeUninit<u32>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.select_previous_preset();
        let preset = self.finish_report(report)?;
        out_preset.write(encode_preset(preset));
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn repeat_last_preset(&mut self) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.repeat_last_preset();
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn set_preset_options(&mut self, options: PresetOptions) {
        self.layout.set_preset_options(options);
    }

    pub(crate) fn select_layout(&mut self, raw: &[u8]) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.select_layout(raw);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn zoom(&mut self, target_pane: u32) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.zoom(PaneKey::new(target_pane));
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn unzoom(&mut self) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.unzoom();
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn toggle_zoom(&mut self, target_pane: u32) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.toggle_zoom(PaneKey::new(target_pane));
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn is_zoomed(&self, out_zoomed: &mut MaybeUninit<u32>) -> LayoutOutcome {
        out_zoomed.write(u32::from(self.layout.is_zoomed()));
        LayoutOutcome::Done
    }

    pub(crate) fn zoomed_pane(&self, out_pane_id: &mut MaybeUninit<u32>) -> LayoutOutcome {
        let Some(pane) = self.layout.zoomed_pane() else {
            return LayoutOutcome::Absent;
        };
        out_pane_id.write(pane.raw());
        LayoutOutcome::Done
    }

    pub(crate) fn split_with(
        &mut self,
        target_pane: u32,
        options: SplitOptions,
        out_pane_id: &mut MaybeUninit<u32>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.split_with(PaneKey::new(target_pane), options);
        let new_pane = self.finish_report(report)?;
        out_pane_id.write(new_pane.raw());
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn select_pane_with_zoom(
        &mut self,
        pane_id: u32,
        zoom: ZoomPolicy,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .select_pane_with_zoom(PaneKey::new(pane_id), zoom);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn swap_panes_with_zoom(
        &mut self,
        source_pane: u32,
        target_pane: u32,
        focus: FocusPolicy,
        zoom: ZoomPolicy,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.swap_panes_with_zoom(
            PaneKey::new(source_pane),
            PaneKey::new(target_pane),
            focus,
            zoom,
        );
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn rotate_with_zoom(
        &mut self,
        direction: RotateDirection,
        zoom: ZoomPolicy,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.rotate_with_zoom(direction, zoom);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn add_floating_pane(
        &mut self,
        target_pane: u32,
        spec: FloatingPaneSpec,
        out_pane_id: &mut MaybeUninit<u32>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .add_floating_pane(PaneKey::new(target_pane), spec);
        let new_pane = self.finish_report(report)?;
        out_pane_id.write(new_pane.raw());
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn move_floating_pane(
        &mut self,
        target_pane: u32,
        spec: FloatingMoveSpec,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .move_floating_pane(PaneKey::new(target_pane), spec);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn place_floating_pane(
        &mut self,
        target_pane: u32,
        placement: FloatingPlacement,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .place_floating_pane(PaneKey::new(target_pane), placement);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn resize_floating_pane(
        &mut self,
        target_pane: u32,
        axis: SplitAxis,
        delta: i64,
        anchor: ResizeAnchor,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report =
            self.layout
                .resize_floating_pane(PaneKey::new(target_pane), axis, delta, anchor);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn resize_floating_pane_to(
        &mut self,
        target_pane: u32,
        axis: SplitAxis,
        size: SizeSpec,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .resize_floating_pane_to(PaneKey::new(target_pane), axis, size);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn reorder_floating_pane(
        &mut self,
        target_pane: u32,
        movement: ZOrderMove,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .reorder_floating_pane(PaneKey::new(target_pane), movement);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn set_floating_z_index(
        &mut self,
        target_pane: u32,
        z_index: u32,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self
            .layout
            .set_floating_z_index(PaneKey::new(target_pane), z_index);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn float_pane(
        &mut self,
        target_pane: u32,
        spec: FloatPaneSpec,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.float_pane(PaneKey::new(target_pane), spec);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn retile_pane(
        &mut self,
        target_pane: u32,
        focus: FocusPolicy,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let report = self.layout.retile_pane(PaneKey::new(target_pane), focus);
        let change = self.finish_report(report)?;
        Ok(change_outcome(change))
    }

    pub(crate) fn set_pane_border(
        &mut self,
        pane_id: u32,
        border: FloatingBorder,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        self.layout
            .set_pane_border(PaneKey::new(pane_id), border)
            .map_err(LayoutFailure::from_layout_error)?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn modal_pane(&self, out_pane_id: &mut MaybeUninit<u32>) -> LayoutOutcome {
        let Some(pane) = self.layout.modal_pane() else {
            return LayoutOutcome::Absent;
        };
        out_pane_id.write(pane.raw());
        LayoutOutcome::Done
    }

    pub(crate) fn window_size(
        &self,
        width: &mut MaybeUninit<u32>,
        height: &mut MaybeUninit<u32>,
    ) -> LayoutOutcome {
        width.write(self.layout.width());
        height.write(self.layout.height());
        LayoutOutcome::Done
    }

    pub(crate) fn pane_count(&self, count: &mut MaybeUninit<u32>) -> LayoutOutcome {
        count.write(self.layout.pane_count());
        LayoutOutcome::Done
    }

    pub(crate) fn pane(
        &self,
        pane_id: u32,
        out: &mut MaybeUninit<MuxLayoutPane>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let key = PaneKey::new(pane_id);
        let Some(state) = self.layout.pane_state(key) else {
            return Ok(LayoutOutcome::Absent);
        };
        let record = encode_pane(state, self.layout.zoomed_pane())?;
        out.write(record);
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn panes(
        &self,
        into: SliceOut<'_, MuxLayoutPane>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let zoomed = self.layout.zoomed_pane();
        let states = self.layout.pane_states();
        let mut records = Vec::with_capacity(states.len());
        for state in states {
            records.push(encode_pane(state, zoomed)?);
        }
        into.fill_slice(&records, WINDOW_PANES_MAX as usize)?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn pane_state(
        &self,
        pane_id: u32,
        out: &mut MaybeUninit<MuxLayoutPaneState>,
    ) -> LayoutOutcome {
        let key = PaneKey::new(pane_id);
        let Some(state) = self.layout.pane_state(key) else {
            return LayoutOutcome::Absent;
        };
        out.write(encode_pane_state(state, self.layout.zoomed_pane()));
        LayoutOutcome::Done
    }

    pub(crate) fn pane_states(
        &self,
        into: SliceOut<'_, MuxLayoutPaneState>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let zoomed = self.layout.zoomed_pane();
        let states = self.layout.pane_states();
        let mut records = Vec::with_capacity(states.len());
        for state in states {
            records.push(encode_pane_state(state, zoomed));
        }
        into.fill_slice(&records, WINDOW_PANES_MAX as usize)?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn pane_order(
        &self,
        into: SliceOut<'_, u32>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let order = self.layout.pane_order();
        let mut ids = Vec::with_capacity(order.len());
        for &pane in order {
            ids.push(pane.raw());
        }
        into.fill_slice(&ids, WINDOW_PANES_MAX as usize)?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn z_order(&self, into: SliceOut<'_, u32>) -> Result<LayoutOutcome, LayoutFailure> {
        let order = self.layout.z_order();
        let mut ids = Vec::with_capacity(order.len());
        for &pane in order {
            ids.push(pane.raw());
        }
        into.fill_slice(&ids, WINDOW_PANES_MAX as usize)?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn preset_options(
        &self,
        out: &mut MaybeUninit<MuxLayoutPresetOptions>,
    ) -> LayoutOutcome {
        out.write(encode_preset_options(self.layout.preset_options()));
        LayoutOutcome::Done
    }

    pub(crate) fn last_preset(&self, out_preset: &mut MaybeUninit<u32>) -> LayoutOutcome {
        let Some(preset) = self.layout.last_preset() else {
            return LayoutOutcome::Absent;
        };
        out_preset.write(encode_preset(preset));
        LayoutOutcome::Done
    }

    pub(crate) fn dump_v1(&self, into: ByteOut<'_>) -> Result<LayoutOutcome, LayoutFailure> {
        let text = self.layout.dump_v1();
        into.fill_bytes(text.as_bytes())?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn dump_visible_v1(
        &self,
        into: ByteOut<'_>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let text = self.layout.dump_visible_v1();
        into.fill_bytes(text.as_bytes())?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn dump_v2(
        &self,
        pane_base_index: u32,
        into: ByteOut<'_>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let Some(text) = self.layout.dump_v2(pane_base_index) else {
            return Ok(LayoutOutcome::Absent);
        };
        into.fill_bytes(text.as_bytes())?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn dump_visible_v2(
        &self,
        pane_base_index: u32,
        into: ByteOut<'_>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let Some(text) = self.layout.dump_visible_v2(pane_base_index) else {
            return Ok(LayoutOutcome::Absent);
        };
        into.fill_bytes(text.as_bytes())?;
        Ok(LayoutOutcome::Done)
    }

    pub(crate) fn last_error(&self, into: ByteOut<'_>) -> Result<LayoutOutcome, LayoutFailure> {
        let stored = self.last_error.take();
        let result = match stored.as_deref() {
            Some(bytes) => into.fill_bytes(bytes).map(|()| LayoutOutcome::Done),
            None => Ok(LayoutOutcome::Absent),
        };
        self.last_error.set(stored);
        result
    }

    pub(crate) fn last_fixes(
        &self,
        count: &mut MaybeUninit<u32>,
        into: ByteOut<'_>,
    ) -> Result<LayoutOutcome, LayoutFailure> {
        let fix_count = into.fill_fix_records(&self.last_fixes)?;
        count.write(fix_count);
        Ok(LayoutOutcome::Done)
    }

    fn finish_report<T>(&mut self, report: OperationReport<T>) -> Result<T, LayoutFailure> {
        for &fix in report.fixes() {
            assert!(
                self.last_fixes.len() < LAYOUT_FIXES_MAX,
                "recorded fixes reached limit {LAYOUT_FIXES_MAX}"
            );
            self.last_fixes.push(fix);
        }
        report.result.map_err(LayoutFailure::from_layout_error)
    }

    fn alive(&self) -> Result<(), LayoutStatus> {
        match self.health.get() {
            Health::Live => Ok(()),
            Health::Panicked => Err(LayoutStatus::Panic),
        }
    }

    fn settle(&self, result: thread::Result<Result<LayoutOutcome, LayoutFailure>>) -> i32 {
        match result {
            Ok(Ok(outcome)) => outcome.status(),
            Ok(Err(failure)) => {
                if failure.code != LayoutStatus::TooSmall {
                    self.last_error.set(Some(failure.message));
                }
                failure.code.status()
            }
            Err(payload) => {
                self.health.set(Health::Panicked);
                shield(LayoutStatus::Panic.status(), || {
                    let message =
                        format!("panicked: {}", panic_text(payload.as_ref())).into_bytes();
                    self.last_error.set(Some(message));
                    drop(payload);
                    LayoutStatus::Panic.status()
                })
            }
        }
    }
}

const fn change_outcome(change: Change) -> LayoutOutcome {
    match change {
        Change::Applied => LayoutOutcome::Done,
        Change::Noop => LayoutOutcome::Absent,
    }
}

fn dispose_payload(mut payload: Box<dyn Any + Send>) {
    const DROP_ATTEMPTS_MAX: usize = 4;
    for _ in 0..DROP_ATTEMPTS_MAX {
        match panic::catch_unwind(AssertUnwindSafe(move || drop(payload))) {
            Ok(()) => return,
            Err(next) => payload = next,
        }
    }
    mem::forget(payload);
}

pub(crate) fn prevalidate<T>(call: impl FnOnce() -> Result<T, LayoutFailure>) -> Result<T, i32> {
    match panic::catch_unwind(AssertUnwindSafe(call)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(failure)) => Err(failure.code.status()),
        Err(payload) => {
            dispose_payload(payload);
            Err(LayoutStatus::Panic.status())
        }
    }
}

pub(crate) fn unattached(call: impl FnOnce() -> Result<LayoutOutcome, LayoutFailure>) -> i32 {
    match prevalidate(call) {
        Ok(outcome) => outcome.status(),
        Err(status) => status,
    }
}

pub(crate) fn shield<T>(fallback: T, call: impl FnOnce() -> T) -> T {
    match panic::catch_unwind(AssertUnwindSafe(call)) {
        Ok(value) => value,
        Err(payload) => {
            dispose_payload(payload);
            fallback
        }
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> &str {
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        return text;
    }
    if let Some(text) = payload.downcast_ref::<String>() {
        return text;
    }
    "no message"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_is_caught_poisons_handle_and_preserves_message() {
        let mut layout = MuxLayout::create(80, 24, 0).unwrap();
        let code = MuxLayout::enter_mut(Some(&mut layout), |_| panic!("layout boom {}", 9));
        assert_eq!(code, LayoutStatus::Panic.status());
        assert_eq!(
            MuxLayout::enter(Some(&layout), |_| Ok(LayoutOutcome::Done)),
            LayoutStatus::Panic.status()
        );
        assert_eq!(
            MuxLayout::enter_mut(Some(&mut layout), |_| Ok(LayoutOutcome::Done)),
            LayoutStatus::Panic.status()
        );
        let mut buf = [MaybeUninit::<u8>::uninit(); 64];
        let mut len = MaybeUninit::<usize>::uninit();
        let read_outcome = layout
            .last_error(ByteOut {
                room: &mut buf,
                len: &mut len,
            })
            .unwrap();
        assert_eq!(read_outcome, LayoutOutcome::Done);
        let stored = layout.last_error.take().unwrap();
        assert_eq!(stored, b"panicked: layout boom 9");

        struct DropPanic(u8);
        impl Drop for DropPanic {
            fn drop(&mut self) {
                if self.0 > 0 {
                    panic::panic_any(DropPanic(self.0 - 1));
                }
                panic!("drop boom");
            }
        }

        let mut drop_layout = MuxLayout::create(80, 24, 0).unwrap();
        let drop_code =
            MuxLayout::enter_mut(Some(&mut drop_layout), |_| panic::panic_any(DropPanic(1)));
        assert_eq!(drop_code, LayoutStatus::Panic.status());
        assert_eq!(
            MuxLayout::enter(Some(&drop_layout), |_| Ok(LayoutOutcome::Done)),
            LayoutStatus::Panic.status()
        );
        assert_eq!(
            MuxLayout::enter_mut(Some(&mut drop_layout), |_| Ok(LayoutOutcome::Done)),
            LayoutStatus::Panic.status()
        );
        assert_eq!(
            drop_layout.last_error.take().unwrap(),
            b"panicked: no message"
        );
        assert_eq!(
            unattached(|| panic::panic_any(DropPanic(0))),
            LayoutStatus::Panic.status()
        );
    }
}
