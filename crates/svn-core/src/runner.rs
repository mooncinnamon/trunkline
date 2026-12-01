use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::error::extract_error_codes;
use crate::{SvnError, SvnVersion, locate_svn};

/// Handle to one svn executable. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Svn {
    path: PathBuf,
    /// Passed as `--config-dir`; `None` means svn's default (`~/.subversion`).
    config_dir: Option<PathBuf>,
}

/// A username and password for one server.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials").field("username", &self.username).field("password", &"<redacted>").finish()
    }
}

/// How to authenticate a command that may contact the server. The default
/// uses whatever svn has cached for that server.
#[derive(Debug, Default, Clone, Copy)]
pub struct Auth<'a> {
    /// Sent as `--username` + `--password-from-stdin`, so the password never
    /// appears in argv or the process list.
    pub credentials: Option<&'a Credentials>,
    /// Let svn store `credentials` in its own cache (the macOS Keychain on
    /// this platform). When false, `--no-auth-cache` is passed.
    pub save: bool,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RunOptions<'a> {
    pub cwd: Option<&'a Path>,
    pub auth: Auth<'a>,
}

#[derive(Debug)]
pub struct SvnOutput {
    pub stdout: String,
    pub stderr: String,
}

impl Svn {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), config_dir: None }
    }

    pub fn locate(override_path: Option<&Path>) -> Result<Self, SvnError> {
        locate_svn(override_path).map(Self::new)
    }

    /// Uses a separate svn configuration and credential cache (e.g. in tests).
    pub fn with_config_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.config_dir = Some(dir.into());
        self
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The svn configuration folder this handle uses.
    pub fn config_dir(&self) -> Option<PathBuf> {
        self.config_dir.clone().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".subversion")))
    }

    pub async fn version(&self) -> Result<SvnVersion, SvnError> {
        let out = self.run(["--version", "--quiet"]).await?;
        SvnVersion::parse(&out.stdout)
    }

    /// Runs svn with `args` and returns its output, or `CommandFailed` on a
    /// non-zero exit.
    pub async fn run<I, S>(&self, args: I) -> Result<SvnOutput, SvnError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.run_with(args, RunOptions::default()).await
    }

    pub async fn run_with<I, S>(&self, args: I, opts: RunOptions<'_>) -> Result<SvnOutput, SvnError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.run_with_progress(args, opts, &mut |_| {}).await
    }

    /// Like [`run_with`](Self::run_with), calling `on_line` for each stdout
    /// line as it arrives (e.g. `A    path` during a checkout).
    pub async fn run_with_progress<I, S>(
        &self,
        args: I,
        opts: RunOptions<'_>,
        on_line: &mut (dyn FnMut(&str) + Send),
    ) -> Result<SvnOutput, SvnError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut cmd = self.command();
        if let Some(dir) = opts.cwd {
            cmd.current_dir(dir);
        }
        let credentials = opts.auth.credentials;
        if let Some(creds) = credentials {
            cmd.arg("--username").arg(&creds.username).arg("--password-from-stdin");
            if !opts.auth.save {
                cmd.arg("--no-auth-cache");
            }
        }
        cmd.args(args).stdin(if credentials.is_some() { Stdio::piped() } else { Stdio::null() });

        let mut child = cmd.spawn()?;
        if let Some(creds) = credentials {
            let mut pipe = child.stdin.take().expect("stdin was piped");
            pipe.write_all(creds.password.as_bytes()).await?;
            drop(pipe); // close so svn sees EOF
        }

        let mut stderr_pipe = child.stderr.take().expect("stderr was piped");
        let stderr_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            stderr_pipe.read_to_end(&mut buf).await.map(|_| buf)
        });

        let mut stdout = String::new();
        // Split on raw bytes: output such as a diff of a non-UTF-8 file must
        // not abort the read, so each line is decoded lossily.
        let mut lines = BufReader::new(child.stdout.take().expect("stdout was piped")).split(b'\n');
        while let Some(raw) = lines.next_segment().await? {
            let line = String::from_utf8_lossy(&raw);
            on_line(line.trim_end_matches('\r'));
            stdout.push_str(&line);
            stdout.push('\n');
        }

        let status = child.wait().await?;
        let stderr_bytes = stderr_task.await.map_err(std::io::Error::other)??;
        let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
        if status.success() {
            Ok(SvnOutput { stdout, stderr })
        } else {
            Err(SvnError::CommandFailed { code: status.code(), error_codes: extract_error_codes(&stderr), stderr })
        }
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.path);
        cmd.arg("--non-interactive")
            // Fixed locale: English messages and stable formats for parsing.
            .env("LC_ALL", "en_US.UTF-8")
            .env("LANG", "en_US.UTF-8")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Dropping the future (e.g. a cancelled request) kills svn.
            .kill_on_drop(true);
        if let Some(dir) = &self.config_dir {
            cmd.arg("--config-dir").arg(dir);
        }
        cmd
    }
}
