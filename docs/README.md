# Docs

[EMBEDDING.md](../EMBEDDING.md) is the place to start: what the library does and what a host must
implement. These pages go further.

For a host:

- [host contract](host-contract.md): everything that crosses the library's boundary, in Rust and
  in C.
- [copy mode and the host](copy-mode-host.md): which copy mode actions the library finishes and
  which the host carries out.
- [budget and limits](budget.md): what a call costs, how much memory the state takes, and the
  maximum of every collection.

For the code:

- [modules](modules.md): the crates, what each one holds and how they depend on each other.
- [commands](commands.md): all 92 commands, the file that handles each, and the forms that are
  not built.
- [engine frame](engine-frame.md): how a command handler is written, registered and tested, and
  how it asks the host.
- [checks](checks.md): what `tools/gate` runs, and what a new crate needs.

For the comparison with tmux:

- [conformance](conformance.md): what the library is compared with, what the comparison covers,
  and how a difference from tmux is recorded.
- [comparing](comparing.md): how to run a comparison, and the checks that run without the model.
- [tmux quirks](quirks.md): every tmux bug the model's work turned up, with its replay and what
  the library does about it.
- Driver protocols, one page per harness, with its requests, replies, setup and what is compared:
  [layout](protocols/layout.md), [parse](protocols/parse.md), [find](protocols/find.md),
  [options](protocols/options.md), [format](protocols/format.md), [stores](protocols/stores.md)
  and [server](protocols/server.md).
