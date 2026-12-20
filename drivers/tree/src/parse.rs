use multiplexer_modes::tree::{
    Align, ChooserKind, CustomizeEnvironment, CustomizeItem, CustomizeKeyField, CustomizeOption,
    CustomizeOptionKind, CustomizeScope, CustomizeSection, CustomizeTarget, DrawAsParent,
    ExpandState, InitialMark, ItemId, ItemInput, ItemPayload, PreviewMode, PreviewView,
    PromptAccept, ShortcutKeys, SortDirection, SortKeys, SortOrder, TagPolicy, TreeConfig,
    TreeItem, TreeScope,
};
use multiplexer_text::key::{KeyCode, KeyParse};

pub(crate) enum Step {
    Key(KeyCode),
    Prompt(Vec<u8>),
    PromptCancel,
    Rebuild(Vec<ItemInput>),
    Unfiltered(Vec<ItemInput>),
    Resize(u32, u32),
    Snapshot,
}

pub(crate) struct CaseInput {
    pub(crate) config: TreeConfig,
    pub(crate) mark: Option<InitialMark>,
    pub(crate) items: Vec<ItemInput>,
    pub(crate) unfiltered_items: Option<Vec<ItemInput>>,
    pub(crate) steps: Vec<Step>,
}

struct ParserState {
    kind: ChooserKind,
    width: u32,
    height: u32,
    sort_order: Option<SortOrder>,
    sort_direction: SortDirection,
    preview: PreviewMode,
    preview_view: PreviewView,
    shortcut_keys: ShortcutKeys,
    auto_accept: PromptAccept,
    customize_target: Option<CustomizeTarget>,
    command: Option<Vec<u8>>,
    filter: Option<Vec<u8>>,
    mark: Option<InitialMark>,
    items: Vec<ItemInput>,
    unfiltered_items: Option<Vec<ItemInput>>,
    steps: Vec<Step>,
    block: Option<(BlockKind, Vec<ItemInput>)>,
}

enum BlockKind {
    Rebuild,
    Unfiltered,
}

impl ParserState {
    fn new() -> Self {
        Self {
            kind: ChooserKind::Tree(TreeScope::Panes),
            width: 80,
            height: 23,
            sort_order: None,
            sort_direction: SortDirection::Normal,
            preview: PreviewMode::Normal,
            preview_view: PreviewView::Preview,
            shortcut_keys: ShortcutKeys::Default,
            auto_accept: PromptAccept::Ask,
            customize_target: None,
            command: None,
            filter: None,
            mark: None,
            items: Vec::new(),
            unfiltered_items: None,
            steps: Vec::new(),
            block: None,
        }
    }
}

pub(crate) fn parse_case(lines: &[String]) -> Result<CaseInput, String> {
    let mut st = ParserState::new();
    for (idx, raw) in lines.iter().enumerate() {
        let lineno = idx + 1;
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        parse_line(&mut st, line).map_err(|err| format!("line {lineno}: {err}"))?;
    }
    if st.block.is_some() {
        return Err("unclosed rebuild/unfiltered block".to_owned());
    }
    let config = TreeConfig {
        kind: st.kind,
        command: st.command,
        sort_order: st.sort_order,
        sort_direction: st.sort_direction,
        filter: st.filter,
        preview: st.preview,
        preview_view: st.preview_view,
        shortcut_keys: st.shortcut_keys,
        auto_accept_prompts: st.auto_accept,
        customize_target: st.customize_target,
        width: st.width,
        height: st.height,
    };
    Ok(CaseInput {
        config,
        mark: st.mark,
        items: st.items,
        unfiltered_items: st.unfiltered_items,
        steps: st.steps,
    })
}

fn parse_line(st: &mut ParserState, line: &str) -> Result<(), String> {
    let fields: Vec<&str> = line.split('\t').collect();
    let Some(&cmd) = fields.first() else {
        return Ok(());
    };
    if let Some((kind, items)) = &mut st.block {
        return match cmd {
            "item" => {
                items.push(parse_item(&fields[1..])?);
                Ok(())
            }
            "rebuild_end" if matches!(kind, BlockKind::Rebuild) => {
                let (_, collected) = st.block.take().ok_or("missing block")?;
                st.steps.push(Step::Rebuild(collected));
                Ok(())
            }
            "unfiltered_end" if matches!(kind, BlockKind::Unfiltered) => {
                let (_, collected) = st.block.take().ok_or("missing block")?;
                st.steps.push(Step::Unfiltered(collected));
                Ok(())
            }
            _ => Err(format!("unexpected directive inside block: {cmd}")),
        };
    }
    parse_top_directive(st, cmd, &fields[1..])
}

