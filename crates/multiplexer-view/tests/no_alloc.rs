use std::alloc::System;

use multiplexer_layout::{PaneEntry, PaneKey, Rect};
use multiplexer_view::{
    CellStyle, ColourMode, PaneBorderIndicators, PaneBorderLines, PaneBorderStatus,
    StatusDrawBuffer, StatusDrawInput, WindowViewBuffer, WindowViewInput, WindowViewOptions,
    ZOrderedPane, ZOrderedWindowViewInput, build_window_view, build_window_view_z_ordered,
    draw_status_line, viewport_for_client,
};
use stats_alloc::{INSTRUMENTED_SYSTEM, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

#[test]
fn steady_state_redraws_perform_zero_allocations() {
    let panes = [
        PaneEntry {
            pane: PaneKey::new(0),
            rect: Rect {
                x: 0,
                y: 1,
                width: 39,
                height: 10,
            },
        },
        PaneEntry {
            pane: PaneKey::new(1),
            rect: Rect {
                x: 40,
                y: 1,
                width: 40,
                height: 10,
            },
        },
        PaneEntry {
            pane: PaneKey::new(2),
            rect: Rect {
                x: 0,
                y: 12,
                width: 80,
                height: 11,
            },
        },
    ];
    let view_input = WindowViewInput {
        window_width: 80,
        window_height: 23,
        viewport: viewport_for_client(80, 23, 0, 0),
        panes: &panes,
        active: Some(PaneKey::new(2)),
        marked: Some(PaneKey::new(0)),
        options: WindowViewOptions {
            border_status: PaneBorderStatus::Top,
            border_lines: PaneBorderLines::Single,
            border_indicators: PaneBorderIndicators::Both,
        },
    };

    let mut view_buffer = WindowViewBuffer::new();
    build_window_view(&view_input, &mut view_buffer).unwrap();

    let border_before = allocation_count();
    for _ in 0..100 {
        build_window_view(&view_input, &mut view_buffer).unwrap();
    }
    let border_after = allocation_count();

    assert_eq!(border_after, border_before);
    assert!(!view_buffer.runs().is_empty());
    assert_eq!(view_buffer.pane_status_lines().len(), 3);

    let ordered_panes = [
        ZOrderedPane {
            entry: panes[0],
            z_order: 2,
        },
        ZOrderedPane {
            entry: panes[1],
            z_order: 0,
        },
        ZOrderedPane {
            entry: panes[2],
            z_order: 1,
        },
    ];
    let ordered_input = ZOrderedWindowViewInput {
        window_width: 80,
        window_height: 23,
        viewport: viewport_for_client(80, 23, 0, 0),
        panes: &ordered_panes,
        active: Some(PaneKey::new(2)),
        marked: Some(PaneKey::new(0)),
        options: view_input.options,
    };
    build_window_view_z_ordered(&ordered_input, &mut view_buffer).unwrap();
    let ordered_before = allocation_count();
    for _ in 0..100 {
        build_window_view_z_ordered(&ordered_input, &mut view_buffer).unwrap();
    }
    let ordered_after = allocation_count();
    assert_eq!(ordered_after, ordered_before);

    let expanded = b"#[align=left range=left fg=red,bold]L#[norange default] \
        #[list=on align=left]#[list=left-marker]<#[list=right-marker]>#[list=on]\
        #[range=window|0]0:alpha#[norange] #[range=window|1 list=focus]1:beta#[norange list=on] \
        #[range=window|2]2:gamma#[norange] #[range=window|3]3:delta#[norange]\
        #[nolist]#[align=right range=right link=https://example.com]R#[norange]";
    let status_input = StatusDrawInput {
        expanded,
        width: 30,
        base_style: CellStyle::DEFAULT,
        colour_mode: ColourMode::Normal,
    };

    let mut status_buffer = StatusDrawBuffer::new();
    draw_status_line(&status_input, &mut status_buffer).unwrap();

    let status_before = allocation_count();
    for _ in 0..100 {
        draw_status_line(&status_input, &mut status_buffer).unwrap();
    }
    let status_after = allocation_count();

    assert_eq!(status_after, status_before);
    assert!(!status_buffer.spans().is_empty());
    assert!(!status_buffer.ranges().is_empty());
}

fn allocation_count() -> usize {
    let stats = GLOBAL.stats();
    stats.allocations + stats.reallocations
}
