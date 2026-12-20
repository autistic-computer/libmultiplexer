use multiplexer_lang::{Command, CommandKind};
use multiplexer_state::find::{FindFlags, FindType};

use crate::{
    commands::{
        client_commands, hook_commands, key_commands, mode_commands, option_commands,
        pane_commands, queue_commands, setup_commands, store_commands, window_commands,
    },
    context::{CommandContext, CommandResult},
};

/// Number of tmux commands in [`COMMAND_TABLE`].
pub const COMMAND_COUNT: usize = 92;

/// Function signature of a command handler in [`COMMAND_TABLE`].
pub type CommandHandler = fn(&mut CommandContext<'_>) -> CommandResult;
/// Pre-execution check that rejects unbuilt flags or forms with a reason.
///
/// Runs before target resolution so an unbuilt form returns
/// [`CommandResult::NotBuilt`] without mutating state.
pub type SupportCheck = fn(&Command) -> Result<(), &'static str>;

/// How the command queue resolves a command's `-s` or `-t` target flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetSpec {
    /// ASCII flag byte (`b's'` or `b't'`).
    pub flag: u8,
    pub find_type: FindType,
    pub flags: FindFlags,
}

/// Bitset of execution properties on a [`CommandRow`], matching tmux's `CMD_*`
/// flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct CommandFlags(u8);

impl CommandFlags {
    pub const NONE: Self = Self(0);
    /// Command may start a server when none is running (`CMD_STARTSERVER`).
    pub const START_SERVER: Self = Self(1 << 0);
    /// Allowed on a read-only client (`CMD_READONLY`).
    pub const READONLY: Self = Self(1 << 1);
    /// Fires an `after-<command>` hook when it completes (`CMD_AFTERHOOK`).
    pub const AFTER_HOOK: Self = Self(1 << 2);
    /// Resolves a target client from `-c` (`CMD_CLIENT_CFLAG`).
    pub const CLIENT_CFLAG: Self = Self(1 << 3);
    /// Resolves a target client from `-t` (`CMD_CLIENT_TFLAG`).
    pub const CLIENT_TFLAG: Self = Self(1 << 4);
    /// Missing client target is not an error (`CMD_CLIENT_CANFAIL`).
    pub const CLIENT_CANFAIL: Self = Self(1 << 5);

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns `true` if a target client is required and cannot fail silently.
    pub const fn needs_client(self) -> bool {
        (self.contains(Self::CLIENT_CFLAG) || self.contains(Self::CLIENT_TFLAG))
            && !self.contains(Self::CLIENT_CANFAIL)
    }

    /// Returns `true` if [`Self::AFTER_HOOK`] is set.
    pub const fn after_hook(self) -> bool {
        self.contains(Self::AFTER_HOOK)
    }
}

/// Static metadata and handler for one command in [`COMMAND_TABLE`].
#[derive(Clone, Copy)]
pub struct CommandRow {
    pub kind: CommandKind,
    /// Resolution spec for the `-s` source target, if any.
    pub source: Option<TargetSpec>,
    /// Resolution spec for the `-t` target, if any.
    pub target: Option<TargetSpec>,
    pub flags: CommandFlags,
    /// Optional pre-check for unbuilt flags or forms.
    pub check_supported: Option<SupportCheck>,
    /// Handler function, or `None` if the command is not registered.
    pub handler: Option<CommandHandler>,
}

/// Entry pairing a [`CommandKind`] with its handler and support check.
#[derive(Clone, Copy)]
pub struct CommandRegistration {
    pub kind: CommandKind,
    pub check_supported: Option<SupportCheck>,
    pub handler: CommandHandler,
}

const fn spec(
    kind: CommandKind,
    source: Option<TargetSpec>,
    target: Option<TargetSpec>,
    flags: CommandFlags,
) -> CommandRow {
    CommandRow {
        kind,
        source,
        target,
        flags,
        check_supported: None,
        handler: None,
    }
}

