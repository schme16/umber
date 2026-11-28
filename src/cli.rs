//! What `umber` does from the command line, besides opening a file in a window.
//!
//!   umber --export project.umber [--preset <name>] [--out <dir>]
//!   umber --send model.glb [--open | --update]
//!
//! `--export` opens the project with its window hidden and writes what **Export to Godot**
//! writes (or, with `--preset`, what **Export texture maps** writes for that preset), then
//! exits: 0 when it wrote, 1 when it couldn't. It still needs a display to draw on, so on a
//! server run it under `xvfb-run`. `--send` hands a model to an Umber that's already running,
//! which updates it when it's the one open and opens it otherwise; when none is running it
//! starts one on the file.

use std::path::PathBuf;

use crate::bridge::Mode;

pub const USAGE: &str = "usage: umber --export <project.umber> [--preset <name>] [--out <folder>]\n       umber --send <model> [--open | --update]";

#[derive(Debug, PartialEq)]
pub struct Export {
    pub project: PathBuf,
    /// A maps preset by name (Godot, Unity URP, Unity HDRP, Unreal, Separate maps, or one of
    /// yours); without one, the whole Export to Godot.
    pub preset: Option<String>,
    /// Where to write: the project's own export folder when it has one, else beside the project.
    pub out: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub struct Send {
    pub file: PathBuf,
    pub mode: Mode,
}

#[derive(Debug, PartialEq)]
pub enum Command {
    Export(Export),
    Send(Send),
}

/// The command the arguments (after the program name) ask for; `Ok(None)` for none of ours.
pub fn parse(args: &[String]) -> Result<Option<Command>, String> {
    let Some(first) = args.first() else { return Ok(None) };
    let mut rest = args[1..].iter();
    match first.as_str() {
        "--export" => {
            let project = PathBuf::from(rest.next().ok_or("--export needs a project file")?);
            let (mut preset, mut out) = (None, None);
            while let Some(a) = rest.next() {
                let mut value = |what: &str| rest.next().cloned().ok_or(format!("{what} needs a value"));
                match a.as_str() {
                    "--preset" => preset = Some(value("--preset")?),
                    "--out" => out = Some(PathBuf::from(value("--out")?)),
                    other => return Err(format!("don't know {other}")),
                }
            }
            Ok(Some(Command::Export(Export { project, preset, out })))
        }
        "--send" => {
            let file = PathBuf::from(rest.next().ok_or("--send needs a model file")?);
            let mut mode = Mode::Auto;
            for a in rest {
                match a.as_str() {
                    "--open" => mode = Mode::Open,
                    "--update" => mode = Mode::Update,
                    other => return Err(format!("don't know {other}")),
                }
            }
            Ok(Some(Command::Send(Send { file, mode })))
        }
        _ => Ok(None),
    }
}

/// The maps preset a name asks for, ignoring case, spaces and dashes: "unity-urp", "Unity URP".
pub fn find_preset(name: &str) -> Option<crate::maps::Preset> {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let want = key(name);
    crate::maps::Preset::ALL.into_iter().find(|p| key(p.name()) == want || (*p == crate::maps::Preset::Separate && want == "separate"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn export_takes_a_project_a_preset_and_a_folder() {
        let got = parse(&args(&["--export", "hero.umber", "--preset", "Unity URP", "--out", "/tmp/maps"])).unwrap();
        assert_eq!(got, Some(Command::Export(Export { project: "hero.umber".into(), preset: Some("Unity URP".into()), out: Some("/tmp/maps".into()) })));
        let plain = parse(&args(&["--export", "hero.umber"])).unwrap();
        assert_eq!(plain, Some(Command::Export(Export { project: "hero.umber".into(), preset: None, out: None })));
        assert!(parse(&args(&["--export"])).is_err());
        assert!(parse(&args(&["--export", "a.umber", "--preset"])).is_err());
        assert!(parse(&args(&["--export", "a.umber", "--wat"])).is_err());
    }

    #[test]
    fn send_takes_a_model_and_a_mode() {
        assert_eq!(parse(&args(&["--send", "a.glb"])).unwrap(), Some(Command::Send(Send { file: "a.glb".into(), mode: Mode::Auto })));
        assert_eq!(parse(&args(&["--send", "a.glb", "--update"])).unwrap(), Some(Command::Send(Send { file: "a.glb".into(), mode: Mode::Update })));
        assert_eq!(parse(&args(&["model.glb"])).unwrap(), None);
        assert_eq!(parse(&[]).unwrap(), None);
    }

    #[test]
    fn presets_are_found_by_name_however_it_is_written() {
        use crate::maps::Preset;
        assert_eq!(find_preset("godot"), Some(Preset::Godot));
        assert_eq!(find_preset("unity-urp"), Some(Preset::UnityUrp));
        assert_eq!(find_preset("Unity HDRP"), Some(Preset::UnityHdrp));
        assert_eq!(find_preset("separate"), Some(Preset::Separate));
        assert_eq!(find_preset("nonsense"), None);
    }
}
