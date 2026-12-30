//! Installing SeamCutter: putting its files into a folder, telling Windows about
//! them, and taking all of that away again. Used by the setup program.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const PROGRAM: &str = "SeamCutter.exe";
pub const UNINSTALLER: &str = "Uninstall.exe";
/// Where projects go unless the user picks another place.
pub const PROJECTS: &str = "Projects";
/// Everything that is ever put into the folder, and so may be taken out.
const FILES: [&str; 5] =
    [PROGRAM, UNINSTALLER, "README.md", "LICENSE", "THIRD-PARTY-LICENSES.txt"];
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SeamCutter";
const TYPES: &str = r"Software\Classes";
/// The kind of file that projects are.
const KIND: &str = "SeamCutter.Project";

/// What the user chose, or what is known about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub folder: PathBuf,
    /// A shortcut on the desktop.
    pub desktop: bool,
    /// For everyone who uses the computer, which needs an administrator.
    pub everyone: bool,
}

/// The files that come at the end of the setup program, as a zip.
pub struct Package {
    /// The program without them.
    bare: Vec<u8>,
    files: Vec<(String, Vec<u8>)>,
}

impl Package {
    pub fn read(program: &[u8]) -> Result<Self, String> {
        const DAMAGED: &str = "This setup file is damaged. Please download it again.";
        let start = package_start(program).ok_or(DAMAGED)?;
        let (bare, zip) = program.split_at(start);
        let bare = bare.to_vec();
        let mut zip = zip::ZipArchive::new(Cursor::new(zip)).map_err(|_| DAMAGED)?;
        let mut files = Vec::new();
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).map_err(|_| DAMAGED)?;
            let name = file.name().to_owned();
            // Nothing else has a place in the folder.
            if !FILES.contains(&name.as_str()) || name == UNINSTALLER {
                return Err(DAMAGED.into());
            }
            let mut data = Vec::new();
            file.read_to_end(&mut data).map_err(|_| DAMAGED)?;
            files.push((name, data));
        }
        if !files.iter().any(|f| f.0 == PROGRAM && f.1.starts_with(b"MZ")) {
            return Err(DAMAGED.into());
        }
        Ok(Self { bare, files })
    }

    /// Puts the files into the folder. Those of an older version are replaced,
    /// also while that is running; nothing else in there is touched.
    pub fn unpack(&self, folder: &Path) -> Result<(), String> {
        let failed = |path: &Path, e: std::io::Error| format!("Couldn't write {}: {e}", path.display());
        std::fs::create_dir_all(folder).map_err(|e| failed(folder, e))?;
        let own = (UNINSTALLER.to_owned(), self.bare.clone());
        for (name, data) in self.files.iter().chain([&own]) {
            let path = folder.join(name);
            let new = path.with_extension("new");
            std::fs::write(&new, data).map_err(|e| failed(&new, e))?;
            let _ = std::fs::remove_file(old(&path));
            if path.exists() && std::fs::rename(&new, &path).is_err() {
                // Windows lets a running program be renamed, but not replaced.
                std::fs::rename(&path, old(&path)).map_err(|e| failed(&path, e))?;
            }
            if new.exists() {
                std::fs::rename(&new, &path).map_err(|e| {
                    let _ = std::fs::rename(old(&path), &path);
                    let _ = std::fs::remove_file(&new);
                    failed(&path, e)
                })?;
            }
        }
        let projects = folder.join(PROJECTS);
        std::fs::create_dir_all(&projects).map_err(|e| failed(&projects, e))
    }
}

/// Where the zip at the end of the setup program starts. Its last 22 bytes tell
/// how long it is. Looking for it instead goes wrong: this program can read zips,
/// so the marks they have are also in its own code.
fn package_start(program: &[u8]) -> Option<usize> {
    let end = program.len().checked_sub(22)?;
    let number = |at: usize| Some(u32::from_le_bytes(program[end + at..][..4].try_into().ok()?) as usize);
    if !program[end..].starts_with(b"PK\x05\x06") {
        return None;
    }
    end.checked_sub(number(12)?)?.checked_sub(number(16)?)
}

