use multiplexer_control::{
    BufferTooSmall, CommandNumber, CommandSource, ControlText, DecodeError, EncodeCounts,
    GUARD_LINE_LEN_MAX, Guard, GuardKind, GuardTime, InteriorNulError, LayoutRecipient,
    Notification, PaneId, SessionId, SessionRecipient, SubscriptionTarget, WindowId, WindowLink,
    decode_output, decode_output_into, encode_output, write_extended_output_header,
    write_extended_output_line, write_guard, write_notification, write_output_header,
    write_output_line,
};

fn text(bytes: &[u8]) -> ControlText<'_> {
    ControlText::try_new(bytes).unwrap()
}

fn render_notification(notification: &Notification<'_>) -> Option<Vec<u8>> {
    let mut buf = [0u8; 512];
    write_notification(notification, &mut buf)
        .unwrap()
        .map(|len| buf[..len].to_vec())
}

fn render_guard(guard: &Guard) -> Vec<u8> {
    let mut buf = [0u8; GUARD_LINE_LEN_MAX];
    let len = write_guard(guard, &mut buf).unwrap();
    buf[..len].to_vec()
}

#[test]
fn guards_match_tmux_format_and_bounds() {
    assert_eq!(
        render_guard(&Guard {
            kind: GuardKind::Begin,
            time: GuardTime::new(1_363_006_971),
            number: CommandNumber::new(2),
            source: CommandSource::Control,
        }),
        b"%begin 1363006971 2 1\n"
    );
    assert_eq!(
        render_guard(&Guard {
            kind: GuardKind::End,
            time: GuardTime::new(0),
            number: CommandNumber::new(0),
            source: CommandSource::Other,
        }),
        b"%end 0 0 0\n"
    );
    assert_eq!(
        render_guard(&Guard {
            kind: GuardKind::Error,
            time: GuardTime::new(i64::MAX),
            number: CommandNumber::new(u32::MAX),
            source: CommandSource::Control,
        }),
        b"%error 9223372036854775807 4294967295 1\n"
    );
    assert_eq!(
        render_guard(&Guard {
            kind: GuardKind::Error,
            time: GuardTime::new(i64::MIN),
            number: CommandNumber::new(u32::MAX),
            source: CommandSource::Control,
        }),
        b"%error -9223372036854775808 4294967295 1\n"
    );
    assert_eq!(
        GuardTime::try_from(u64::try_from(i64::MAX).unwrap()),
        Ok(GuardTime::new(i64::MAX))
    );
    assert!(GuardTime::try_from(u64::MAX).is_err());

    let guard = Guard {
        kind: GuardKind::Begin,
        time: GuardTime::new(1_363_006_971),
        number: CommandNumber::new(2),
        source: CommandSource::Control,
    };
    let mut short = [0xee; 21];
    assert_eq!(
        write_guard(&guard, &mut short),
        Err(BufferTooSmall {
            required: 22,
            available: 21,
        })
    );
    assert_eq!(short, [0xee; 21]);
}

