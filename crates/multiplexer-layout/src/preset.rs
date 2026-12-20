use crate::{
    LayoutError, PANE_SIZE_MIN, PaneKey, Preset, PresetOptions, QuirkFix, SignedRect, SizeSpec,
    SplitAxis, StatusRow, WINDOW_SIZE_MAX,
    tree::{CellId, Tree},
};

const ALL_PRESETS: [Preset; 7] = [
    Preset::EvenHorizontal,
    Preset::EvenVertical,
    Preset::MainHorizontal,
    Preset::MainHorizontalMirrored,
    Preset::MainVertical,
    Preset::MainVerticalMirrored,
    Preset::Tiled,
];

impl Preset {
    /// Returns the tmux name for this preset, such as `"even-horizontal"`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::EvenHorizontal => "even-horizontal",
            Self::EvenVertical => "even-vertical",
            Self::MainHorizontal => "main-horizontal",
            Self::MainHorizontalMirrored => "main-horizontal-mirrored",
            Self::MainVertical => "main-vertical",
            Self::MainVerticalMirrored => "main-vertical-mirrored",
            Self::Tiled => "tiled",
        }
    }

    /// Looks up a preset by exact tmux name or unambiguous prefix.
    ///
    /// Returns `None` if `input` matches no preset or more than one.
    ///
    /// ```
    /// use multiplexer_layout::Preset;
    ///
    /// assert_eq!(Preset::lookup("tiled"), Some(Preset::Tiled));
    /// assert_eq!(Preset::lookup("even-h"), Some(Preset::EvenHorizontal));
    /// assert_eq!(Preset::lookup("even"), None);
    /// ```
    pub fn lookup(input: &str) -> Option<Self> {
        if let Some(&exact) = ALL_PRESETS.iter().find(|p| p.name() == input) {
            return Some(exact);
        }
        let mut matched = None;
        for &preset in &ALL_PRESETS {
            if preset.name().starts_with(input) {
                if matched.is_some() {
                    return None;
                }
                matched = Some(preset);
            }
        }
        matched
    }

    /// Returns the next preset in cycle order after `last`.
    ///
    /// Starts at [`Preset::EvenHorizontal`] when `last` is `None` and wraps
    /// from [`Preset::Tiled`] back to [`Preset::EvenHorizontal`].
    pub fn next(last: Option<Self>) -> Self {
        match last {
            None => Self::EvenHorizontal,
            Some(prev) => {
                let idx = ALL_PRESETS
                    .iter()
                    .position(|&p| p == prev)
                    .expect("preset in ALL_PRESETS");
                ALL_PRESETS[(idx + 1) % ALL_PRESETS.len()]
            }
        }
    }

    /// Returns the previous preset in cycle order before `last`.
    ///
    /// Starts at [`Preset::Tiled`] when `last` is `None` and wraps from
    /// [`Preset::EvenHorizontal`] back to [`Preset::Tiled`].
    pub fn previous(last: Option<Self>) -> Self {
        match last {
            None => Self::Tiled,
            Some(prev) => {
                let idx = ALL_PRESETS
                    .iter()
                    .position(|&p| p == prev)
                    .expect("preset in ALL_PRESETS");
                ALL_PRESETS[(idx + ALL_PRESETS.len() - 1) % ALL_PRESETS.len()]
            }
        }
    }
}

#[derive(Clone, Copy)]
enum MainSide {
    First,
    Last,
}

#[derive(Clone, Copy)]
struct PresetPane {
    pane: PaneKey,
    floating: bool,
    rect: SignedRect,
    saved_floating: Option<SignedRect>,
}

fn collect_preset_panes(tree: &Tree, pane_order: &[PaneKey]) -> Vec<PresetPane> {
    pane_order
        .iter()
        .filter_map(|&pane| {
            let id = tree.find_pane(pane)?;
            Some(PresetPane {
                pane,
                floating: tree.cell(id).is_floating_pane(),
                rect: tree.cell_signed_rect(id),
                saved_floating: tree.saved_floating(id),
            })
        })
        .collect()
}

