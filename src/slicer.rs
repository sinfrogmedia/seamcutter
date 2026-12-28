//! Finds the slicing programs on this computer and opens files with them.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq)]
pub struct Slicer {
    pub name: String,
    pub path: PathBuf,
}

/// Names, and where they are within the folder for programs. All of them open
/// a file that is given to them.
const KNOWN: [(&str, &str); 5] = [
    ("OrcaSlicer", "OrcaSlicer/orca-slicer.exe"),
    ("Bambu Studio", "Bambu Studio/bambu-studio.exe"),
    ("Snapmaker Orca", "Snapmaker_Orca/snapmaker-orca.exe"),
    ("PrusaSlicer", "Prusa3D/PrusaSlicer/prusa-slicer.exe"),
    ("Creality Print", "Creality/Creality Print/CrealityPrint.exe"),
];

/// Those that are installed.
pub fn installed() -> Vec<Slicer> {
    let place = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let own = place("LOCALAPPDATA").map(|p| p.join("Programs"));
    let folders: Vec<PathBuf> =
        [place("ProgramFiles"), place("ProgramFiles(x86)"), own].into_iter().flatten().collect();
    within(&folders)
}

pub fn within(folders: &[PathBuf]) -> Vec<Slicer> {
    KNOWN
        .iter()
        .filter_map(|(name, file)| {
            let path = folders.iter().map(|f| f.join(file)).find(|p| p.is_file())?;
            Some(Slicer { name: (*name).to_owned(), path })
        })
        .collect()
}

impl Slicer {
    /// One picked by hand, called what its file is called.
    pub fn at(path: PathBuf) -> Self {
        let known = KNOWN.iter().find(|k| path.ends_with(k.1.rsplit('/').next().unwrap_or(k.1)));
        let name = known.map_or_else(
            || path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            |k| k.0.to_owned(),
        );
        Self { name, path }
    }

    pub fn open(&self, file: &Path) -> Result<(), String> {
        let mut program = Command::new(&self.path);
        program.arg(file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // Its own files are looked for beside it.
        if let Some(folder) = self.path.parent() {
            program.current_dir(folder);
        }
        program.spawn().map(drop).map_err(|e| format!("{} didn't start: {e}", self.name))
    }
}

/// Where a file for a slicer goes. It isn't one to keep, but the slicer may
/// read it again, so every model has its own and nothing is deleted.
pub fn handover(title: &str) -> Result<PathBuf, String> {
    let folder = std::env::temp_dir().join("SeamCutter");
    std::fs::create_dir_all(&folder).map_err(|e| format!("Couldn't make a folder: {e}"))?;
    Ok(folder.join(format!("{} pieces.3mf", crate::files::safe_name(title))))
}
