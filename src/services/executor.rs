use std::{collections::HashMap, process::Stdio};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use thiserror::Error;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc, watch},
};
use zeroize::Zeroizing;

use crate::models::{CommandInput, InputKind, Privilege, RegisteredCommand};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    Linux,
    MacOs,
    Windows,
}

impl Platform {
    pub fn current() -> Result<Self, ExecutionError> {
        #[cfg(target_os = "linux")]
        return Ok(Self::Linux);
        #[cfg(target_os = "macos")]
        return Ok(Self::MacOs);
        #[cfg(target_os = "windows")]
        return Ok(Self::Windows);
        #[allow(unreachable_code)]
        Err(ExecutionError::UnsupportedPlatform)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShellSpec {
    pub program: String,
    pub args: Vec<String>,
    pub password_on_stdin: bool,
    pub captures_elevated_output: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExecutionEvent {
    Stdout(String),
    Stderr(String),
}

impl ExecutionOutput {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0)
    }
}

#[derive(Debug, Error)]
pub enum ExecutionError {
    #[error("this operating system is not supported")]
    UnsupportedPlatform,
    #[error("no command or script is configured for this operating system")]
    MissingPlatformBody,
    #[error("input key `{0}` must start with a letter and contain only letters, numbers, or underscores")]
    InvalidInputKey(String),
    #[error("template references unknown input `{0}`")]
    UnknownInput(String),
    #[error("required input `{0}` is missing")]
    MissingInput(String),
    #[error("input `{0}` must be a number")]
    InvalidNumber(String),
    #[error("a Linux root password is required")]
    MissingRootPassword,
    #[error("could not start the command: {0}")]
    Spawn(#[from] std::io::Error),
}

pub async fn execute(
    command: &RegisteredCommand,
    values: &HashMap<String, String>,
    root_password: Option<Zeroizing<String>>,
) -> Result<ExecutionOutput, ExecutionError> {
    let (events, _receiver) = mpsc::unbounded_channel();
    let (_cancel_sender, cancel) = watch::channel(false);
    execute_streaming(command, values, root_password, events, cancel).await
}

pub async fn execute_streaming(
    command: &RegisteredCommand,
    values: &HashMap<String, String>,
    root_password: Option<Zeroizing<String>>,
    events: mpsc::UnboundedSender<ExecutionEvent>,
    mut cancel: watch::Receiver<bool>,
) -> Result<ExecutionOutput, ExecutionError> {
    let platform = Platform::current()?;
    let body = command.bodies.current();
    if body.trim().is_empty() {
        return Err(ExecutionError::MissingPlatformBody);
    }

    let rendered = render_template(body, &command.inputs, values, platform)?;
    let spec = build_shell_spec(platform, command.privilege, &rendered);

    if spec.password_on_stdin && root_password.is_none() {
        return Err(ExecutionError::MissingRootPassword);
    }

    let mut process = tokio::process::Command::new(&spec.program);
    process
        .args(&spec.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    if spec.password_on_stdin {
        process.stdin(Stdio::piped());
    } else {
        process.stdin(Stdio::null());
    }

    let mut child = process.spawn()?;
    if let Some(password) = root_password
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(password.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.shutdown().await?;
    }

    let stdout = child.stdout.take().expect("stdout was configured");
    let stderr = child.stderr.take().expect("stderr was configured");
    let stdout_events = events.clone();
    let stdout_task = tokio::spawn(read_stream(stdout, move |line| {
        let _ = stdout_events.send(ExecutionEvent::Stdout(line));
    }));
    let stderr_task = tokio::spawn(read_stream(stderr, move |line| {
        let _ = events.send(ExecutionEvent::Stderr(line));
    }));

    let status = tokio::select! {
        status = child.wait() => status?,
        changed = cancel.changed() => {
            if changed.is_ok() && *cancel.borrow() {
                child.kill().await?;
            }
            child.wait().await?
        }
    };
    let stdout = stdout_task
        .await
        .map_err(|error| std::io::Error::other(error.to_string()))??;
    let mut stderr = stderr_task
        .await
        .map_err(|error| std::io::Error::other(error.to_string()))??;
    if command.privilege == Privilege::Root && !spec.captures_elevated_output {
        if !stderr.is_empty() {
            stderr.push('\n');
        }
        stderr.push_str(
            "The operating system elevation API does not return elevated command output.",
        );
    }

    Ok(ExecutionOutput {
        exit_code: status.code(),
        stdout,
        stderr,
    })
}

async fn read_stream<R>(
    stream: R,
    mut on_line: impl FnMut(String) + Send + 'static,
) -> Result<String, std::io::Error>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut lines = BufReader::new(stream).lines();
    let mut collected = String::new();
    while let Some(line) = lines.next_line().await? {
        if !collected.is_empty() {
            collected.push('\n');
        }
        collected.push_str(&line);
        on_line(format!("{line}\n"));
    }
    Ok(collected)
}

pub fn render_template(
    body: &str,
    inputs: &[CommandInput],
    values: &HashMap<String, String>,
    platform: Platform,
) -> Result<String, ExecutionError> {
    for input in inputs {
        validate_key(&input.key)?;
        let value = values
            .get(&input.key)
            .or(input.default_value.as_ref())
            .map(String::as_str)
            .unwrap_or_default();
        if input.required && value.is_empty() {
            return Err(ExecutionError::MissingInput(input.label.clone()));
        }
        if input.kind == InputKind::Number && !value.is_empty() && value.parse::<f64>().is_err() {
            return Err(ExecutionError::InvalidNumber(input.label.clone()));
        }
    }

    let mut output = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("{{") {
        output.push_str(&rest[..start]);
        let after_start = &rest[start + 2..];
        let Some(end) = after_start.find("}}") else {
            output.push_str(&rest[start..]);
            return Ok(output);
        };
        let key = after_start[..end].trim();
        let input = inputs
            .iter()
            .find(|candidate| candidate.key == key)
            .ok_or_else(|| ExecutionError::UnknownInput(key.to_owned()))?;
        let value = values
            .get(key)
            .or(input.default_value.as_ref())
            .map(String::as_str)
            .unwrap_or_default();
        output.push_str(&escape_value(value, platform));
        rest = &after_start[end + 2..];
    }
    output.push_str(rest);
    Ok(output)
}

pub fn build_shell_spec(platform: Platform, privilege: Privilege, body: &str) -> ShellSpec {
    match (platform, privilege) {
        (Platform::Linux, Privilege::Normal) | (Platform::MacOs, Privilege::Normal) => ShellSpec {
            program: "bash".into(),
            args: vec!["-c".into(), body.into()],
            password_on_stdin: false,
            captures_elevated_output: true,
        },
        (Platform::Linux, Privilege::Root) => ShellSpec {
            program: "sudo".into(),
            args: vec![
                "-S".into(),
                "-p".into(),
                String::new(),
                "--".into(),
                "bash".into(),
                "-c".into(),
                body.into(),
            ],
            password_on_stdin: true,
            captures_elevated_output: true,
        },
        (Platform::MacOs, Privilege::Root) => ShellSpec {
            program: "osascript".into(),
            args: vec![
                "-e".into(),
                "on run argv".into(),
                "-e".into(),
                "do shell script (item 1 of argv) with administrator privileges".into(),
                "-e".into(),
                "end run".into(),
                format!("bash -c {}", escape_value(body, Platform::MacOs)),
            ],
            password_on_stdin: false,
            captures_elevated_output: true,
        },
        (Platform::Windows, Privilege::Normal) => ShellSpec {
            program: "powershell.exe".into(),
            args: vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-Command".into(),
                body.into(),
            ],
            password_on_stdin: false,
            captures_elevated_output: true,
        },
        (Platform::Windows, Privilege::Root) => {
            let encoded = powershell_encoded_command(body);
            let argument = format!(
                "$p=Start-Process powershell.exe -Verb RunAs -Wait -PassThru \
                 -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-EncodedCommand','{encoded}'); \
                 exit $p.ExitCode",
            );
            ShellSpec {
                program: "powershell.exe".into(),
                args: vec![
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    argument,
                ],
                password_on_stdin: false,
                captures_elevated_output: false,
            }
        }
    }
}

fn validate_key(key: &str) -> Result<(), ExecutionError> {
    let mut chars = key.chars();
    let valid = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if valid {
        Ok(())
    } else {
        Err(ExecutionError::InvalidInputKey(key.to_owned()))
    }
}

fn escape_value(value: &str, platform: Platform) -> String {
    match platform {
        Platform::Linux | Platform::MacOs => {
            format!("'{}'", value.replace('\'', "'\"'\"'"))
        }
        Platform::Windows => powershell_quote(value),
    }
}

fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn powershell_encoded_command(value: &str) -> String {
    let utf16_le = value
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    STANDARD.encode(utf16_le)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_escape_values_for_each_shell() {
        let inputs = vec![CommandInput {
            key: "path".into(),
            label: "Path".into(),
            kind: InputKind::Path,
            required: true,
            default_value: None,
        }];
        let values = HashMap::from([("path".into(), "a'b c".into())]);

        assert_eq!(
            render_template("cat {{path}}", &inputs, &values, Platform::Linux).unwrap(),
            "cat 'a'\"'\"'b c'"
        );
        assert_eq!(
            render_template("Get-Item {{path}}", &inputs, &values, Platform::Windows).unwrap(),
            "Get-Item 'a''b c'"
        );
    }

    #[test]
    fn rejects_unknown_placeholders() {
        let error =
            render_template("echo {{unknown}}", &[], &HashMap::new(), Platform::Linux).unwrap_err();
        assert!(matches!(error, ExecutionError::UnknownInput(_)));
    }

    #[test]
    fn builds_platform_specific_elevation() {
        let linux = build_shell_spec(Platform::Linux, Privilege::Root, "id");
        assert_eq!(linux.program, "sudo");
        assert!(linux.password_on_stdin);

        let mac = build_shell_spec(Platform::MacOs, Privilege::Root, "id");
        assert_eq!(mac.program, "osascript");
        assert!(!mac.password_on_stdin);

        let windows = build_shell_spec(Platform::Windows, Privilege::Root, "whoami");
        assert_eq!(windows.program, "powershell.exe");
        assert!(windows.args.last().unwrap().contains("RunAs"));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn streams_normal_command_output() {
        let mut command = RegisteredCommand::blank(Privilege::Normal);
        command.bodies.linux = "printf 'hello\\n'; printf 'detail\\n' >&2".into();
        let (sender, mut events) = mpsc::unbounded_channel();
        let (_cancel_sender, cancel) = watch::channel(false);

        let output = execute_streaming(&command, &HashMap::new(), None, sender, cancel)
            .await
            .unwrap();

        assert!(output.success());
        assert_eq!(output.stdout, "hello");
        assert_eq!(output.stderr, "detail");
        assert!(matches!(
            events.recv().await,
            Some(ExecutionEvent::Stdout(_)) | Some(ExecutionEvent::Stderr(_))
        ));
    }
}