const SRC_PANE: Option<TargetSpec> = Some(TargetSpec {
    flag: b's',
    find_type: FindType::Pane,
    flags: FindFlags::NONE,
});
const SRC_PANE_MARKED: Option<TargetSpec> = Some(TargetSpec {
    flag: b's',
    find_type: FindType::Pane,
    flags: FindFlags::DEFAULT_MARKED,
});
const SRC_WIN: Option<TargetSpec> = Some(TargetSpec {
    flag: b's',
    find_type: FindType::Window,
    flags: FindFlags::NONE,
});
const SRC_WIN_MARKED: Option<TargetSpec> = Some(TargetSpec {
    flag: b's',
    find_type: FindType::Window,
    flags: FindFlags::DEFAULT_MARKED,
});
const SRC_SESS_CF: Option<TargetSpec> = Some(TargetSpec {
    flag: b's',
    find_type: FindType::Session,
    flags: FindFlags::CANFAIL,
});
const TGT_PANE: Option<TargetSpec> = Some(TargetSpec {
    flag: b't',
    find_type: FindType::Pane,
    flags: FindFlags::NONE,
});
const TGT_PANE_CF: Option<TargetSpec> = Some(TargetSpec {
    flag: b't',
    find_type: FindType::Pane,
    flags: FindFlags::CANFAIL,
});
const TGT_WIN: Option<TargetSpec> = Some(TargetSpec {
    flag: b't',
    find_type: FindType::Window,
    flags: FindFlags::NONE,
});
const TGT_WIN_IDX: Option<TargetSpec> = Some(TargetSpec {
    flag: b't',
    find_type: FindType::Window,
    flags: FindFlags::WINDOW_INDEX,
});
const TGT_WIN_CF: Option<TargetSpec> = Some(TargetSpec {
    flag: b't',
    find_type: FindType::Window,
    flags: FindFlags::CANFAIL,
});
const TGT_SESS: Option<TargetSpec> = Some(TargetSpec {
    flag: b't',
    find_type: FindType::Session,
    flags: FindFlags::NONE,
});
const TGT_SESS_CF: Option<TargetSpec> = Some(TargetSpec {
    flag: b't',
    find_type: FindType::Session,
    flags: FindFlags::CANFAIL,
});