pub(crate) fn apply_preset_tree(
    tree: &Tree,
    panes: &[PaneKey],
    window_width: u32,
    window_height: u32,
    preset: Preset,
    options: PresetOptions,
    status_row: StatusRow,
) -> (Result<Option<Tree>, LayoutError>, Option<QuirkFix>) {
    let entries = collect_preset_panes(tree, panes);
    let tiled_count = entries.iter().filter(|entry| !entry.floating).count();
    if tiled_count <= 1 {
        return (Ok(None), None);
    }
    let (res, fix) = match preset {
        Preset::EvenHorizontal | Preset::EvenVertical => {
            let axis = if preset == Preset::EvenHorizontal {
                SplitAxis::LeftRight
            } else {
                SplitAxis::TopBottom
            };
            let (built, fix) = build_even(
                axis,
                window_width,
                window_height,
                &entries,
                tiled_count,
                status_row,
            );
            (built.map(Some), fix)
        }
        Preset::MainHorizontal
        | Preset::MainHorizontalMirrored
        | Preset::MainVertical
        | Preset::MainVerticalMirrored => {
            let (axis, side) = match preset {
                Preset::MainHorizontal => (SplitAxis::TopBottom, MainSide::First),
                Preset::MainHorizontalMirrored => (SplitAxis::TopBottom, MainSide::Last),
                Preset::MainVertical => (SplitAxis::LeftRight, MainSide::First),
                _ => (SplitAxis::LeftRight, MainSide::Last),
            };
            build_main(
                axis,
                side,
                window_width,
                window_height,
                &entries,
                tiled_count,
                options,
                status_row,
            )
        }
        Preset::Tiled => build_tiled(window_width, window_height, &entries, options.max_columns),
    };
    let fixed_res = res.map(|opt| {
        opt.map(|mut built| {
            built.fix_offsets();
            built
        })
    });
    (fixed_res, fix)
}

fn minimum_span(count: u32) -> u32 {
    count.saturating_mul(2).saturating_sub(1)
}

fn append_floating_entry(
    tree: &mut Tree,
    parent: CellId,
    entry: PresetPane,
) -> Result<(), LayoutError> {
    let cid = tree.alloc_floating_pane(entry.pane, entry.rect)?;
    tree.set_saved_floating(cid, entry.saved_floating);
    tree.append_child(parent, cid);
    Ok(())
}

fn link_all_floating(
    tree: &mut Tree,
    parent: CellId,
    entries: &[PresetPane],
) -> Result<(), LayoutError> {
    for &entry in entries {
        if entry.floating {
            append_floating_entry(tree, parent, entry)?;
        }
    }
    Ok(())
}

fn arrange_mixed_leaves(
    tree: &mut Tree,
    parent: CellId,
    axis: SplitAxis,
    size: u32,
    cross: u32,
    entries: &[PresetPane],
    tiled_count: u32,
    skip_pane: Option<PaneKey>,
    status_row: StatusRow,
) -> Result<(), LayoutError> {
    let spare = size - (tiled_count - 1);
    let status_index = match (axis, status_row) {
        (SplitAxis::LeftRight, _) | (_, StatusRow::Off) => None,
        (SplitAxis::TopBottom, StatusRow::Top) => Some(0),
        (SplitAxis::TopBottom, StatusRow::Bottom) => Some(tiled_count - 1),
    }
    .filter(|_| spare > tiled_count);
    let available = spare - u32::from(status_index.is_some());
    let each = available / tiled_count;
    let mut extra = available % tiled_count;
    let mut tiled_index = 0_u32;
    for &entry in entries {
        if skip_pane == Some(entry.pane) {
            continue;
        }
        if entry.floating {
            append_floating_entry(tree, parent, entry)?;
        } else {
            let span = each + u32::from(extra > 0) + u32::from(status_index == Some(tiled_index));
            tiled_index += 1;
            extra = extra.saturating_sub(1);
            let (sx, sy) = match axis {
                SplitAxis::LeftRight => (span, cross),
                SplitAxis::TopBottom => (cross, span),
            };
            let cid = tree.alloc_pane(entry.pane, sx, sy)?;
            tree.set_saved_floating(cid, entry.saved_floating);
            tree.append_child(parent, cid);
        }
    }
    Ok(())
}

fn build_even(
    axis: SplitAxis,
    sx: u32,
    sy: u32,
    entries: &[PresetPane],
    tiled_count: usize,
    status_row: StatusRow,
) -> (Result<Tree, LayoutError>, Option<QuirkFix>) {
    let count = u32::try_from(tiled_count).expect("pane count fits u32");
    let status_rows = u32::from(axis == SplitAxis::TopBottom && status_row != StatusRow::Off);
    let min_span = minimum_span(count) + status_rows;
    let (size, cross) = match axis {
        SplitAxis::LeftRight => (sx.max(min_span), sy),
        SplitAxis::TopBottom => (sy.max(min_span), sx),
    };
    let fix =
        (status_rows == 1 && sy < min_span).then_some(QuirkFix::BorderStatusMinimumEvenVertical);
    if size > WINDOW_SIZE_MAX || cross > WINDOW_SIZE_MAX {
        return (Err(LayoutError::PresetDoesNotFit), fix);
    }
    let (root_width, root_height) = match axis {
        SplitAxis::LeftRight => (size, cross),
        SplitAxis::TopBottom => (cross, size),
    };
    let mut tree = Tree::new_root_node(axis, root_width, root_height);
    let root = tree.root;
    let arranged = arrange_mixed_leaves(
        &mut tree, root, axis, size, cross, entries, count, None, status_row,
    );
    (arranged.map(|()| tree), fix)
}