fn parse_top_directive(st: &mut ParserState, cmd: &str, args: &[&str]) -> Result<(), String> {
    match cmd {
        "chooser" => st.kind = parse_chooser(require(args, 0)?)?,
        "size" => {
            st.width = parse_u32(require(args, 0)?)?;
            st.height = parse_u32(require(args, 1)?)?;
        }
        "sort" => {
            let order_str = require(args, 0)?;
            st.sort_order = if order_str == "none" {
                None
            } else {
                Some(
                    SortOrder::parse(order_str.as_bytes())
                        .ok_or_else(|| format!("invalid sort order: {order_str}"))?,
                )
            };
            st.sort_direction = match require(args, 1)? {
                "normal" => SortDirection::Normal,
                "reversed" => SortDirection::Reversed,
                other => return Err(format!("invalid sort direction: {other}")),
            };
        }
        "preview" => st.preview = parse_preview(require(args, 0)?)?,
        "view" => st.preview_view = parse_view(require(args, 0)?)?,
        "keys_mode" => st.shortcut_keys = parse_keys_mode(require(args, 0)?)?,
        "auto_accept" => st.auto_accept = parse_auto_accept(require(args, 0)?)?,
        "customize_target" => {
            st.customize_target = Some(CustomizeTarget {
                session_name: decode_hex(require(args, 0)?)?,
                window_index: parse_u32(require(args, 1)?)?,
                pane_index: parse_u32(require(args, 2)?)?,
            });
        }
        "command" => st.command = Some(decode_hex(require(args, 0)?)?),
        "filter" => st.filter = Some(decode_hex(require(args, 0)?)?),
        "mark" => st.mark = Some(parse_mark(args)?),
        "item" => st.items.push(parse_item(args)?),
        "unfiltered_item" => {
            st.unfiltered_items
                .get_or_insert_with(Vec::new)
                .push(parse_item(args)?);
        }
        "key" => st.steps.push(Step::Key(parse_key_name(require(args, 0)?)?)),
        "prompt" => st.steps.push(Step::Prompt(decode_hex(require(args, 0)?)?)),
        "prompt_cancel" => st.steps.push(Step::PromptCancel),
        "rebuild_begin" => st.block = Some((BlockKind::Rebuild, Vec::new())),
        "unfiltered_begin" => st.block = Some((BlockKind::Unfiltered, Vec::new())),
        "resize" => st.steps.push(Step::Resize(
            parse_u32(require(args, 0)?)?,
            parse_u32(require(args, 1)?)?,
        )),
        "snapshot" => st.steps.push(Step::Snapshot),
        _ => return Err(format!("unknown directive: {cmd}")),
    }
    Ok(())
}

fn parse_chooser(s: &str) -> Result<ChooserKind, String> {
    match s {
        "tree-panes" => Ok(ChooserKind::Tree(TreeScope::Panes)),
        "tree-windows" => Ok(ChooserKind::Tree(TreeScope::Windows)),
        "tree-sessions" => Ok(ChooserKind::Tree(TreeScope::Sessions)),
        "buffer" => Ok(ChooserKind::Buffer),
        "client" => Ok(ChooserKind::Client),
        "customize" => Ok(ChooserKind::Customize),
        _ => Err(format!("unknown chooser: {s}")),
    }
}

fn parse_preview(s: &str) -> Result<PreviewMode, String> {
    match s {
        "off" => Ok(PreviewMode::Off),
        "normal" => Ok(PreviewMode::Normal),
        "big" => Ok(PreviewMode::Big),
        _ => Err(format!("unknown preview mode: {s}")),
    }
}

fn parse_view(s: &str) -> Result<PreviewView, String> {
    match s {
        "preview" => Ok(PreviewView::Preview),
        "info" => Ok(PreviewView::Info),
        _ => Err(format!("unknown preview view: {s}")),
    }
}