/// The name of a file that was replaced while it was in use.
fn old(path: &Path) -> PathBuf {
    path.with_extension(match path.extension() {
        Some(e) => format!("old.{}", e.to_string_lossy()),
        None => "old".into(),
    })
}

/// Where Windows keeps programs that everyone can use.
pub fn usual_folder() -> PathBuf {
    let base = std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
    Path::new(&base).join("SeamCutter")
}

/// Why a folder can't be used, if so.
pub fn trouble(folder: &Path) -> Option<&'static str> {
    let text = folder.to_string_lossy();
    if !folder.is_absolute() || text.contains(['"', '\n', '\r']) {
        return Some("Please choose a whole path, such as C:\\Program Files\\SeamCutter.");
    }
    if folder.parent().is_none() {
        return Some("Please choose a folder, not a whole drive.");
    }
    if folder.is_file() {
        return Some("There is a file with that name.");
    }
    let ours = folder.join(PROGRAM).exists();
    // Projects stay when the program is removed, and it can be put back to them.
    let full = std::fs::read_dir(folder).is_ok_and(|mut d| d.any(|f| f.is_ok_and(|f| f.file_name() != PROJECTS)));
    (full && !ours).then_some("There are other files in that folder. Please choose a new or empty one.")
}

/// Whether this user may put files there without being an administrator.
pub fn writable(folder: &Path) -> bool {
    let Some(there) = folder.ancestors().find(|f| f.is_dir()) else { return false };
    let test = there.join(format!("seamcutter-{}.tmp", std::process::id()));
    let fine = std::fs::write(&test, "").is_ok();
    let _ = std::fs::remove_file(&test);
    fine
}

/// Whether the program was put there by the setup program.
pub fn is_installed(folder: &Path) -> bool {
    folder.join(UNINSTALLER).is_file() && folder.join(PROGRAM).is_file()
}

/// The projects folder of the running program, if it was installed.
pub fn projects() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let folder = program.parent()?;
    Some(folder.join(PROJECTS)).filter(|p| is_installed(folder) && p.is_dir())
}

/// A program that is part of Windows, run without a window.
fn tool(name: &str) -> Command {
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut command = Command::new(Path::new(&system).join("System32").join(name));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    command
}

fn run(command: &mut Command) -> Result<(), String> {
    let out = command.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
}

fn powershell(script: &str) -> Command {
    let mut command = tool(r"WindowsPowerShell\v1.0\powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    command
}

fn root(everyone: bool) -> &'static str {
    if everyone { "HKLM" } else { "HKCU" }
}

/// Everything that is written to the registry: key, name and value.
fn entries(choice: &Choice, version: &str) -> Vec<(String, &'static str, String)> {
    let at = |name: &str| choice.folder.join(name).to_string_lossy().into_owned();
    let key = |path: &str| format!(r"{}\{path}", root(choice.everyone));
    let own = |name, value: String| (key(KEY), name, value);
    let kind = |path: &str| key(&format!(r"{TYPES}\{KIND}{path}"));
    vec![
        own("DisplayName", "SeamCutter".into()),
        own("DisplayVersion", version.into()),
        own("Publisher", "sinfrogmedia".into()),
        own("DisplayIcon", at(PROGRAM)),
        own("InstallLocation", choice.folder.to_string_lossy().into_owned()),
        own("UninstallString", format!("\"{}\"", at(UNINSTALLER))),
        own("URLInfoAbout", env!("CARGO_PKG_REPOSITORY").into()),
        (key(&format!(r"{TYPES}\.{}", crate::project::EXTENSION)), "", KIND.into()),
        (kind(""), "", "SeamCutter project".into()),
        (kind(r"\DefaultIcon"), "", at(PROGRAM)),
        (kind(r"\shell\open\command"), "", format!("\"{}\" \"%1\"", at(PROGRAM))),
    ]
}

