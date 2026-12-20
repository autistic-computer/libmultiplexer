/// The upstream tmux release this crate restates.
///
/// The `version` format variable reports it, and a new pane receives it as
/// `TERM_PROGRAM_VERSION`.
pub const TMUX_VERSION: &str = "3.8a";

/// The commit of the upstream tmux repository behind [`TMUX_VERSION`].
///
/// Every comparison with tmux runs against a tmux built from this commit.
pub const TMUX_COMMIT: &str = "f07aba2f99e150d262f28844c2ccd6a8a34fb809";