fn parse_keys_mode(s: &str) -> Result<ShortcutKeys, String> {
    match s {
        "default" => Ok(ShortcutKeys::Default),
        "none" => Ok(ShortcutKeys::None),
        _ => Err(format!("unknown keys mode: {s}")),
    }
}

fn parse_auto_accept(s: &str) -> Result<PromptAccept, String> {
    match s {
        "0" => Ok(PromptAccept::Ask),
        "1" => Ok(PromptAccept::AutoAccept),
        _ => Err(format!("unknown auto_accept: {s}")),
    }
}

fn parse_mark(args: &[&str]) -> Result<InitialMark, String> {
    match require(args, 0)? {
        "first" => Ok(InitialMark::First),
        "item" => Ok(InitialMark::Item(ItemId::new(parse_u64(require(
            args, 1,
        )?)?))),
        "tree" => Ok(InitialMark::TreeStart {
            session: ItemId::new(parse_u64(require(args, 1)?)?),
            window: ItemId::new(parse_u64(require(args, 2)?)?),
            pane: ItemId::new(parse_u64(require(args, 3)?)?),
            window_pane_count: parse_u32(require(args, 4)?)?,
        }),
        other => Err(format!("unknown mark kind: {other}")),
    }
}

fn parse_item(args: &[&str]) -> Result<ItemInput, String> {
    let id = ItemId::new(parse_u64(require(args, 0)?)?);
    let parent_raw = require(args, 1)?;
    let parent = if parent_raw == "-" {
        None
    } else {
        Some(ItemId::new(parse_u64(parent_raw)?))
    };
    let name = decode_hex(require(args, 2)?)?;
    let text_raw = require(args, 3)?;
    let text = if text_raw == "-" {
        None
    } else {
        Some(decode_hex(text_raw)?)
    };
    let tag_policy = match require(args, 4)? {
        "allow" => TagPolicy::Allowed,
        "deny" => TagPolicy::Disabled,
        other => return Err(format!("invalid tag policy: {other}")),
    };
    let align = match require(args, 5)? {
        "auto" => None,
        "none" => Some(Align::None),
        "left" => Some(Align::Left),
        "right" => Some(Align::Right),
        other => return Err(format!("invalid align: {other}")),
    };
    let draw_as_parent = match require(args, 6)? {
        "0" => DrawAsParent::SelfItem,
        "1" => DrawAsParent::Parent,
        other => return Err(format!("invalid draw_as_parent: {other}")),
    };
    let initial_expanded = match require(args, 7)? {
        "auto" => None,
        "0" => Some(ExpandState::Collapsed),
        "1" => Some(ExpandState::Expanded),
        other => return Err(format!("invalid expanded: {other}")),
    };
    let search_raw = require(args, 8)?;
    let search_text = if search_raw == "-" {
        Vec::new()
    } else {
        search_raw
            .split(',')
            .map(decode_hex)
            .collect::<Result<Vec<_>, _>>()?
    };
    let sort_keys = parse_sort_keys(require(args, 9)?)?;
    let payload = parse_payload(require(args, 10)?)?;
    Ok(ItemInput {
        id,
        parent,
        name,
        text,
        search_text,
        tag_policy,
        initial_expanded,
        align,
        draw_as_parent,
        shortcut: None,
        sort_keys,
        payload,
    })
}

