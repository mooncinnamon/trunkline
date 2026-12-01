//! External three-way merge tools for text conflicts.
//!
//! Tools are found at fixed locations, because an app started from Finder
//! does not get the shell's PATH, and are started with an argument list (no
//! shell). The app never resolves the conflict when a tool exits: exit codes
//! differ between tools, so the user marks the file resolved.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MergeTool {
    pub id: String,
    pub name: String,
}

/// The inputs of a text conflict. `merged` is the conflicted file itself.
pub struct MergeFiles<'a> {
    pub base: &'a Path,
    pub mine: &'a Path,
    pub theirs: &'a Path,
    pub merged: &'a Path,
}

struct Known {
    id: &'static str,
    name: &'static str,
    locate: fn() -> Option<PathBuf>,
    args: fn(&MergeFiles) -> Vec<String>,
}

const KNOWN: &[Known] = &[
    Known { id: "vscode", name: "Visual Studio Code", locate: locate_vscode, args: vscode_args },
    Known { id: "filemerge", name: "FileMerge (Xcode)", locate: locate_filemerge, args: filemerge_args },
];

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `code --merge <input1> <input2> <base> <result>`: mine as input 1, the
/// incoming version as input 2.
fn vscode_args(f: &MergeFiles) -> Vec<String> {
    vec!["--new-window".into(), "--merge".into(), s(f.mine), s(f.theirs), s(f.base), s(f.merged)]
}

/// `opendiff <left> <right> -ancestor <base> -merge <result>`.
fn filemerge_args(f: &MergeFiles) -> Vec<String> {
    vec![s(f.mine), s(f.theirs), "-ancestor".into(), s(f.base), "-merge".into(), s(f.merged)]
}

fn first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn locate_vscode() -> Option<PathBuf> {
    let bundle = "Visual Studio Code.app/Contents/Resources/app/bin/code";
    first_existing(&[
        PathBuf::from("/opt/homebrew/bin/code"),
        PathBuf::from("/usr/local/bin/code"),
        Path::new("/Applications").join(bundle),
        home().join("Applications").join(bundle),
    ])
}

/// FileMerge ships only with the full Xcode; `/usr/bin/opendiff` exists
/// without it but just asks to install Xcode.
fn locate_filemerge() -> Option<PathBuf> {
    let has_filemerge = std::fs::read_dir("/Applications").ok()?.flatten().any(|e| {
        e.file_name().to_string_lossy().starts_with("Xcode")
            && e.path().join("Contents/Applications/FileMerge.app").is_dir()
    });
    let opendiff = PathBuf::from("/usr/bin/opendiff");
    (has_filemerge && opendiff.is_file()).then_some(opendiff)
}

/// Tools installed on this Mac, in order of preference.
pub fn available() -> Vec<MergeTool> {
    KNOWN
        .iter()
        .filter(|k| (k.locate)().is_some())
        .map(|k| MergeTool { id: k.id.into(), name: k.name.into() })
        .collect()
}

/// The program and arguments for tool `id`, or `None` if it is unknown or
/// not installed.
pub fn command_for(id: &str, files: &MergeFiles) -> Option<(PathBuf, Vec<String>)> {
    let known = KNOWN.iter().find(|k| k.id == id)?;
    Some(((known.locate)()?, (known.args)(files)))
}

/// Starts `program` without waiting for it. A thread reaps it when it exits.
pub fn launch(program: &Path, args: &[String]) -> std::io::Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn files(names: &[PathBuf; 4]) -> MergeFiles<'_> {
        MergeFiles { base: &names[0], mine: &names[1], theirs: &names[2], merged: &names[3] }
    }

    #[test]
    fn argument_order_per_tool() {
        let p = [PathBuf::from("/w/a.r1"), PathBuf::from("/w/a.mine"), PathBuf::from("/w/a.r2"), PathBuf::from("/w/a")];
        let f = files(&p);
        assert_eq!(vscode_args(&f), ["--new-window", "--merge", "/w/a.mine", "/w/a.r2", "/w/a.r1", "/w/a"]);
        assert_eq!(filemerge_args(&f), ["/w/a.mine", "/w/a.r2", "-ancestor", "/w/a.r1", "-merge", "/w/a"]);
        assert!(command_for("no-such-tool", &f).is_none());
    }

    /// A stand-in tool that takes VS Code's arguments and writes the result
    /// file, like a user saving the merge.
    #[test]
    fn launches_tool_with_files_and_does_not_wait() {
        let dir = tempfile::tempdir().unwrap();
        // Run through /bin/sh rather than executing the freshly written file,
        // so the test does not depend on exec timing of a new script.
        let stub = dir.path().join("fake-merge.sh");
        std::fs::write(&stub, "sleep 0.2\ncat \"$3\" > \"$6\"\necho merged >> \"$6\"\n").unwrap();

        let names = ["base", "mine", "theirs", "merged"].map(|n| dir.path().join(n));
        for n in &names {
            std::fs::write(n, format!("{}\n", n.file_name().unwrap().to_string_lossy())).unwrap();
        }
        let f = files(&names);

        let start = Instant::now();
        let mut args = vec![stub.to_string_lossy().into_owned()];
        args.extend(vscode_args(&f));
        launch(Path::new("/bin/sh"), &args).unwrap();
        assert!(start.elapsed() < Duration::from_millis(150), "launch must not wait for the tool");

        while start.elapsed() < Duration::from_secs(10) {
            if std::fs::read_to_string(&names[3]).unwrap() == "mine\nmerged\n" {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("tool did not write the merged file: {:?}", std::fs::read_to_string(&names[3]));
    }
}
