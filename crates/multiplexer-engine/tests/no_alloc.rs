use std::{alloc::System, collections::VecDeque};

use multiplexer_engine::{CommandContext, EngineStartup, FormatTarget};
use multiplexer_layout::SplitAxis;
use multiplexer_state::{DetachMode, Limits, NewSessionSpec, SplitPaneSpec};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

const LIST_PANES_DEFAULT_FORMAT: &[u8] = b"#{pane_index}: [#{pane_width}x#{pane_height}#{?pane_floating_flag, #{pane_x}#,#{pane_y}#,#{pane_z}}] [history #{history_size}/#{history_limit}, #{history_bytes} bytes] #{pane_id}#{?pane_active, (active),}#{?pane_dead, (dead),}";
const PANE_COUNT: u32 = 64;
const PASSES: u32 = 16;

#[test]
fn cached_template_expansion_performs_zero_allocations_after_warmup() {
    let limits = Limits {
        sessions: 8,
        windows: 16,
        links: 16,
        panes: 128,
        panes_per_window: 128,
        queue_depth: 64,
    };
    CommandContext::with_standalone(
        limits,
        &EngineStartup::default(),
        1_700_000_000_000,
        |ctx| {
            let sid = ctx.state_mut().allocate_session_id().unwrap();
            let wid = ctx.state_mut().allocate_window_id().unwrap();
            let first_pane = ctx.state_mut().allocate_pane_id().unwrap();
            ctx.state_mut()
                .commit_new_session(NewSessionSpec {
                    id: sid,
                    name: b"bench".to_vec(),
                    window_id: wid,
                    window_name: b"main".to_vec(),
                    pane_id: first_pane,
                    pid: 1_000,
                    width: 512,
                    height: 512,
                    now_ms: 1_700_000_000_000,
                })
                .unwrap();
            let mut panes = Vec::with_capacity(PANE_COUNT as usize);
            let mut queue = VecDeque::with_capacity(PANE_COUNT as usize);
            panes.push(first_pane);
            queue.push_back(first_pane);
            for step in 1..PANE_COUNT {
                let target_pane = queue.pop_front().unwrap();
                let axis = if step.ilog2().is_multiple_of(2) {
                    SplitAxis::LeftRight
                } else {
                    SplitAxis::TopBottom
                };
                let pane_id = ctx.state_mut().allocate_pane_id().unwrap();
                ctx.state_mut()
                    .commit_split_pane(SplitPaneSpec {
                        window: wid,
                        target_pane,
                        axis,
                        new_pane: pane_id,
                        pid: 1_000 + step,
                        detach: DetachMode::Detached,
                    })
                    .unwrap();
                panes.push(pane_id);
                queue.push_back(target_pane);
                queue.push_back(pane_id);
            }
            ctx.sync_stores();

            let first_rect = ctx.state().pane(first_pane).unwrap().rect;
            let expected_first = format!(
                "0: [{}x{}] [history 0/2000, 0 bytes] %0 (active)",
                first_rect.width, first_rect.height
            );
            let mut out = Vec::with_capacity(256);
            let warmup_target = FormatTarget {
                session: Some(sid),
                window_index: Some(0),
                window: Some(wid),
                pane: Some(panes[PANE_COUNT as usize - 1]),
                ..FormatTarget::empty()
            };
            ctx.expand_format_into(LIST_PANES_DEFAULT_FORMAT, warmup_target, &mut out)
                .unwrap();
            assert!(!out.is_empty());

            let region = Region::new(GLOBAL);
            for _ in 0..PASSES {
                for &pane_id in &panes {
                    out.clear();
                    let target = FormatTarget {
                        session: Some(sid),
                        window_index: Some(0),
                        window: Some(wid),
                        pane: Some(pane_id),
                        ..FormatTarget::empty()
                    };
                    ctx.expand_format_into(LIST_PANES_DEFAULT_FORMAT, target, &mut out)
                        .unwrap();
                    if pane_id.raw() == 0 {
                        assert_eq!(out, expected_first.as_bytes());
                    }
                }
            }
            let stats = region.change();
            assert_eq!(stats.allocations, 0);
            assert_eq!(stats.reallocations, 0);
            assert_eq!(stats.deallocations, 0);
        },
    )
    .unwrap();
}
