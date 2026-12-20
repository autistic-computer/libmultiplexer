use std::{hint::black_box, time::Instant};

use multiplexer_layout::{PaneEntry, PaneKey, Rect};
use multiplexer_view::{
    PaneBorderIndicators, PaneBorderLines, PaneBorderStatus, WindowViewBuffer, WindowViewOptions,
    ZOrderedPane, ZOrderedWindowViewInput, build_window_view_z_ordered, viewport_for_client,
};

const WINDOW_WIDTH: u32 = 80;
const WINDOW_HEIGHT: u32 = 24;
const ITERATIONS: u32 = 100_000;

fn build_16_panes(border_status: PaneBorderStatus) -> Vec<ZOrderedPane> {
    let cols: [(u32, u32); 4] = [(0, 19), (20, 19), (40, 19), (60, 20)];
    let rows: [(u32, u32); 4] = match border_status {
        PaneBorderStatus::Off => [(0, 5), (6, 5), (12, 5), (18, 6)],
        PaneBorderStatus::Top => [(1, 5), (7, 5), (13, 5), (19, 5)],
        PaneBorderStatus::Bottom => [(0, 5), (6, 5), (12, 5), (18, 5)],
    };
    let mut panes = Vec::with_capacity(16);
    let mut id = 0u32;
    for (y, h) in rows {
        for (x, w) in cols {
            panes.push(ZOrderedPane {
                entry: PaneEntry {
                    pane: PaneKey::new(id),
                    rect: Rect {
                        x,
                        y,
                        width: w,
                        height: h,
                    },
                },
                z_order: id,
            });
            id += 1;
        }
    }
    panes
}

fn measure(border_status: PaneBorderStatus) -> (f64, usize) {
    let panes = build_16_panes(border_status);
    let input = ZOrderedWindowViewInput {
        window_width: WINDOW_WIDTH,
        window_height: WINDOW_HEIGHT,
        viewport: viewport_for_client(WINDOW_WIDTH, WINDOW_HEIGHT, 0, 0),
        panes: &panes,
        active: Some(PaneKey::new(5)),
        marked: Some(PaneKey::new(10)),
        options: WindowViewOptions {
            border_status,
            border_lines: PaneBorderLines::Single,
            border_indicators: PaneBorderIndicators::Both,
        },
    };
    let mut buffer = WindowViewBuffer::new();
    build_window_view_z_ordered(&input, &mut buffer).expect("valid 16-pane window");

    let start = Instant::now();
    let mut runs_sum = 0usize;
    for _ in 0..ITERATIONS {
        build_window_view_z_ordered(black_box(&input), &mut buffer).expect("warmed redraw");
        runs_sum = runs_sum.wrapping_add(buffer.runs().len());
    }
    let elapsed_us = start.elapsed().as_secs_f64() * 1_000_000.0;
    black_box(runs_sum);
    (elapsed_us / f64::from(ITERATIONS), buffer.runs().len())
}

fn main() {
    let (plain_us, plain_runs) = measure(PaneBorderStatus::Off);
    let (status_us, status_runs) = measure(PaneBorderStatus::Top);
    println!("80x24 16 panes (border-status off): {plain_us:.2} us/redraw ({plain_runs} runs)");
    println!("80x24 16 panes (border-status top): {status_us:.2} us/redraw ({status_runs} runs)");
}
