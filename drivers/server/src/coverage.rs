use multiplexer_engine::is_command_built;
use multiplexer_lang::{COMMAND_TABLE, CommandKind};

const COVERAGE_STATUS: [(CommandKind, &str); 92] = [
    (
        CommandKind::AttachSession,
        "partly -x parent signal, terminal clients, unsupported formats and resize",
    ),
    (CommandKind::BindKey, "partly unsupported key spellings"),
    (
        CommandKind::BreakPane,
        "partly destroy-unattached, unsupported formats",
    ),
    (CommandKind::CapturePane, "partly pane screen content"),
    (CommandKind::ChooseBuffer, "outside interactive mode"),
    (CommandKind::ChooseClient, "outside interactive mode"),
    (CommandKind::ChooseTree, "outside interactive mode"),
    (CommandKind::ClearHistory, "modelled"),
    (CommandKind::ClearPromptHistory, "partly"),
    (CommandKind::ClockMode, "outside needs the clock"),
    (
        CommandKind::CommandPrompt,
        "outside needs a person at a client",
    ),
    (
        CommandKind::ConfirmBefore,
        "outside needs a person at a client",
    ),
    (CommandKind::CopyMode, "outside interactive mode"),
    (CommandKind::CustomizeMode, "outside interactive mode"),
    (CommandKind::DeleteBuffer, "modelled"),
    (
        CommandKind::DetachClient,
        "partly -E, -P parent signal, terminal clients, pending client work",
    ),
    (CommandKind::DisplayMenu, "outside interactive mode"),
    (
        CommandKind::DisplayMessage,
        "partly without -p, -a, -c, -j, unsupported formats",
    ),
    (CommandKind::DisplayPopup, "outside interactive mode"),
    (CommandKind::DisplayPanes, "outside interactive mode"),
    (CommandKind::FindWindow, "outside interactive mode"),
    (CommandKind::HasSession, "modelled"),
    (
        CommandKind::IfShell,
        "partly background job timing, unsupported format or command",
    ),
    (
        CommandKind::JoinPane,
        "partly destroy-unattached, unsupported size formats and layouts",
    ),
    (
        CommandKind::KillPane,
        "partly destroy-unattached, unsupported filters and layouts",
    ),
    (
        CommandKind::KillServer,
        "partly server restart and pending client work",
    ),
    (
        CommandKind::KillSession,
        "partly unsupported filters and resize, pending client work",
    ),
    (
        CommandKind::KillWindow,
        "partly destroy-unattached, unsupported filters",
    ),
    (CommandKind::LastPane, "partly"),
    (
        CommandKind::LastWindow,
        "partly active target without a session",
    ),
    (
        CommandKind::LinkWindow,
        "partly active target without a session",
    ),
    (
        CommandKind::ListBuffers,
        "partly unsupported formats and filters",
    ),
    (
        CommandKind::ListClients,
        "partly unsupported formats and filters",
    ),
    (CommandKind::ListCommands, "partly unsupported formats"),
    (
        CommandKind::ListKeys,
        "partly unsupported formats, display widths and missing notes tables, -1 terminal status",
    ),
    (
        CommandKind::ListPanes,
        "partly unsupported formats and filters",
    ),
    (
        CommandKind::ListSessions,
        "partly unsupported formats and filters, including wall-clock default",
    ),
    (
        CommandKind::ListWindows,
        "partly unsupported formats and filters",
    ),
    (
        CommandKind::LoadBuffer,
        "partly unsupported path formats, unavailable CLI stdin, -w clipboard",
    ),
    (CommandKind::LockClient, "partly unsupported resize"),
    (CommandKind::LockServer, "partly unsupported resize"),
    (
        CommandKind::LockSession,
        "partly terminal lock without session, unsupported resize",
    ),
    (
        CommandKind::MovePane,
        "partly -M, destroy-unattached, unsupported size formats and layouts",
    ),
    (CommandKind::MoveWindow, "partly destroy-unattached"),
    (
        CommandKind::NewPane,
        "partly unavailable caller directory, unsupported formats and layouts",
    ),
    (
        CommandKind::NewSession,
        "partly terminal attachment, client attachment, unavailable caller directory, unsupported formats",
    ),
    (
        CommandKind::NewWindow,
        "partly unavailable caller directory, unsupported formats",
    ),
    (CommandKind::NextLayout, "partly"),
    (
        CommandKind::NextWindow,
        "partly -a window alerts, active target without a session",
    ),
    (
        CommandKind::PasteBuffer,
        "partly unavailable screen for -p, unavailable pane input",
    ),
    (CommandKind::PipePane, "partly host pipe lifecycle"),
    (CommandKind::PreviousLayout, "partly"),
    (
        CommandKind::PreviousWindow,
        "partly -a window alerts, active target without a session",
    ),
    (
        CommandKind::RefreshClient,
        "partly terminal clients, clipboard and unsupported resize",
    ),
    (CommandKind::RenameSession, "partly unsupported formats"),
    (CommandKind::RenameWindow, "partly unsupported formats"),
    (
        CommandKind::ResizePane,
        "partly -M, over-zoom resize after partial adjustment",
    ),
    (CommandKind::ResizeWindow, "partly"),
    (
        CommandKind::RespawnPane,
        "partly unsupported directory format",
    ),
    (
        CommandKind::RespawnWindow,
        "partly unsupported directory format, zoomed or floating layout",
    ),
    (CommandKind::RotateWindow, "partly"),
    (
        CommandKind::RunShell,
        "partly background job timing, -E, -s, unsupported format or command",
    ),
    (
        CommandKind::SaveBuffer,
        "partly unavailable file output, unsupported path formats",
    ),
    (CommandKind::SelectLayout, "partly"),
    (CommandKind::SelectPane, "partly unsupported formats"),
    (
        CommandKind::SelectWindow,
        "partly active target without a session",
    ),
    (
        CommandKind::SendKeys,
        "partly -K, -M, -R, -X, command-line -c, unsupported keys, modes or repeat formats, synchronized input and oversized writes",
    ),
    (
        CommandKind::SendPrefix,
        "partly unsupported prefix encoding or mode, synchronized input",
    ),
    (CommandKind::ServerAccess, "partly unsupported formats"),
    (
        CommandKind::SetBuffer,
        "partly -w clipboard, buffer index exhaustion",
    ),
    (CommandKind::SetEnvironment, "partly unsupported -F formats"),
    (
        CommandKind::SetHook,
        "partly unsupported formats and command values, terminal/screen/mode/process/focus hooks",
    ),
    (
        CommandKind::SetOption,
        "partly unsupported formats, conversions, or effects requiring process or terminal observations",
    ),
    (
        CommandKind::SetWindowOption,
        "partly unsupported formats, conversions, or effects requiring process or terminal observations",
    ),
    (
        CommandKind::ShowBuffer,
        "partly missing registered client, attached non-control output, unavailable character widths",
    ),
    (CommandKind::ShowEnvironment, "modelled"),
    (
        CommandKind::ShowHooks,
        "partly hook fire wall-clock time, unsupported formats",
    ),
    (
        CommandKind::ShowMessages,
        "partly -J, without -T, non-control terminals",
    ),
    (CommandKind::ShowOptions, "partly unsupported formats"),
    (
        CommandKind::ShowPromptHistory,
        "partly attached non-control output",
    ),
    (CommandKind::ShowWindowOptions, "partly unsupported formats"),
    (
        CommandKind::SourceFile,
        "partly non-ASCII glob character classes, unavailable relative cwd or formats",
    ),
    (
        CommandKind::SplitWindow,
        "partly -I, -W, unavailable caller directory, unsupported formats and layouts",
    ),
    (CommandKind::StartServer, "modelled"),
    (CommandKind::SuspendClient, "partly live client signal"),
    (CommandKind::SwapPane, "partly"),
    (
        CommandKind::SwapWindow,
        "partly active target without a session",
    ),
    (
        CommandKind::SwitchClient,
        "partly terminal clients, unsupported resize",
    ),
    (CommandKind::SwitchMode, "outside interactive mode"),
    (CommandKind::UnbindKey, "partly unsupported key spellings"),
    (CommandKind::UnlinkWindow, "partly destroy-unattached"),
    (
        CommandKind::WaitFor,
        "partly unsupported event filter formats",
    ),
];

const _: () = {
    let mut index = 0;
    while index < COVERAGE_STATUS.len() {
        assert!(COVERAGE_STATUS[index].0.index() == index);
        index += 1;
    }
};

pub(crate) fn write_coverage(out: &mut Vec<u8>) {
    for entry in &COMMAND_TABLE {
        out.extend_from_slice(entry.name);
        out.push(b' ');
        out.extend_from_slice(entry.alias.unwrap_or(b"-"));
        out.push(b' ');
        if is_command_built(entry.kind) {
            out.extend_from_slice(COVERAGE_STATUS[entry.kind.index()].1.as_bytes());
        } else {
            out.extend_from_slice(b"outside not built");
        }
        out.push(b'\n');
    }
}