fn resolve_option_size(available: u32, setting: Option<SizeSpec>) -> Option<u32> {
    let spec = setting?;
    let amount = match spec {
        SizeSpec::Cells(n) => u64::from(n),
        SizeSpec::Percent(pct) => {
            if pct > 1_000 {
                return None;
            }
            (u64::from(available) * u64::from(pct)) / 100
        }
    };
    if amount <= u64::from(available) {
        u32::try_from(amount).ok()
    } else {
        None
    }
}

fn compute_main_sizes(
    available: u32,
    primary: u32,
    secondary_setting: Option<SizeSpec>,
) -> (u32, u32) {
    if primary.saturating_add(PANE_SIZE_MIN) >= available {
        let main = if available <= 2 {
            PANE_SIZE_MIN
        } else {
            available - PANE_SIZE_MIN
        };
        (main, PANE_SIZE_MIN)
    } else {
        let secondary = resolve_option_size(available, secondary_setting).unwrap_or(0);
        if secondary == 0 || secondary > available || available - secondary < primary {
            (primary, available - primary)
        } else {
            (available - secondary, secondary)
        }
    }
}

fn build_main(
    axis: SplitAxis,
    side: MainSide,
    sx: u32,
    sy: u32,
    entries: &[PresetPane],
    tiled_count: usize,
    options: PresetOptions,
    status_row: StatusRow,
) -> (Result<Option<Tree>, LayoutError>, Option<QuirkFix>) {
    let along = match axis {
        SplitAxis::LeftRight => sx,
        SplitAxis::TopBottom => sy,
    };
    let cross_initial = match axis {
        SplitAxis::LeftRight => sy,
        SplitAxis::TopBottom => sx,
    };
    let available = along.saturating_sub(1);
    let (primary_setting, secondary_setting, default_primary) = match axis {
        SplitAxis::LeftRight => (options.main_width, options.other_width, 80_u32),
        SplitAxis::TopBottom => (options.main_height, options.other_height, 24_u32),
    };
    let primary_raw = resolve_option_size(available, primary_setting).unwrap_or(default_primary);
    let tmux_pair = compute_main_sizes(available, primary_raw, secondary_setting);
    let fixed_pair =
        compute_main_sizes(available, primary_raw.max(PANE_SIZE_MIN), secondary_setting);
    let fix = if tmux_pair == fixed_pair {
        None
    } else {
        Some(QuirkFix::MainPaneHeightZero)
    };
    let (main_sz, other_sz) = fixed_pair;
    let other_count = u32::try_from(tiled_count - 1).expect("others count fits u32");
    let cross = cross_initial.max(minimum_span(other_count));
    let total_along = main_sz + other_sz + 1;
    if total_along > WINDOW_SIZE_MAX || cross > WINDOW_SIZE_MAX {
        return (Err(LayoutError::PresetDoesNotFit), fix);
    }
    let result = assemble_main_tree(
        axis,
        side,
        total_along,
        cross,
        main_sz,
        other_sz,
        entries,
        other_count,
        status_row,
    );
    (result.map(Some), fix)
}

fn assemble_main_tree(
    axis: SplitAxis,
    side: MainSide,
    total_along: u32,
    cross: u32,
    main_span: u32,
    other_span: u32,
    entries: &[PresetPane],
    other_count: u32,
    status_row: StatusRow,
) -> Result<Tree, LayoutError> {
    let main_entry = entries
        .iter()
        .copied()
        .find(|entry| !entry.floating)
        .expect("main preset requires at least two tiled panes");
    let (root_width, root_height) = match axis {
        SplitAxis::LeftRight => (total_along, cross),
        SplitAxis::TopBottom => (cross, total_along),
    };
    let (main_width, main_height) = match axis {
        SplitAxis::LeftRight => (main_span, cross),
        SplitAxis::TopBottom => (cross, main_span),
    };
    let (other_width, other_height) = match axis {
        SplitAxis::LeftRight => (other_span, cross),
        SplitAxis::TopBottom => (cross, other_span),
    };
    let mut tree = Tree::new_root_node(axis, root_width, root_height);
    let root = tree.root;
    let major = tree.alloc_pane(main_entry.pane, main_width, main_height)?;
    tree.set_saved_floating(major, main_entry.saved_floating);
    let minor = if other_count == 1 {
        let second = entries
            .iter()
            .copied()
            .find(|entry| !entry.floating && entry.pane != main_entry.pane)
            .expect("second tiled pane must exist");
        let cid = tree.alloc_pane(second.pane, other_width, other_height)?;
        tree.set_saved_floating(cid, second.saved_floating);
        cid
    } else {
        let minor_node = tree.alloc_node(axis.flip(), other_width, other_height)?;
        arrange_mixed_leaves(
            &mut tree,
            minor_node,
            axis.flip(),
            cross,
            other_span,
            entries,
            other_count,
            Some(main_entry.pane),
            status_row,
        )?;
        minor_node
    };
    match side {
        MainSide::First => {
            tree.append_child(root, major);
            tree.append_child(root, minor);
        }
        MainSide::Last => {
            tree.append_child(root, minor);
            tree.append_child(root, major);
        }
    }
    if other_count == 1 {
        link_all_floating(&mut tree, root, entries)?;
    }
    Ok(tree)
}