fn parse_sort_keys(spec: &str) -> Result<SortKeys, String> {
    let parts: Vec<&str> = spec.split(':').collect();
    match require(&parts, 0)? {
        "none" => Ok(SortKeys::None),
        "session" => Ok(SortKeys::Session {
            id: parse_u32(require(&parts, 1)?)?,
            creation: parse_u64(require(&parts, 2)?)?,
            activity: parse_u64(require(&parts, 3)?)?,
            name: decode_hex(require(&parts, 4)?)?,
        }),
        "window" => Ok(SortKeys::Window {
            index: parse_u32(require(&parts, 1)?)?,
            creation: parse_u64(require(&parts, 2)?)?,
            activity: parse_u64(require(&parts, 3)?)?,
            width: parse_u32(require(&parts, 4)?)?,
            height: parse_u32(require(&parts, 5)?)?,
            name: decode_hex(require(&parts, 6)?)?,
        }),
        "pane" => Ok(SortKeys::Pane {
            index: parse_u32(require(&parts, 1)?)?,
            id: parse_u32(require(&parts, 2)?)?,
            active_point: parse_u64(require(&parts, 3)?)?,
            width: parse_u32(require(&parts, 4)?)?,
            height: parse_u32(require(&parts, 5)?)?,
            z_index: parse_u32(require(&parts, 6)?)?,
            title: decode_hex(require(&parts, 7)?)?,
        }),
        "buffer" => Ok(SortKeys::Buffer {
            order: parse_u32(require(&parts, 1)?)?,
            size: parse_u64(require(&parts, 2)?)?,
            name: decode_hex(require(&parts, 3)?)?,
        }),
        "client" => Ok(SortKeys::Client {
            width: parse_u32(require(&parts, 1)?)?,
            height: parse_u32(require(&parts, 2)?)?,
            creation: parse_u64(require(&parts, 3)?)?,
            activity: parse_u64(require(&parts, 4)?)?,
            name: decode_hex(require(&parts, 5)?)?,
        }),
        other => Err(format!("unknown sort key kind: {other}")),
    }
}

fn parse_payload(spec: &str) -> Result<ItemPayload, String> {
    let parts: Vec<&str> = spec.split(':').collect();
    match require(&parts, 0)? {
        "session" => Ok(ItemPayload::Tree(TreeItem::Session {
            session_id: parse_u32(require(&parts, 1)?)?,
            name: decode_hex(require(&parts, 2)?)?,
            window_count: parse_u32(require(&parts, 3)?)?,
            active_window: parse_u32(require(&parts, 4)?)?,
        })),
        "window" => Ok(ItemPayload::Tree(TreeItem::Window {
            session_id: parse_u32(require(&parts, 1)?)?,
            session_name: decode_hex(require(&parts, 2)?)?,
            window_index: parse_u32(require(&parts, 3)?)?,
            pane_count: parse_u32(require(&parts, 4)?)?,
            active_pane: parse_u32(require(&parts, 5)?)?,
        })),
        "pane" => Ok(ItemPayload::Tree(TreeItem::Pane {
            session_id: parse_u32(require(&parts, 1)?)?,
            session_name: decode_hex(require(&parts, 2)?)?,
            window_index: parse_u32(require(&parts, 3)?)?,
            pane_id: parse_u32(require(&parts, 4)?)?,
            pane_index: parse_u32(require(&parts, 5)?)?,
        })),
        "buffer" => Ok(ItemPayload::Buffer {
            name: decode_hex(require(&parts, 1)?)?,
        }),
        "client" => Ok(ItemPayload::Client {
            tty_name: decode_hex(require(&parts, 1)?)?,
        }),
        "customize" => parse_customize_payload(&parts[1..]).map(ItemPayload::Customize),
        other => Err(format!("unknown payload kind: {other}")),
    }
}

fn parse_customize_payload(parts: &[&str]) -> Result<CustomizeItem, String> {
    match require(parts, 0)? {
        "section" => parse_customize_section(&parts[1..]).map(CustomizeItem::Section),
        "option" => parse_customize_option(&parts[1..]).map(CustomizeItem::Option),
        "env" => {
            let value_raw = require(parts, 3)?;
            Ok(CustomizeItem::Environment(CustomizeEnvironment {
                name: decode_hex(require(parts, 1)?)?,
                scope: parse_customize_scope(require(parts, 2)?)?,
                value: if value_raw == "-" {
                    None
                } else {
                    Some(decode_hex(value_raw)?)
                },
            }))
        }
        "key" => {
            let key_name = decode_hex(require(parts, 2)?)?;
            let key = parse_key_bytes(&key_name)?;
            Ok(CustomizeItem::KeyBinding {
                table: decode_hex(require(parts, 1)?)?,
                key,
                key_name,
                has_default: require(parts, 3)? == "1",
            })
        }
        "keyfield" => {
            let key_name = decode_hex(require(parts, 2)?)?;
            let key = parse_key_bytes(&key_name)?;
            let field = match require(parts, 3)? {
                "command" => CustomizeKeyField::Command(decode_hex(require(parts, 4)?)?),
                "note" => {
                    let raw = require(parts, 4)?;
                    CustomizeKeyField::Note(if raw == "-" {
                        None
                    } else {
                        Some(decode_hex(raw)?)
                    })
                }
                "repeat" => CustomizeKeyField::Repeat,
                other => return Err(format!("unknown keyfield kind: {other}")),
            };
            Ok(CustomizeItem::KeyField {
                table: decode_hex(require(parts, 1)?)?,
                key,
                key_name,
                field,
            })
        }
        other => Err(format!("unknown customize payload: {other}")),
    }
}

