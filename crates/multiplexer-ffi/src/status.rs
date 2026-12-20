use multiplexer_engine::{ClientViewError, ExpandError};
use multiplexer_state::LimitsError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Done,
    Absent,
    NeedFacts,
}

impl Outcome {
    pub(crate) const fn status(self) -> i32 {
        match self {
            Self::Done => 0,
            Self::Absent => 1,
            Self::NeedFacts => Code::NeedFacts.status(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Code {
    BadArgument,
    Panic,
    InvalidLimit,
    TooSmall,
    TooLarge,
    NotBuilt,
    NeedFacts,
}

impl Code {
    pub(crate) const fn status(self) -> i32 {
        match self {
            Self::BadArgument => -1,
            Self::Panic => -2,
            Self::InvalidLimit => -3,
            Self::TooSmall => -4,
            Self::TooLarge => -5,
            Self::NotBuilt => -200,
            Self::NeedFacts => -201,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) code: Code,
    pub(crate) message: Vec<u8>,
    pub(crate) record_error: bool,
}

impl Failure {
    pub(crate) fn argument(message: String) -> Self {
        Self {
            code: Code::BadArgument,
            message: message.into_bytes(),
            record_error: true,
        }
    }

    pub(crate) fn silent_argument(message: String) -> Self {
        Self {
            code: Code::BadArgument,
            message: message.into_bytes(),
            record_error: false,
        }
    }

    pub(crate) fn null(name: &str) -> Self {
        Self::argument(format!("{name} is null"))
    }

    pub(crate) const fn too_small() -> Self {
        Self {
            code: Code::TooSmall,
            message: Vec::new(),
            record_error: false,
        }
    }

    pub(crate) fn too_large(message: String) -> Self {
        Self {
            code: Code::TooLarge,
            message: message.into_bytes(),
            record_error: true,
        }
    }

    pub(crate) fn not_built(message: String) -> Self {
        Self {
            code: Code::NotBuilt,
            message: message.into_bytes(),
            record_error: true,
        }
    }

    pub(crate) fn need_facts(message: String) -> Self {
        Self {
            code: Code::NeedFacts,
            message: message.into_bytes(),
            record_error: true,
        }
    }
}

impl From<LimitsError> for Failure {
    fn from(error: LimitsError) -> Self {
        Self {
            code: Code::InvalidLimit,
            message: error.to_string().into_bytes(),
            record_error: true,
        }
    }
}

impl From<ExpandError> for Failure {
    fn from(error: ExpandError) -> Self {
        match error {
            ExpandError::NotBuilt(reason) => Self::not_built(reason.to_owned()),
            ExpandError::NeedFacts(_) => Self::need_facts(error.to_string()),
            ExpandError::StepLimit { .. }
            | ExpandError::OutputLimit { .. }
            | ExpandError::CompileLimit(_)
            | ExpandError::BufferOverflow => Self::too_large(error.to_string()),
        }
    }
}

impl From<ClientViewError> for Failure {
    fn from(error: ClientViewError) -> Self {
        match error {
            ClientViewError::Expand(err) => Self::from(err),
            ClientViewError::View(err) => Self::too_large(err.to_string()),
            ClientViewError::StatusDraw(err) => Self::too_large(err.to_string()),
            ClientViewError::ClientNotFound(client) => {
                Self::argument(format!("can't find client: {client}"))
            }
            ClientViewError::TooManyWindowLinks { .. }
            | ClientViewError::TooManySessions { .. }
            | ClientViewError::TooManyTrackedPanes { .. }
            | ClientViewError::MessageTooLong { .. } => Self::too_large(error.to_string()),
        }
    }
}