/// Tells Windows about the program: the list of installed ones, the start menu,
/// and what opens projects.
pub fn register(choice: &Choice, version: &str) -> Result<(), String> {
    for (key, name, value) in entries(choice, version) {
        let mut reg = tool("reg.exe");
        reg.args(["add", &key, "/f", "/t", "REG_SZ", "/d", &value]);
        if name.is_empty() { reg.arg("/ve") } else { reg.args(["/v", name]) };
        run(&mut reg).map_err(|e| format!("Couldn't add SeamCutter to Windows' list of programs: {e}"))?;
    }
    if choice.everyone {
        // Program Files is closed to normal users, so this one folder is
        // opened for them. S-1-5-32-545 are the users in every language.
        let mut open = tool("icacls.exe");
        open.arg(choice.folder.join(PROJECTS)).args(["/grant", "*S-1-5-32-545:(OI)(CI)M"]);
        run(&mut open).map_err(|e| format!("Couldn't open the Projects folder for saving: {e}"))?;
    }
    links(choice, true, choice.desktop)
}

/// Makes the shortcuts in the start menu and on the desktop. Where one isn't
/// wanted it is removed, if it leads to this program.
fn links(choice: &Choice, menu: bool, desktop: bool) -> Result<(), String> {
    const SCRIPT: &str = "$ErrorActionPreference = 'Stop'
        $places = if ($env:SC_ALL -eq '1') { 'CommonPrograms', 'CommonDesktopDirectory' } else { 'Programs', 'DesktopDirectory' }
        $wanted = $env:SC_MENU, $env:SC_DESKTOP
        $shell = New-Object -ComObject WScript.Shell
        foreach ($i in 0, 1) {
            $at = Join-Path ([Environment]::GetFolderPath($places[$i])) 'SeamCutter.lnk'
            if ($wanted[$i] -eq '1') {
                $link = $shell.CreateShortcut($at)
                $link.TargetPath = $env:SC_PROGRAM
                $link.WorkingDirectory = $env:SC_FOLDER
                $link.Description = 'Cut and paint 3D models for printing'
                $link.Save()
            } elseif ((Test-Path -LiteralPath $at) -and $shell.CreateShortcut($at).TargetPath -eq $env:SC_PROGRAM) {
                Remove-Item -LiteralPath $at
            }
        }";
    let flag = |on: bool| if on { "1" } else { "0" };
    let mut make = powershell(SCRIPT);
    make.env("SC_ALL", flag(choice.everyone)).env("SC_MENU", flag(menu)).env("SC_DESKTOP", flag(desktop));
    make.env("SC_PROGRAM", choice.folder.join(PROGRAM)).env("SC_FOLDER", &choice.folder);
    run(&mut make).map_err(|e| format!("Couldn't make the shortcuts: {e}"))
}

/// Whether there is a shortcut to this program on the desktop.
pub fn on_desktop(folder: &Path) -> bool {
    let mut look = powershell(
        "$shell = New-Object -ComObject WScript.Shell
        foreach ($place in 'CommonDesktopDirectory', 'DesktopDirectory') {
            $at = Join-Path ([Environment]::GetFolderPath($place)) 'SeamCutter.lnk'
            if ((Test-Path -LiteralPath $at) -and $shell.CreateShortcut($at).TargetPath -eq $env:SC_PROGRAM) { exit 0 }
        }
        exit 1",
    );
    look.env("SC_PROGRAM", folder.join(PROGRAM)).status().is_ok_and(|s| s.success())
}

/// Takes the program away again, but leaves the projects. What is missing
/// already is no reason to stop.
pub fn remove(folder: &Path, everyone: bool) -> Result<(), String> {
    if !is_installed(folder) {
        return Err(format!("SeamCutter isn't installed in {}.", folder.display()));
    }
    let program = folder.join(PROGRAM);
    if let Err(e) = std::fs::remove_file(&program) {
        return Err(format!("Couldn't remove SeamCutter: {e}. Is it still open?"));
    }
    let choice = Choice { folder: folder.to_owned(), desktop: false, everyone };
    let _ = links(&choice, false, false);
    let root = root(everyone);
    for path in [KEY.to_owned(), format!(r"{TYPES}\{KIND}"), format!(r"{TYPES}\.{}", crate::project::EXTENSION)] {
        let _ = run(tool("reg.exe").args(["delete", &format!(r"{root}\{path}"), "/f"]));
    }
    for name in FILES {
        let path = folder.join(name);
        let _ = std::fs::remove_file(old(&path));
        // This one may be what is running, which can be moved but not deleted.
        if std::fs::remove_file(&path).is_err() && path.exists() {
            let away = std::env::temp_dir().join(format!("seamcutter-removed-{}.exe", std::process::id()));
            let _ = std::fs::rename(&path, away);
        }
    }
    // These only go if there is nothing in them.
    let _ = std::fs::remove_dir(folder.join(PROJECTS));
    let _ = std::fs::remove_dir(folder);
    Ok(())
}

