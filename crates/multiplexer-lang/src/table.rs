pub use crate::table_data::{COMMAND_POLICIES, COMMAND_TABLE};

const AMBIGUOUS_BUFFER_MAX: usize = 8191;

/// One of tmux's 92 built-in commands.
///
/// Each variant name is the `PascalCase` form of the tmux command name (for
/// example, `AttachSession` is `attach-session`). Call [`CommandKind::entry`]
/// for the byte name, built-in alias, and flag template, or [`lookup_command`]
/// to resolve a name, alias, or unique prefix.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandKind {
    AttachSession,
    BindKey,
    BreakPane,
    CapturePane,
    ChooseBuffer,
    ChooseClient,
    ChooseTree,
    ClearHistory,
    ClearPromptHistory,
    ClockMode,
    CommandPrompt,
    ConfirmBefore,
    CopyMode,
    CustomizeMode,
    DeleteBuffer,
    DetachClient,
    DisplayMenu,
    DisplayMessage,
    DisplayPopup,
    DisplayPanes,
    FindWindow,
    HasSession,
    IfShell,
    JoinPane,
    KillPane,
    KillServer,
    KillSession,
    KillWindow,
    LastPane,
    LastWindow,
    LinkWindow,
    ListBuffers,
    ListClients,
    ListCommands,
    ListKeys,
    ListPanes,
    ListSessions,
    ListWindows,
    LoadBuffer,
    LockClient,
    LockServer,
    LockSession,
    MovePane,
    MoveWindow,
    NewPane,
    NewSession,
    NewWindow,
    NextLayout,
    NextWindow,
    PasteBuffer,
    PipePane,
    PreviousLayout,
    PreviousWindow,
    RefreshClient,
    RenameSession,
    RenameWindow,
    ResizePane,
    ResizeWindow,
    RespawnPane,
    RespawnWindow,
    RotateWindow,
    RunShell,
    SaveBuffer,
    SelectLayout,
    SelectPane,
    SelectWindow,
    SendKeys,
    SendPrefix,
    ServerAccess,
    SetBuffer,
    SetEnvironment,
    SetHook,
    SetOption,
    SetWindowOption,
    ShowBuffer,
    ShowEnvironment,
    ShowHooks,
    ShowMessages,
    ShowOptions,
    ShowPromptHistory,
    ShowWindowOptions,
    SourceFile,
    SplitWindow,
    StartServer,
    SuspendClient,
    SwapPane,
    SwapWindow,
    SwitchClient,
    SwitchMode,
    UnbindKey,
    UnlinkWindow,
    WaitFor,
}

/// Flag specification, positional bounds, and usage text of a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArgsTemplate {
    /// Getopt-style flag string: bare (`d`), required value (`t:`), or
    /// optional value (`D::`).
    pub flags: &'static [u8],
    /// Minimum number of positional arguments.
    pub lower: u32,
    /// Maximum number of positional arguments, or `None` if unbounded (still
    /// subject to [`ARGUMENTS_MAX`]).
    ///
    /// [`ARGUMENTS_MAX`]: crate::ARGUMENTS_MAX
    pub upper: Option<u32>,
    /// Synopsis printed after `usage: <name> ` when `-?` is passed.
    pub usage: &'static [u8],
}

/// One row of [`COMMAND_TABLE`]: a command's identity, name, built-in alias,
/// and flag template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandEntry {
    pub kind: CommandKind,
    pub name: &'static [u8],
    /// Built-in short alias (for example `b"attach"`), if the command has one.
    pub alias: Option<&'static [u8]>,
    /// Argument template; `Some` for every entry in [`COMMAND_TABLE`].
    pub template: Option<ArgsTemplate>,
}

/// Kind of [`CommandValue`] accepted at a positional argument slot.
///
/// [`CommandValue`]: crate::CommandValue
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PosKind {
    /// Only a plain [`CommandValue::Text`] string; `{ ... }` blocks fail.
    ///
    /// [`CommandValue::Text`]: crate::CommandValue::Text
    String,
    /// Only a `{ ... }` [`CommandValue::Block`]; plain strings fail.
    ///
    /// [`CommandValue::Block`]: crate::CommandValue::Block
    Commands,
    /// Either a plain string or a `{ ... }` command block.
    Either,
    /// Rejects the argument with an optional error cause (`None` prints usage).
    Invalid(Option<&'static [u8]>),
}

/// Condition evaluated by a [`PosRule`] for a positional slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PosTest {
    /// Matches when the given ASCII flag byte was passed (for example `b'C'`).
    FlagPresent(u8),
    /// Matches when the 0-based positional index is in the slice.
    IndexIn(&'static [u32]),
}

/// One condition and resulting [`PosKind`] inside [`PosPolicy::Rules`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PosRule {
    pub test: PosTest,
    pub kind: PosKind,
}