fn parse_customize_section(parts: &[&str]) -> Result<CustomizeSection, String> {
    match require(parts, 0)? {
        "server-options" => Ok(CustomizeSection::ServerOptions),
        "session-options" => Ok(CustomizeSection::SessionOptions),
        "window-pane-options" => Ok(CustomizeSection::WindowPaneOptions),
        "session-hooks" => Ok(CustomizeSection::SessionHooks),
        "window-pane-hooks" => Ok(CustomizeSection::WindowPaneHooks),
        "global-env" => Ok(CustomizeSection::GlobalEnvironment),
        "session-env" => Ok(CustomizeSection::SessionEnvironment),
        "key-table" => Ok(CustomizeSection::KeyTable {
            table: decode_hex(require(parts, 1)?)?,
        }),
        other => Err(format!("unknown customize section: {other}")),
    }
}

fn parse_customize_option(parts: &[&str]) -> Result<CustomizeOption, String> {
    let array_raw = require(parts, 1)?;
    let kind = match require(parts, 3)? {
        "flag" => CustomizeOptionKind::Flag,
        "choice" => CustomizeOptionKind::Choice,
        "editable" => CustomizeOptionKind::Editable,
        other => return Err(format!("unknown option kind: {other}")),
    };
    Ok(CustomizeOption {
        name: decode_hex(require(parts, 0)?)?,
        array_key: if array_raw == "-" {
            None
        } else {
            Some(decode_hex(array_raw)?)
        },
        scope: parse_customize_scope(require(parts, 2)?)?,
        kind,
        is_array: require(parts, 4)? == "1",
        is_hook: require(parts, 5)? == "1",
        has_pane_scope: require(parts, 6)? == "1",
        value: decode_hex(require(parts, 7)?)?,
    })
}

fn parse_customize_scope(s: &str) -> Result<CustomizeScope, String> {
    match s {
        "server" => Ok(CustomizeScope::Server),
        "global-session" => Ok(CustomizeScope::GlobalSession),
        "session" => Ok(CustomizeScope::Session),
        "global-window" => Ok(CustomizeScope::GlobalWindow),
        "window" => Ok(CustomizeScope::Window),
        "pane" => Ok(CustomizeScope::Pane),
        "global-env" => Ok(CustomizeScope::GlobalEnvironment),
        "session-env" => Ok(CustomizeScope::SessionEnvironment),
        _ => Err(format!("unknown customize scope: {s}")),
    }
}

pub(crate) fn parse_key_name(name: &str) -> Result<KeyCode, String> {
    parse_key_bytes(name.as_bytes())
}

fn parse_key_bytes(bytes: &[u8]) -> Result<KeyCode, String> {
    match KeyCode::parse(bytes) {
        KeyParse::Key(code) => Ok(code),
        KeyParse::Unknown => Err(format!(
            "unknown key name: {}",
            String::from_utf8_lossy(bytes)
        )),
    }
}

pub(crate) fn decode_hex(hex: &str) -> Result<Vec<u8>, String> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(format!("odd hex length: {hex}"));
    }
    let mut out = Vec::with_capacity(bytes.len().div_euclid(2));
    let (pairs, _) = bytes.as_chunks::<2>();
    for pair in pairs {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(format!("invalid hex byte: {byte}")),
    }
}

fn require<'a>(args: &'a [&'a str], idx: usize) -> Result<&'a str, String> {
    args.get(idx)
        .copied()
        .ok_or_else(|| format!("missing field at index {idx}"))
}

fn parse_u32(s: &str) -> Result<u32, String> {
    s.parse::<u32>()
        .map_err(|err| format!("invalid u32 {s}: {err}"))
}

fn parse_u64(s: &str) -> Result<u64, String> {
    s.parse::<u64>()
        .map_err(|err| format!("invalid u64 {s}: {err}"))
}