#[test]
fn every_notification_matches_tmux_format() {
    let cases: &[(Notification<'_>, Option<&[u8]>)] = &[
        (
            Notification::WindowAdd {
                window: WindowId::new(3),
                recipient: WindowLink::Linked,
            },
            Some(b"%window-add @3\n"),
        ),
        (
            Notification::WindowAdd {
                window: WindowId::new(4),
                recipient: WindowLink::Unlinked,
            },
            Some(b"%unlinked-window-add @4\n"),
        ),
        (
            Notification::WindowClose {
                window: WindowId::new(5),
                recipient: WindowLink::Linked,
            },
            Some(b"%window-close @5\n"),
        ),
        (
            Notification::WindowClose {
                window: WindowId::new(6),
                recipient: WindowLink::Unlinked,
            },
            Some(b"%unlinked-window-close @6\n"),
        ),
        (
            Notification::WindowRenamed {
                window: WindowId::new(7),
                name: text(b"edit \xff"),
                recipient: WindowLink::Linked,
            },
            Some(b"%window-renamed @7 edit \xff\n"),
        ),
        (
            Notification::WindowRenamed {
                window: WindowId::new(8),
                name: text(b"other"),
                recipient: WindowLink::Unlinked,
            },
            Some(b"%unlinked-window-renamed @8 other\n"),
        ),
        (
            Notification::WindowPaneChanged {
                window: WindowId::new(1),
                pane: PaneId::new(9),
            },
            Some(b"%window-pane-changed @1 %9\n"),
        ),
        (
            Notification::LayoutChange {
                window: WindowId::new(2),
                layout: text(b"525e,80x24,0,0{40x24,0,0,0,39x24,41,0,1}"),
                visible_layout: text(b"bb62,80x24,0,0,0"),
                recipient: LayoutRecipient::Linked { flags: text(b"*Z") },
            },
            Some(
                b"%layout-change @2 525e,80x24,0,0{40x24,0,0,0,39x24,41,0,1} bb62,80x24,0,0,0 *Z\n",
            ),
        ),
        (
            Notification::LayoutChange {
                window: WindowId::new(2),
                layout: text(b"a4fe,80x24,0,0[80x12,0,0,0,80x11,0,13,1]"),
                visible_layout: text(b"c65d,80x24,0,0,1"),
                recipient: LayoutRecipient::Linked { flags: text(b"") },
            },
            Some(b"%layout-change @2 a4fe,80x24,0,0[80x12,0,0,0,80x11,0,13,1] c65d,80x24,0,0,1 \n"),
        ),
        (
            Notification::LayoutChange {
                window: WindowId::new(2),
                layout: text(b"525e,80x24,0,0{40x24,0,0,0,39x24,41,0,1}"),
                visible_layout: text(b"bb62,80x24,0,0,0"),
                recipient: LayoutRecipient::Unlinked,
            },
            None,
        ),
        (
            Notification::PaneModeChanged {
                pane: PaneId::new(11),
            },
            Some(b"%pane-mode-changed %11\n"),
        ),
        (
            Notification::SessionChanged {
                session: SessionId::new(0),
                name: text(b"main"),
                recipient: SessionRecipient::SwitchedClient,
            },
            Some(b"%session-changed $0 main\n"),
        ),
        (
            Notification::SessionChanged {
                session: SessionId::new(2),
                name: text(b"dev"),
                recipient: SessionRecipient::OtherClient {
                    client: text(b"/dev/ttys001"),
                },
            },
            Some(b"%client-session-changed /dev/ttys001 $2 dev\n"),
        ),
        (
            Notification::SessionRenamed {
                session: SessionId::new(12),
                name: text(b"work"),
            },
            Some(b"%session-renamed $12 work\n"),
        ),
        (Notification::SessionsChanged, Some(b"%sessions-changed\n")),
        (
            Notification::SessionWindowChanged {
                session: SessionId::new(1),
                window: WindowId::new(14),
            },
            Some(b"%session-window-changed $1 @14\n"),
        ),
        (
            Notification::ClientDetached {
                client: text(b"/dev/ttys002"),
            },
            Some(b"%client-detached /dev/ttys002\n"),
        ),
        (
            Notification::PasteBufferChanged {
                name: text(b"buffer0"),
            },
            Some(b"%paste-buffer-changed buffer0\n"),
        ),
        (
            Notification::PasteBufferDeleted {
                name: text(b"clip"),
            },
            Some(b"%paste-buffer-deleted clip\n"),
        ),
        (
            Notification::SubscriptionChanged {
                name: text(b"sub_s"),
                target: SubscriptionTarget::Session {
                    session: SessionId::new(0),
                },
                value: text(b"main"),
            },
            Some(b"%subscription-changed sub_s $0 - - - : main\n"),
        ),
        (
            Notification::SubscriptionChanged {
                name: text(b"sub_w"),
                target: SubscriptionTarget::Window {
                    session: SessionId::new(1),
                    window: WindowId::new(2),
                    window_index: 3,
                },
                value: text(b"win"),
            },
            Some(b"%subscription-changed sub_w $1 @2 3 - : win\n"),
        ),
        (
            Notification::SubscriptionChanged {
                name: text(b"sub_p"),
                target: SubscriptionTarget::Pane {
                    session: SessionId::new(1),
                    window: WindowId::new(2),
                    window_index: 3,
                    pane: PaneId::new(4),
                },
                value: text(b"val : ok"),
            },
            Some(b"%subscription-changed sub_p $1 @2 3 %4 : val : ok\n"),
        ),
        (
            Notification::Pause {
                pane: PaneId::new(15),
            },
            Some(b"%pause %15\n"),
        ),
        (
            Notification::Continue {
                pane: PaneId::new(15),
            },
            Some(b"%continue %15\n"),
        ),
        (
            Notification::ConfigError {
                message: text(b"/etc/tmux.conf:1: unknown command: bogus"),
            },
            Some(b"%config-error /etc/tmux.conf:1: unknown command: bogus\n"),
        ),
        (
            Notification::Message {
                text: text(b"hello"),
            },
            Some(b"%message hello\n"),
        ),
        (Notification::Exit { reason: None }, Some(b"%exit\n")),
        (
            Notification::Exit {
                reason: Some(text(b"too far behind")),
            },
            Some(b"%exit too far behind\n"),
        ),
    ];

    for (notification, expected) in cases {
        assert_eq!(render_notification(notification).as_deref(), *expected);
    }

    let mut empty = [];
    assert_eq!(
        write_notification(
            &Notification::LayoutChange {
                window: WindowId::new(2),
                layout: text(b"525e,80x24,0,0{40x24,0,0,0,39x24,41,0,1}"),
                visible_layout: text(b"bb62,80x24,0,0,0"),
                recipient: LayoutRecipient::Unlinked,
            },
            &mut empty,
        ),
        Ok(None)
    );
}

#[test]
fn message_escaping_and_text_nul_rejection() {
    assert_eq!(
        render_notification(&Notification::Message {
            text: text(b"a\rb"),
        })
        .as_deref(),
        Some(b"%message a\\rb\n".as_slice())
    );
    assert_eq!(
        render_notification(&Notification::Message {
            text: text(b"\x01\x06\x07\x08\t\n\x0b\x0c\r\x0e\x1b\x1f \\~\x7f"),
        })
        .as_deref(),
        Some(b"%message \\001\\006\\a\\b\t\n\\v\\f\\r\\016\\033\\037 \\~\\177\n".as_slice())
    );
    assert_eq!(
        render_notification(&Notification::Message {
            text: text(b"\xc3\xa9\xe2\x82\xac\xf0\x9f\x98\x80\xc2\x80\x80\xff\xe2\x82\xe2\x82\xac"),
        })
        .as_deref(),
        Some(b"%message \xc3\xa9\xe2\x82\xac\xf0\x9f\x98\x80\xc2\x80\\200\\377\\342\\202\xe2\x82\xac\n".as_slice())
    );

    let msg = Notification::Message {
        text: text(b"a\rb"),
    };
    let mut short = [0xee; 13];
    assert_eq!(
        write_notification(&msg, &mut short),
        Err(BufferTooSmall {
            required: 14,
            available: 13,
        })
    );
    assert_eq!(short, [0xee; 13]);

    assert_eq!(
        ControlText::try_new(b"\0"),
        Err(InteriorNulError { offset: 0 })
    );
    assert_eq!(
        ControlText::try_new(b"a\0b"),
        Err(InteriorNulError { offset: 1 })
    );
    assert_eq!(
        ControlText::try_new(b"abc\0"),
        Err(InteriorNulError { offset: 3 })
    );
    assert_eq!(
        ControlText::try_from("a\0b"),
        Err(InteriorNulError { offset: 1 })
    );
    assert_eq!(ControlText::try_new(b"").unwrap().as_bytes(), b"");
}

#[test]
fn output_escaping_table_and_lines() {
    let table: &[(&[u8], &[u8])] = &[
        (b"", b""),
        (b"hello world ~!@#$%^&*()", b"hello world ~!@#$%^&*()"),
        (b" [abc] ", b" [abc] "),
        (b"\\", b"\\134"),
        (b"\x00", b"\\000"),
        (
            b"\x07\x08\t\n\x0b\x0c\r",
            b"\\007\\010\\011\\012\\013\\014\\015",
        ),
        (b"\x1b[31mhi\x1b[0m\r\n", b"\\033[31mhi\\033[0m\\015\\012"),
        (b"\x1f ", b"\\037 "),
        (b"\x7f", b"\x7f"),
        (b"\x80\x81\xc2\xa0\xfe\xff", b"\x80\x81\xc2\xa0\xfe\xff"),
        (
            b"a\\b\r\n\x00\x1f \x7f\x80\xff",
            b"a\\134b\\015\\012\\000\\037 \x7f\x80\xff",
        ),
    ];

    for &(input, expected) in table {
        let mut buf = vec![0xaa; input.len() * 4 + 8];
        let counts = encode_output(input, &mut buf);
        assert_eq!(
            counts,
            EncodeCounts {
                consumed: input.len(),
                written: expected.len(),
            }
        );
        assert_eq!(&buf[..counts.written], expected);
    }

    let mut line = [0u8; 64];
    let len = write_output_line(PaneId::new(7), b"x", &mut line).unwrap();
    assert_eq!(&line[..len], b"%output %7 x\n");

    let len = write_output_line(PaneId::new(7), b"ok\r\n\\", &mut line).unwrap();
    assert_eq!(&line[..len], b"%output %7 ok\\015\\012\\134\n");

    let mut exact = [0xee; 26];
    assert_eq!(
        write_output_line(PaneId::new(7), b"ok\r\n\\", &mut exact),
        Ok(26)
    );
    assert_eq!(&exact, b"%output %7 ok\\015\\012\\134\n");

    let mut too_small = [0xee; 25];
    assert_eq!(
        write_output_line(PaneId::new(7), b"ok\r\n\\", &mut too_small),
        Err(BufferTooSmall {
            required: 26,
            available: 25,
        })
    );
    assert_eq!(too_small, [0xee; 25]);

    let len = write_extended_output_line(PaneId::new(7), 250, b"hi\n", &mut line).unwrap();
    assert_eq!(&line[..len], b"%extended-output %7 250 : hi\\012\n");

    let mut ext_too_small = [0xee; 32];
    assert_eq!(
        write_extended_output_line(PaneId::new(7), 250, b"hi\n", &mut ext_too_small),
        Err(BufferTooSmall {
            required: 33,
            available: 32,
        })
    );
    assert_eq!(ext_too_small, [0xee; 32]);

    let mut small = [0xee; 5];
    assert_eq!(
        write_output_header(PaneId::new(7), &mut small),
        Err(BufferTooSmall {
            required: 11,
            available: 5,
        })
    );
    assert_eq!(small, [0xee; 5]);

    let mut hdr = [0u8; 11];
    assert_eq!(write_output_header(PaneId::new(7), &mut hdr), Ok(11));
    assert_eq!(&hdr, b"%output %7 ");

    let mut ext = [0xee; 25];
    assert_eq!(
        write_extended_output_header(PaneId::new(7), 250, &mut ext),
        Err(BufferTooSmall {
            required: 26,
            available: 25,
        })
    );
    assert_eq!(ext, [0xee; 25]);

    let mut ext_ok = [0u8; 26];
    assert_eq!(
        write_extended_output_header(PaneId::new(7), 250, &mut ext_ok),
        Ok(26)
    );
    assert_eq!(&ext_ok, b"%extended-output %7 250 : ");
}

#[test]
fn output_encoder_buffer_boundaries() {
    let mut exact_plain = [0xee; 4];
    assert_eq!(
        encode_output(b"abcd", &mut exact_plain),
        EncodeCounts {
            consumed: 4,
            written: 4,
        }
    );
    assert_eq!(&exact_plain, b"abcd");

    let mut exact_escape = [0xee; 5];
    assert_eq!(
        encode_output(b"a\n", &mut exact_escape),
        EncodeCounts {
            consumed: 2,
            written: 5,
        }
    );
    assert_eq!(&exact_escape, b"a\\012");

    let mut short_by_one_byte = [0xee; 3];
    assert_eq!(
        encode_output(b"abcd", &mut short_by_one_byte),
        EncodeCounts {
            consumed: 3,
            written: 3,
        }
    );
    assert_eq!(&short_by_one_byte, b"abc");

    for free in 1..=3 {
        let mut short_escape = vec![0xee; 1 + free];
        assert_eq!(
            encode_output(b"a\nb", &mut short_escape),
            EncodeCounts {
                consumed: 1,
                written: 1,
            }
        );
        assert_eq!(short_escape[0], b'a');
        assert!(short_escape[1..].iter().all(|&b| b == 0xee));
    }

    let mut tiny = [0xee; 3];
    assert_eq!(
        encode_output(b"\n", &mut tiny),
        EncodeCounts {
            consumed: 0,
            written: 0,
        }
    );
    assert_eq!(tiny, [0xee; 3]);

    let mut empty = [];
    assert_eq!(
        encode_output(b"abc", &mut empty),
        EncodeCounts {
            consumed: 0,
            written: 0,
        }
    );
}

#[test]
fn round_trip_all_256_bytes_and_decode_errors() {
    let all_bytes: Vec<u8> = (0u8..=u8::MAX).collect();

    let mut streamed = Vec::new();
    let mut scratch = [0u8; 7];
    let mut rest = all_bytes.as_slice();
    while !rest.is_empty() {
        let counts = encode_output(rest, &mut scratch);
        assert!(counts.consumed > 0);
        streamed.extend_from_slice(&scratch[..counts.written]);
        rest = &rest[counts.consumed..];
    }

    let mut direct = vec![0u8; all_bytes.len() * 4];
    let counts = encode_output(&all_bytes, &mut direct);
    assert_eq!(counts.consumed, all_bytes.len());
    direct.truncate(counts.written);
    assert_eq!(streamed, direct);
    assert_eq!(streamed.len(), 33 * 4 + (256 - 33));
    assert_eq!(decode_output(&streamed), Ok(all_bytes));

    for byte in 0u8..=u8::MAX {
        let mut out = [0u8; 4];
        let c = encode_output(&[byte], &mut out);
        assert_eq!(c.consumed, 1);
        if byte < b' ' || byte == b'\\' {
            assert_eq!(c.written, 4);
            assert_eq!(out, format!("\\{byte:03o}").as_bytes());
        } else {
            assert_eq!(c.written, 1);
            assert_eq!(out[0], byte);
        }
        assert_eq!(decode_output(&out[..c.written]), Ok(vec![byte]));
    }

    assert_eq!(
        decode_output(b"\\000\\037\\134\\177\\200\\377"),
        Ok(vec![0x00, 0x1f, b'\\', 0x7f, 0x80, 0xff])
    );

    assert_eq!(
        decode_output(b"abc\\"),
        Err(DecodeError::TruncatedEscape { offset: 3 })
    );
    assert_eq!(
        decode_output(b"\\01"),
        Err(DecodeError::TruncatedEscape { offset: 0 })
    );
    assert_eq!(
        decode_output(b"x\\080"),
        Err(DecodeError::InvalidOctalEscape {
            offset: 1,
            digits: *b"080",
        })
    );
    assert_eq!(
        decode_output(b"\\400"),
        Err(DecodeError::OctalOutOfRange {
            offset: 0,
            digits: *b"400",
        })
    );

    let mut existing = b"keep".to_vec();
    assert_eq!(
        decode_output_into(b"partial\\777", &mut existing),
        Err(DecodeError::OctalOutOfRange {
            offset: 7,
            digits: *b"777",
        })
    );
    assert_eq!(existing, b"keep");
}
