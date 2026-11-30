//! The command line the shell starts a child with: `--ipc <pipe> --shell <pid>`, and for an app `--app <id>`.

use crate::apps::AppId;

/// Only local pipes: a name such as `\\server\pipe\x` would connect to another machine.
const LOCAL: &str = r"\\.\pipe\";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub pipe: String,
    pub shell: u32,
    pub app: Option<AppId>,
    /// Connect and obey, but show nothing (the test of a built program).
    pub smoke: bool,
}

impl Args {
    /// `args` without the program's own name.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
        let mut args = args.into_iter();
        let (mut pipe, mut shell, mut app, mut smoke) = (None, None, None, false);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--ipc" => {
                    let name = value()?;
                    if !name.starts_with(LOCAL) {
                        return Err("--ipc takes a pipe of this computer".into());
                    }
                    pipe = Some(name);
                }
                "--shell" => shell = Some(value()?.parse().map_err(|_| "--shell takes a process id")?),
                "--app" => {
                    let id = value()?;
                    app = Some(AppId::from_id(&id).ok_or_else(|| format!("unknown app '{id}'"))?);
                }
                "--smoke" => smoke = true,
                other => return Err(format!("unknown option {other}")),
            }
        }
        match (pipe, shell) {
            (Some(pipe), Some(shell)) => Ok(Args { pipe, shell, app, smoke }),
            _ => Err("this program is started by Macify (macify.exe)".into()),
        }
    }

    /// The arguments of this process.
    pub fn from_env() -> Result<Args, String> {
        Self::parse(std::env::args().skip(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        Args::parse(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn a_child_is_told_where_to_connect() {
        let args = parse(&["--app", "notes", "--ipc", r"\\.\pipe\Macify.1.a", "--shell", "42"]).unwrap();
        assert_eq!(args, Args { pipe: r"\\.\pipe\Macify.1.a".into(), shell: 42, app: Some(AppId::Notes), smoke: false });
        assert!(parse(&["--ipc", r"\\.\pipe\x", "--shell", "1", "--smoke"]).unwrap().smoke);
    }

    #[test]
    fn anything_else_is_refused() {
        assert!(parse(&[]).is_err(), "not started by hand");
        assert!(parse(&["--ipc", r"\\.\pipe\x"]).is_err(), "no shell");
        assert!(parse(&["--ipc", r"\\other\pipe\x", "--shell", "1"]).is_err(), "a pipe on another machine");
        assert!(parse(&["--ipc", r"\\.\pipe\x", "--shell", "me"]).is_err());
        assert!(parse(&["--ipc", r"\\.\pipe\x", "--shell", "1", "--app", "paint"]).is_err());
        assert!(parse(&["--ipc", r"\\.\pipe\x", "--shell", "1", "--run"]).is_err());
    }
}
