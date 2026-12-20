//! Minimal CLI argument parsing.

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Run,
    Toggle,
    Version,
    Help,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CliError {
    #[error("unknown argument: {0}")]
    UnknownArgument(String),
    #[error("unexpected argument: {0}")]
    UnexpectedArgument(String),
}

pub const USAGE: &str = "\
clip-kit — GNOME Wayland clipboard history panel

USAGE:
    clip-kit [COMMAND]

COMMANDS:
    toggle       Toggle the panel of a running clip-kit service
    --daemon     Start the resident service
    --version    Print version information
    --help       Print this help

Without a command, clip-kit starts the resident service.
";

pub fn parse<I>(args: I) -> Result<Command, CliError>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter();
    let first = iter.next();
    match first.as_deref() {
        None => Ok(Command::Run),
        Some("toggle") => no_extra(iter, Command::Toggle),
        Some("--daemon") => no_extra(iter, Command::Run),
        Some("--version" | "-V") => no_extra(iter, Command::Version),
        Some("--help" | "-h") => no_extra(iter, Command::Help),
        Some(other) => Err(CliError::UnknownArgument(other.to_owned())),
    }
}

fn no_extra<I>(mut iter: I, command: Command) -> Result<Command, CliError>
where
    I: Iterator<Item = String>,
{
    match iter.next() {
        None => Ok(command),
        Some(extra) => Err(CliError::UnexpectedArgument(extra)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn parses_commands() {
        assert_eq!(parse(args(&[])).unwrap(), Command::Run);
        assert_eq!(parse(args(&["toggle"])).unwrap(), Command::Toggle);
        assert_eq!(parse(args(&["--daemon"])).unwrap(), Command::Run);
        assert_eq!(parse(args(&["--version"])).unwrap(), Command::Version);
        assert_eq!(parse(args(&["-V"])).unwrap(), Command::Version);
        assert_eq!(parse(args(&["--help"])).unwrap(), Command::Help);
        assert_eq!(parse(args(&["-h"])).unwrap(), Command::Help);
    }

    #[test]
    fn rejects_unknown_and_extra_arguments() {
        assert_eq!(
            parse(args(&["bogus"])),
            Err(CliError::UnknownArgument("bogus".to_owned()))
        );
        assert_eq!(
            parse(args(&["toggle", "extra"])),
            Err(CliError::UnexpectedArgument("extra".to_owned()))
        );
        assert_eq!(
            parse(args(&["--version", "extra"])),
            Err(CliError::UnexpectedArgument("extra".to_owned()))
        );
        assert_eq!(
            parse(args(&["--help", "extra"])),
            Err(CliError::UnexpectedArgument("extra".to_owned()))
        );
        assert_eq!(
            parse(args(&["--daemon", "extra"])),
            Err(CliError::UnexpectedArgument("extra".to_owned()))
        );
    }
}