/// Runs a program as an administrator, which Windows asks the user about, and
/// waits for it. Gives what it ended with, or nothing if the user said no.
pub fn run_as_admin(program: &Path, words: &[&str]) -> Option<i32> {
    // Folders have no quotes in their names, and never end with a backslash.
    let words: Vec<_> = words.iter().map(|w| format!("\"{}\"", w.trim_end_matches('\\'))).collect();
    let mut ask = powershell(
        "try { $p = Start-Process -FilePath $env:SC_PROGRAM -ArgumentList $env:SC_WORDS -Verb RunAs -Wait -PassThru -ErrorAction Stop }
        catch { exit 1223 }
        exit $p.ExitCode",
    );
    ask.env("SC_PROGRAM", program).env("SC_WORDS", words.join(" "));
    ask.status().ok()?.code().filter(|code| *code != 1223)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// With the marks of a zip in it, as the real one has them.
    const SETUP: &[u8] = b"MZ the setup PK\x03\x04 PK\x01\x02 PK\x06\x06 PK\x06\x07 PK\x05\x06\0\0\0\0 program";

    fn package(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        let mut all = SETUP.to_vec();
        all.extend(zip.finish().unwrap().into_inner());
        all
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("seamcutter setup {name} {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn files_are_put_in_and_replaced_but_projects_stay() {
        let folder = folder("files");
        assert_eq!(trouble(&folder), None);
        let first = Package::read(&package(&[(PROGRAM, b"MZ one"), ("LICENSE", b"free")])).unwrap();
        first.unpack(&folder).unwrap();
        assert!(is_installed(&folder));
        assert_eq!(std::fs::read(folder.join(UNINSTALLER)).unwrap(), SETUP);
        let mine = folder.join(PROJECTS).join("mine.seamcut");
        std::fs::write(&mine, "work").unwrap();
        // Installing over it is fine.
        assert_eq!(trouble(&folder), None);
        Package::read(&package(&[(PROGRAM, b"MZ two")])).unwrap().unpack(&folder).unwrap();
        assert_eq!(std::fs::read(folder.join(PROGRAM)).unwrap(), b"MZ two");
        assert_eq!(std::fs::read(&mine).unwrap(), b"work");
        let names = std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(names, 4, "nothing is left over");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn other_files_and_damaged_packages_are_refused() {
        assert!(Package::read(b"MZ nothing in it").is_err());
        assert!(Package::read(&package(&[("LICENSE", b"free")])).is_err());
        for name in ["../SeamCutter.exe", "other.dll", UNINSTALLER] {
            assert!(Package::read(&package(&[(PROGRAM, b"MZ"), (name, b"MZ")])).is_err());
        }
    }

    #[test]
    fn folders_with_other_things_are_refused() {
        let folder = folder("other");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(trouble(&folder), None);
        assert!(writable(&folder) && writable(&folder.join("new").join("deeper")));
        std::fs::create_dir_all(folder.join(PROJECTS)).unwrap();
        assert_eq!(trouble(&folder), None, "projects of an earlier one are fine");
        std::fs::write(folder.join("photo.jpg"), "").unwrap();
        assert!(trouble(&folder).is_some());
        for bad in ["SeamCutter", r"C:\", ""] {
            assert!(trouble(Path::new(bad)).is_some(), "{bad}");
        }
        assert!(remove(&folder, false).is_err() && folder.join("photo.jpg").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
