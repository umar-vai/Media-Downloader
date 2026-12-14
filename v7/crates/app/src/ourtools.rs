//! Media Downloader's own tools, kept from version 6: the screen recorder, the audio recorder and
//! the media editor. For now they are version 6's windows, run as a program of their own
//! (`MediaDownloaderTools.exe`, built from `desktop_downloader/tools_launcher.py`) beside this
//! program; each will be written in Rust in its turn.
//!
//! Where the program is: beside this program's own file, else the path in the environment
//! variable `MEDIA_DOWNLOADER_TOOLS` (a `.py` file there is run with `python`, for development).
// On Windows the recorders and the editor are the app's own (rec/); this helper starts
// version 6's Python tools elsewhere.
#![cfg_attr(windows, allow(dead_code))]

use std::path::{Path, PathBuf};
use std::process::Command;

/// One of the tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Screen,
    Audio,
    Editor,
}

impl Tool {
    fn arg(self) -> &'static str {
        match self {
            Tool::Screen => "screen",
            Tool::Audio => "audio",
            Tool::Editor => "editor",
        }
    }
}

const PROGRAM: &str = if cfg!(windows) {
    "MediaDownloaderTools.exe"
} else {
    "MediaDownloaderTools"
};

fn program() -> Option<PathBuf> {
    if let Some(beside) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(PROGRAM)))
        .filter(|p| p.is_file())
    {
        return Some(beside);
    }
    std::env::var_os("MEDIA_DOWNLOADER_TOOLS")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

fn command_for(program: &Path) -> Command {
    let is_script = program
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("py"));
    if is_script {
        let mut cmd = Command::new(if cfg!(windows) { "python" } else { "python3" });
        cmd.arg(program);
        if let Some(dir) = program.parent() {
            cmd.current_dir(dir);
        }
        cmd
    } else {
        Command::new(program)
    }
}

/// Start `tool`, saving into `folder`, with `file` for the editor. `Err` holds what to tell the
/// person when it can't start.
pub fn start(tool: Tool, folder: Option<&Path>, file: Option<&Path>) -> Result<(), String> {
    if crate::hands_off() {
        tracing::info!("tool {} (off-screen or a test, not started)", tool.arg());
        return Ok(());
    }
    let Some(program) = program() else {
        return Err(crate::i18n::fmt(
            crate::i18n::t(
                "The recorders and the editor need {program} beside Media Downloader. Install Media Downloader again to bring it back.",
            ),
            &[("program", PROGRAM)],
        ));
    };
    let mut cmd = command_for(&program);
    cmd.arg("--tool").arg(tool.arg());
    if let Some(folder) = folder {
        cmd.arg("--output").arg(folder);
    }
    if let Some(file) = file {
        cmd.arg(file);
    }
    match cmd.spawn() {
        Ok(_) => Ok(()),
        Err(e) => {
            tracing::warn!("{}: {e}", program.display());
            Err(crate::i18n::fmt(
                crate::i18n::t("{program} could not start: {error}"),
                &[("program", PROGRAM), ("error", &e.to_string())],
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_run_with_python_and_programs_directly() {
        let script = command_for(Path::new("C:/x/tools_launcher.py"));
        assert!(script.get_program().to_string_lossy().starts_with("python"));
        let exe = command_for(Path::new("C:/x/MediaDownloaderTools.exe"));
        assert!(exe.get_program().to_string_lossy().ends_with(".exe"));
    }
}
