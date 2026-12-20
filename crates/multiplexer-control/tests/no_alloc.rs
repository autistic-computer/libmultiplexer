use std::alloc::System;

use multiplexer_control::{
    CommandNumber, CommandSource, ControlText, Guard, GuardKind, GuardTime, LayoutRecipient,
    Notification, PaneId, SessionId, SessionRecipient, SubscriptionTarget, WindowId, WindowLink,
    encode_output, write_extended_output_header, write_extended_output_line, write_guard,
    write_notification, write_output_header, write_output_line,
};
use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

#[global_allocator]
static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

#[test]
fn encoding_and_line_writers_perform_zero_allocations() {
    const INPUT_BYTES: usize = 1024 * 1024;
    const BUFFER_BYTES: usize = 64 * 1024;

    let input: Vec<u8> = (0..INPUT_BYTES)
        .map(|index| u8::try_from(index & 0xff).expect("masked byte fits in u8"))
        .collect();
    let mut scratch = vec![0u8; BUFFER_BYTES].into_boxed_slice();

    let region = Region::new(GLOBAL);

    let header_len =
        write_output_header(PaneId::new(42), &mut scratch).expect("64 KiB holds %output header");
    assert_eq!(&scratch[..header_len], b"%output %42 ");

    let ext_len = write_extended_output_header(PaneId::new(42), 1234, &mut scratch)
        .expect("64 KiB holds %extended-output header");
    assert_eq!(&scratch[..ext_len], b"%extended-output %42 1234 : ");

    let line_len = write_output_line(PaneId::new(42), &input[..4096], &mut scratch)
        .expect("64 KiB holds 4 KiB %output line");
    assert_eq!(scratch[line_len - 1], b'\n');

    let ext_line_len =
        write_extended_output_line(PaneId::new(42), 1234, &input[..4096], &mut scratch)
            .expect("64 KiB holds 4 KiB %extended-output line");
    assert_eq!(scratch[ext_line_len - 1], b'\n');

    let guard_len = write_guard(
        &Guard {
            kind: GuardKind::Begin,
            time: GuardTime::new(1_363_006_971),
            number: CommandNumber::new(2),
            source: CommandSource::Control,
        },
        &mut scratch,
    )
    .expect("64 KiB holds guard line");
    assert_eq!(&scratch[..guard_len], b"%begin 1363006971 2 1\n");

    let notifications = [
        Notification::WindowRenamed {
            window: WindowId::new(7),
            name: ControlText::try_new(b"editor").expect("no NUL"),
            recipient: WindowLink::Linked,
        },
        Notification::LayoutChange {
            window: WindowId::new(2),
            layout: ControlText::try_new(b"525e,80x24,0,0{40x24,0,0,0,39x24,41,0,1}")
                .expect("no NUL"),
            visible_layout: ControlText::try_new(b"bb62,80x24,0,0,0").expect("no NUL"),
            recipient: LayoutRecipient::Linked {
                flags: ControlText::try_new(b"*Z").expect("no NUL"),
            },
        },
        Notification::LayoutChange {
            window: WindowId::new(2),
            layout: ControlText::try_new(b"525e,80x24,0,0{40x24,0,0,0,39x24,41,0,1}")
                .expect("no NUL"),
            visible_layout: ControlText::try_new(b"bb62,80x24,0,0,0").expect("no NUL"),
            recipient: LayoutRecipient::Unlinked,
        },
        Notification::SessionChanged {
            session: SessionId::new(2),
            name: ControlText::try_new(b"dev").expect("no NUL"),
            recipient: SessionRecipient::OtherClient {
                client: ControlText::try_new(b"/dev/ttys001").expect("no NUL"),
            },
        },
        Notification::SubscriptionChanged {
            name: ControlText::try_new(b"sub").expect("no NUL"),
            target: SubscriptionTarget::Pane {
                session: SessionId::new(1),
                window: WindowId::new(2),
                window_index: 3,
                pane: PaneId::new(4),
            },
            value: ControlText::try_new(b"value").expect("no NUL"),
        },
        Notification::Message {
            text: ControlText::try_new(b"a\rb\x1b\xc3\xa9\xff").expect("no NUL"),
        },
        Notification::Exit {
            reason: Some(ControlText::try_new(b"too far behind").expect("no NUL")),
        },
    ];
    for notification in &notifications {
        let result = write_notification(notification, &mut scratch)
            .expect("64 KiB holds every notification");
        if let Some(len) = result {
            assert_eq!(scratch[len - 1], b'\n');
        }
    }

    let mut remaining = input.as_slice();
    let mut total_written = 0usize;
    while !remaining.is_empty() {
        let counts = encode_output(remaining, &mut scratch);
        assert!(counts.consumed > 0);
        total_written += counts.written;
        remaining = &remaining[counts.consumed..];
    }

    let stats = region.change();
    assert_eq!(stats.allocations, 0);
    assert_eq!(stats.reallocations, 0);
    assert_eq!(stats.deallocations, 0);

    let expected_written = INPUT_BYTES.div_euclid(256) * (33 * 4 + (256 - 33));
    assert_eq!(total_written, expected_written);
}