/// How a command decides which positional slots accept `{ ... }` blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PosPolicy {
    /// Evaluates `rules` in order and falls back to `fallback` if none match.
    Rules {
        rules: &'static [PosRule],
        fallback: PosKind,
    },
    /// Repeating `name [key] [command]` triples for `display-menu`.
    ///
    /// An empty `name` acts as a menu separator without consuming a key or
    /// command. `name` and `key` require strings; `command` accepts either a
    /// string or a `{ ... }` block.
    MenuItems,
}

const _: () = assert!(COMMAND_TABLE.len() == 92);
const _: () = assert!(COMMAND_POLICIES.len() == 92);
const _: () = {
    let mut index = 0;
    while index < COMMAND_TABLE.len() {
        assert!(COMMAND_TABLE[index].kind as usize == index);
        assert!(COMMAND_TABLE[index].template.is_some());
        index += 1;
    }
};

impl CommandKind {
    /// Returns this command's index in [`COMMAND_TABLE`] and
    /// [`COMMAND_POLICIES`].
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Returns this command's [`CommandEntry`] from [`COMMAND_TABLE`].
    pub const fn entry(self) -> &'static CommandEntry {
        &COMMAND_TABLE[self as usize]
    }

    /// Returns this command's positional policy from [`COMMAND_POLICIES`], if
    /// any.
    pub const fn policy(self) -> Option<PosPolicy> {
        COMMAND_POLICIES[self as usize]
    }
}

/// Look up a built-in command by exact alias, exact name, or unique prefix.
///
/// Built-in aliases (such as `ls` for `list-sessions`) take priority over
/// prefix matches. User-defined aliases from [`ParseContext::aliases`] are not
/// consulted here.
///
/// [`ParseContext::aliases`]: crate::ParseContext::aliases
///
/// # Example
///
/// ```
/// use multiplexer_lang::{CommandKind, lookup_command};
///
/// let entry = lookup_command(b"ls").unwrap();
/// assert_eq!(entry.kind, CommandKind::ListSessions);
/// assert_eq!(entry.name, b"list-sessions");
///
/// let prefix = lookup_command(b"kill-se").unwrap_err();
/// assert_eq!(
///     prefix,
///     b"ambiguous command: kill-se, could be: kill-server, kill-session",
/// );
/// ```
///
/// # Errors
///
/// Returns tmux's formatted error bytes when `name` matches no command
/// (`unknown command: ...`) or matches more than one command prefix
/// (`ambiguous command: ..., could be: ...`).
pub fn lookup_command(name: &[u8]) -> Result<&'static CommandEntry, Vec<u8>> {
    let mut found: Option<&'static CommandEntry> = None;
    let mut ambiguous = false;
    for candidate in &COMMAND_TABLE {
        if candidate.alias == Some(name) {
            return Ok(candidate);
        }
        if !candidate.name.starts_with(name) {
            continue;
        }
        if found.is_some() {
            ambiguous = true;
        }
        found = Some(candidate);
        if candidate.name == name {
            break;
        }
    }
    if ambiguous {
        return Err(ambiguous_command_message(name));
    }
    found.ok_or_else(|| {
        let mut message = Vec::with_capacity(b"unknown command: ".len() + name.len());
        message.extend_from_slice(b"unknown command: ");
        message.extend_from_slice(name);
        message
    })
}

fn ambiguous_command_message(name: &[u8]) -> Vec<u8> {
    let mut list = Vec::new();
    for candidate in &COMMAND_TABLE {
        if !candidate.name.starts_with(name) {
            continue;
        }
        if !push_bounded(&mut list, candidate.name, AMBIGUOUS_BUFFER_MAX) {
            break;
        }
        if !push_bounded(&mut list, b", ", AMBIGUOUS_BUFFER_MAX) {
            break;
        }
    }
    if list.len() >= 2 {
        list.truncate(list.len() - 2);
    }
    let mut message = Vec::with_capacity(
        b"ambiguous command: ".len() + name.len() + b", could be: ".len() + list.len(),
    );
    message.extend_from_slice(b"ambiguous command: ");
    message.extend_from_slice(name);
    message.extend_from_slice(b", could be: ");
    message.extend_from_slice(&list);
    message
}

fn push_bounded(out: &mut Vec<u8>, bytes: &[u8], limit: usize) -> bool {
    let remaining = limit.saturating_sub(out.len());
    if bytes.len() <= remaining {
        out.extend_from_slice(bytes);
        true
    } else {
        out.extend_from_slice(&bytes[..remaining]);
        false
    }
}