fn tiled_grid_shape(count: u32, max_columns: u32) -> (u32, u32) {
    let mut rows = 1_u32;
    let mut columns = 1_u32;
    while rows.saturating_mul(columns) < count {
        rows += 1;
        if rows.saturating_mul(columns) < count && (max_columns == 0 || columns < max_columns) {
            columns += 1;
        }
    }
    (rows, columns)
}

fn build_tiled(
    root_width: u32,
    root_height: u32,
    entries: &[PresetPane],
    max_columns: u32,
) -> (Result<Option<Tree>, LayoutError>, Option<QuirkFix>) {
    let tiled: Vec<PresetPane> = entries
        .iter()
        .copied()
        .filter(|entry| !entry.floating)
        .collect();
    let count = u32::try_from(tiled.len()).expect("pane count fits u32");
    let (rows, columns) = tiled_grid_shape(count, max_columns);
    if root_width < columns - 1 || root_height < rows - 1 {
        return (
            Err(LayoutError::PresetDoesNotFit),
            Some(QuirkFix::TiledNarrowServerExit),
        );
    }
    if root_width < minimum_span(columns) {
        return (
            Err(LayoutError::PresetDoesNotFit),
            Some(QuirkFix::TiledNarrowRows),
        );
    }
    let width = ((root_width - (columns - 1)) / columns).max(PANE_SIZE_MIN);
    let height = ((root_height - (rows - 1)) / rows).max(PANE_SIZE_MIN);
    let sx = root_width.max((width + 1) * columns - 1);
    let sy = root_height.max((height + 1) * rows - 1);
    if sx > WINDOW_SIZE_MAX || sy > WINDOW_SIZE_MAX {
        return (Err(LayoutError::PresetDoesNotFit), None);
    }
    let used_h = (height + 1) * rows - 1;
    let last_height = height + root_height.saturating_sub(used_h);
    let result = assemble_tiled_tree(
        sx,
        sy,
        width,
        height,
        last_height,
        rows,
        columns,
        &tiled,
        entries,
    );
    (result.map(Some), None)
}

fn assemble_tiled_tree(
    sx: u32,
    sy: u32,
    width: u32,
    height: u32,
    last_height: u32,
    rows: u32,
    columns: u32,
    tiled: &[PresetPane],
    all_entries: &[PresetPane],
) -> Result<Tree, LayoutError> {
    let mut tree = Tree::new_root_node(SplitAxis::TopBottom, sx, sy);
    let root = tree.root;
    let cols_usize = usize::try_from(columns).expect("column count fits usize");
    let mut start = 0_usize;
    for row_idx in 0..rows {
        if start >= tiled.len() {
            break;
        }
        let end = (start + cols_usize).min(tiled.len());
        let row_panes = &tiled[start..end];
        let row_h = if end == tiled.len() || row_idx + 1 == rows {
            last_height
        } else {
            height
        };
        if row_panes.len() == 1 || columns == 1 {
            let cid = tree.alloc_pane(row_panes[0].pane, sx, row_h)?;
            tree.set_saved_floating(cid, row_panes[0].saved_floating);
            tree.append_child(root, cid);
        } else {
            let row_node = tree.alloc_node(SplitAxis::LeftRight, sx, row_h)?;
            tree.append_child(root, row_node);
            let row_len = u32::try_from(row_panes.len()).expect("row length fits u32");
            let used_w = (width + 1) * row_len - 1;
            let last_w = width + sx.saturating_sub(used_w);
            for (col_idx, &entry) in row_panes.iter().enumerate() {
                let w = if col_idx + 1 == row_panes.len() {
                    last_w
                } else {
                    width
                };
                let cid = tree.alloc_pane(entry.pane, w, row_h)?;
                tree.set_saved_floating(cid, entry.saved_floating);
                tree.append_child(row_node, cid);
            }
        }
        start = end;
    }
    link_all_floating(&mut tree, root, all_entries)?;
    Ok(tree)
}
