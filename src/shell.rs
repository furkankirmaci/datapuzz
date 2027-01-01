//! Runs the commands of tests and proofs.

use std::fs;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};

use anyhow::{Context, Result, bail};

use crate::files::private_dir;
use crate::policy::Policy;

/// The command in `cmd` on Windows, and in `sh` elsewhere.
pub(crate) fn shell(command: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut shell = Command::new("cmd");
        shell.raw_arg(format!("/D /S /C \"{command}\""));
        shell
    }
    #[cfg(not(windows))]
    {
        let mut shell = Command::new("sh");
        shell.arg("-c").arg(command);
        shell
    }
}

/// The program that starts containers.
fn starter() -> Result<&'static str> {
    let works = |p: &&str| Command::new(p).arg("version").output().is_ok_and(|o| o.status.success());
    ["docker", "podman"]
        .into_iter()
        .find(works)
        .context("a container needs Docker or Podman, and it must run")
}

/// The command in a container: no network, no rights, and nothing that it can change but `/tmp`.
fn contained(
    starter: &str,
    image: &str,
    name: &str,
    command: &str,
    root: &Path,
    policy: &Policy,
) -> Result<Command> {
    let root = std::path::absolute(root)?;
    let mut out = Command::new(starter);
    out.args(["run", "--rm", "--network", "none", "--read-only", "--tmpfs", "/tmp", "--cap-drop", "ALL"]);
    out.args([
        "--security-opt",
        "no-new-privileges",
        "--pids-limit",
        "256",
        "--memory",
        "2g",
        "-e",
        "HOME=/tmp",
    ]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let owner = fs::metadata(&root)?;
        out.args(["--user", &format!("{}:{}", owner.uid(), owner.gid())]);
    }
    // It can have the token of a CI system in it, and a proof has no business there.
    if root.join(".git").is_dir() {
        out.args(["--tmpfs", "/work/.git"]);
    }
    out.args(["--name", name, "-v", &format!("{}:/work:ro", root.display()), "-w", "/work"]);
    for (folder, place) in &policy.lent {
        let folder = std::path::absolute(folder)?;
        out.args(["-v", &format!("{}:/work/{place}:ro", folder.display())]);
    }
    out.args(["--entrypoint", "sh", image, "-c", command]);
    Ok(out)
}

/// Looks whether containers start, so that a proof is not blamed if they do not.
pub(crate) fn ready(policy: &Policy) -> Result<()> {
    let Some(image) = policy.container.as_ref().filter(|_| policy.unread) else { return Ok(()) };
    if image.is_empty() || image.starts_with('-') {
        bail!("'{image}' is not the name of an image");
    }
    let place = private_dir("output")?;
    let out = contained(starter()?, image, &name_of(&place), "true", &place, policy)
        .and_then(|mut c| Ok(c.output()?));
    let _ = fs::remove_dir_all(&place);
    let out = out?;
    if !out.status.success() {
        bail!("the container {image} does not start: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

fn name_of(place: &Path) -> String {
    place.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Runs a command. Gives its status, or none if it took too long, and all that it said.
pub(crate) fn output(command: &str, root: &Path, policy: &Policy) -> Result<(Option<ExitStatus>, String)> {
    // Into a file, because a program that the test leaves behind would keep a pipe open.
    let path = private_dir("output")?;
    let image = policy.container.as_ref().filter(|_| policy.unread);
    let start = || -> Result<_> {
        let file = path.join("output");
        let out = fs::File::create(&file)?;
        let starter = image.map(|_| starter()).transpose()?;
        let mut shell = match (image, starter) {
            (Some(image), Some(starter)) => {
                contained(starter, image, &name_of(&path), command, root, policy)?
            }
            _ => shell(command),
        };
        policy.limit(&mut shell);
        shell.current_dir(root).stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out);
        let status = policy.wait(&mut shell.spawn()?)?;
        // Without the program that started it, the container would go on.
        if let (None, Some(starter)) = (status, starter) {
            let _ = Command::new(starter).args(["kill", &name_of(&path)]).output();
        }
        Ok((status, String::from_utf8_lossy(&fs::read(file)?).into_owned()))
    };
    let result = start();
    let _ = fs::remove_dir_all(&path);
    result
}

/// Runs a test, and says what went wrong, if anything.
pub(crate) fn run(command: &str, root: &Path, policy: &Policy) -> Option<String> {
    match output(command, root, policy) {
        Err(e) => Some(e.to_string()),
        Ok((None, _)) => Some(format!("stopped after {} seconds", policy.timeout.unwrap_or_default())),
        Ok((Some(status), _)) if status.success() => None,
        Ok((Some(status), text)) => {
            let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("no output");
            Some(format!("{} ({status})", last.trim()))
        }
    }
}