const BASE_TABLE: [CommandRow; COMMAND_COUNT] = [
    spec(
        CommandKind::AttachSession,
        None,
        None,
        CommandFlags::START_SERVER.union(CommandFlags::READONLY),
    ),
    spec(CommandKind::BindKey, None, None, CommandFlags::AFTER_HOOK),
    spec(
        CommandKind::BreakPane,
        SRC_PANE,
        TGT_WIN_IDX,
        CommandFlags::NONE,
    ),
    spec(
        CommandKind::CapturePane,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ChooseBuffer,
        None,
        TGT_PANE,
        CommandFlags::NONE,
    ),
    spec(
        CommandKind::ChooseClient,
        None,
        TGT_PANE,
        CommandFlags::NONE,
    ),
    spec(CommandKind::ChooseTree, None, TGT_PANE, CommandFlags::NONE),
    spec(
        CommandKind::ClearHistory,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ClearPromptHistory,
        None,
        None,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ClockMode,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::CommandPrompt,
        None,
        None,
        CommandFlags::CLIENT_TFLAG,
    ),
    spec(
        CommandKind::ConfirmBefore,
        None,
        None,
        CommandFlags::CLIENT_TFLAG,
    ),
    spec(
        CommandKind::CopyMode,
        SRC_PANE,
        TGT_PANE,
        CommandFlags::AFTER_HOOK.union(CommandFlags::READONLY),
    ),
    spec(
        CommandKind::CustomizeMode,
        None,
        TGT_PANE,
        CommandFlags::NONE,
    ),
    spec(
        CommandKind::DeleteBuffer,
        None,
        None,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::DetachClient,
        SRC_SESS_CF,
        None,
        CommandFlags::READONLY.union(CommandFlags::CLIENT_TFLAG),
    ),
    spec(
        CommandKind::DisplayMenu,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK.union(CommandFlags::CLIENT_CFLAG),
    ),
    spec(
        CommandKind::DisplayMessage,
        None,
        TGT_PANE_CF,
        CommandFlags::AFTER_HOOK
            .union(CommandFlags::CLIENT_CFLAG)
            .union(CommandFlags::CLIENT_CANFAIL),
    ),
    spec(
        CommandKind::DisplayPopup,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK.union(CommandFlags::CLIENT_CFLAG),
    ),
    spec(
        CommandKind::DisplayPanes,
        SRC_WIN,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(CommandKind::FindWindow, None, TGT_PANE, CommandFlags::NONE),
    spec(CommandKind::HasSession, None, TGT_SESS, CommandFlags::NONE),
    spec(CommandKind::IfShell, None, TGT_PANE_CF, CommandFlags::NONE),
    spec(
        CommandKind::JoinPane,
        SRC_PANE_MARKED,
        TGT_PANE,
        CommandFlags::NONE,
    ),
    spec(
        CommandKind::KillPane,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(CommandKind::KillServer, None, None, CommandFlags::NONE),
    spec(CommandKind::KillSession, None, TGT_SESS, CommandFlags::NONE),
    spec(CommandKind::KillWindow, None, TGT_WIN, CommandFlags::NONE),
    spec(CommandKind::LastPane, None, TGT_WIN, CommandFlags::NONE),
    spec(CommandKind::LastWindow, None, TGT_SESS, CommandFlags::NONE),
    spec(
        CommandKind::LinkWindow,
        SRC_WIN,
        TGT_WIN_IDX,
        CommandFlags::NONE,
    ),
    spec(
        CommandKind::ListBuffers,
        None,
        None,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ListClients,
        None,
        TGT_SESS,
        CommandFlags::READONLY.union(CommandFlags::AFTER_HOOK),
    ),
    spec(
        CommandKind::ListCommands,
        None,
        None,
        CommandFlags::START_SERVER.union(CommandFlags::AFTER_HOOK),
    ),
    spec(
        CommandKind::ListKeys,
        None,
        None,
        CommandFlags::START_SERVER.union(CommandFlags::AFTER_HOOK),
    ),
    spec(
        CommandKind::ListPanes,
        None,
        TGT_WIN,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ListSessions,
        None,
        None,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ListWindows,
        None,
        TGT_SESS,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::LoadBuffer,
        None,
        None,
        CommandFlags::AFTER_HOOK
            .union(CommandFlags::CLIENT_TFLAG)
            .union(CommandFlags::CLIENT_CANFAIL),
    ),
    spec(
        CommandKind::LockClient,
        None,
        None,
        CommandFlags::AFTER_HOOK.union(CommandFlags::CLIENT_TFLAG),
    ),
    spec(
        CommandKind::LockServer,
        None,
        None,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::LockSession,
        None,
        TGT_SESS,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::MovePane,
        SRC_PANE_MARKED,
        TGT_PANE,
        CommandFlags::NONE,
    ),
    spec(CommandKind::MoveWindow, SRC_WIN, None, CommandFlags::NONE),
    spec(CommandKind::NewPane, None, TGT_PANE, CommandFlags::NONE),
    spec(
        CommandKind::NewSession,
        None,
        TGT_SESS_CF,
        CommandFlags::START_SERVER,
    ),
    spec(
        CommandKind::NewWindow,
        None,
        TGT_WIN_IDX,
        CommandFlags::NONE,
    ),
    spec(
        CommandKind::NextLayout,
        None,
        TGT_WIN,
        CommandFlags::AFTER_HOOK,
    ),
    spec(CommandKind::NextWindow, None, TGT_SESS, CommandFlags::NONE),
    spec(
        CommandKind::PasteBuffer,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::PipePane,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::PreviousLayout,
        None,
        TGT_WIN,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::PreviousWindow,
        None,
        TGT_SESS,
        CommandFlags::NONE,
    ),
    spec(
        CommandKind::RefreshClient,
        None,
        None,
        CommandFlags::AFTER_HOOK.union(CommandFlags::CLIENT_TFLAG),
    ),
    spec(
        CommandKind::RenameSession,
        None,
        TGT_SESS,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::RenameWindow,
        None,
        TGT_WIN,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ResizePane,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ResizeWindow,
        None,
        TGT_WIN,
        CommandFlags::AFTER_HOOK,
    ),
    spec(CommandKind::RespawnPane, None, TGT_PANE, CommandFlags::NONE),
    spec(
        CommandKind::RespawnWindow,
        None,
        TGT_WIN,
        CommandFlags::NONE,
    ),
    spec(CommandKind::RotateWindow, None, TGT_WIN, CommandFlags::NONE),
    spec(CommandKind::RunShell, None, TGT_PANE_CF, CommandFlags::NONE),
    spec(
        CommandKind::SaveBuffer,
        None,
        None,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::SelectLayout,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(CommandKind::SelectPane, None, TGT_PANE, CommandFlags::NONE),
    spec(CommandKind::SelectWindow, None, TGT_WIN, CommandFlags::NONE),
    spec(
        CommandKind::SendKeys,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK
            .union(CommandFlags::CLIENT_CFLAG)
            .union(CommandFlags::CLIENT_CANFAIL)
            .union(CommandFlags::READONLY),
    ),
    spec(
        CommandKind::SendPrefix,
        None,
        TGT_PANE,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ServerAccess,
        None,
        None,
        CommandFlags::CLIENT_CANFAIL,
    ),
    spec(
        CommandKind::SetBuffer,
        None,
        None,
        CommandFlags::AFTER_HOOK
            .union(CommandFlags::CLIENT_TFLAG)
            .union(CommandFlags::CLIENT_CANFAIL),
    ),
    spec(
        CommandKind::SetEnvironment,
        None,
        TGT_SESS_CF,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::SetHook,
        None,
        TGT_PANE_CF,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::SetOption,
        None,
        TGT_PANE_CF,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::SetWindowOption,
        None,
        TGT_WIN_CF,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ShowBuffer,
        None,
        None,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ShowEnvironment,
        None,
        TGT_SESS_CF,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ShowHooks,
        None,
        TGT_PANE_CF,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ShowMessages,
        None,
        None,
        CommandFlags::AFTER_HOOK
            .union(CommandFlags::CLIENT_TFLAG)
            .union(CommandFlags::CLIENT_CANFAIL),
    ),
    spec(
        CommandKind::ShowOptions,
        None,
        TGT_PANE_CF,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ShowPromptHistory,
        None,
        None,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::ShowWindowOptions,
        None,
        TGT_WIN_CF,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::SourceFile,
        None,
        TGT_PANE_CF,
        CommandFlags::NONE,
    ),
    spec(CommandKind::SplitWindow, None, TGT_PANE, CommandFlags::NONE),
    spec(
        CommandKind::StartServer,
        None,
        None,
        CommandFlags::START_SERVER,
    ),
    spec(
        CommandKind::SuspendClient,
        None,
        None,
        CommandFlags::CLIENT_TFLAG,
    ),
    spec(
        CommandKind::SwapPane,
        SRC_PANE_MARKED,
        TGT_PANE,
        CommandFlags::NONE,
    ),
    spec(
        CommandKind::SwapWindow,
        SRC_WIN_MARKED,
        TGT_WIN,
        CommandFlags::AFTER_HOOK,
    ),
    spec(
        CommandKind::SwitchClient,
        None,
        None,
        CommandFlags::READONLY.union(CommandFlags::CLIENT_CFLAG),
    ),
    spec(CommandKind::SwitchMode, None, TGT_PANE, CommandFlags::NONE),
    spec(CommandKind::UnbindKey, None, None, CommandFlags::AFTER_HOOK),
    spec(CommandKind::UnlinkWindow, None, TGT_WIN, CommandFlags::NONE),
    spec(CommandKind::WaitFor, None, None, CommandFlags::NONE),
];

const WAVE_REGISTRATIONS: &[&[CommandRegistration]] = &[
    setup_commands::COMMANDS,
    option_commands::COMMANDS,
    pane_commands::COMMANDS,
    window_commands::COMMANDS,
    hook_commands::COMMANDS,
    store_commands::COMMANDS,
    key_commands::COMMANDS,
    client_commands::COMMANDS,
    queue_commands::COMMANDS,
    mode_commands::COMMANDS,
];

const fn build_command_table() -> [CommandRow; COMMAND_COUNT] {
    let mut table = BASE_TABLE;
    let mut index = 0;
    while index < COMMAND_COUNT {
        assert!(table[index].kind.index() == index);
        index += 1;
    }
    let mut wave = 0;
    while wave < WAVE_REGISTRATIONS.len() {
        let entries = WAVE_REGISTRATIONS[wave];
        let mut pos = 0;
        while pos < entries.len() {
            let reg = entries[pos];
            let slot = reg.kind.index();
            assert!(table[slot].handler.is_none());
            table[slot].check_supported = reg.check_supported;
            table[slot].handler = Some(reg.handler);
            pos += 1;
        }
        wave += 1;
    }
    table
}

/// Dispatch table for all [`COMMAND_COUNT`] tmux commands, indexed by
/// [`CommandKind::index`].
pub const COMMAND_TABLE: [CommandRow; COMMAND_COUNT] = build_command_table();

/// Return the [`CommandRow`] describing `kind`.
///
/// ```
/// use multiplexer_engine::{CommandFlags, command_row};
/// use multiplexer_lang::CommandKind;
///
/// let row = command_row(CommandKind::RenameWindow);
/// assert_eq!(row.flags, CommandFlags::AFTER_HOOK);
/// assert_eq!(row.target.map(|spec| spec.flag), Some(b't'));
/// assert!(row.handler.is_some());
/// ```
pub const fn command_row(kind: CommandKind) -> &'static CommandRow {
    &COMMAND_TABLE[kind.index()]
}

/// Return `true` if `kind` has a registered handler in [`COMMAND_TABLE`].
///
/// ```
/// use multiplexer_engine::is_command_built;
/// use multiplexer_lang::CommandKind;
///
/// assert!(is_command_built(CommandKind::NewSession));
/// ```
pub const fn is_command_built(kind: CommandKind) -> bool {
    COMMAND_TABLE[kind.index()].handler.is_some()
}
