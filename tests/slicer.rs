use seamcutter::slicer::{Slicer, handover, within};

#[test]
fn installed_ones_are_found_in_order() {
    let root = std::env::temp_dir().join("seamcutter slicer test");
    for file in ["Bambu Studio/bambu-studio.exe", "OrcaSlicer/orca-slicer.exe"] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    let found = within(&[root.join("nothing"), root.clone()]);
    let names: Vec<_> = found.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["OrcaSlicer", "Bambu Studio"]);
    assert_eq!(Slicer::at(found[0].path.clone()).name, "OrcaSlicer");
    assert_eq!(Slicer::at("C:/tools/my slicer.exe".into()).name, "my slicer");
    // An empty file is no program.
    assert!(found[0].open(&root).is_err());
}

#[test]
fn handed_over_files_have_safe_names() {
    let path = handover("a/b: c?").unwrap();
    assert!(path.parent().unwrap().is_dir());
    let name = path.file_name().unwrap().to_string_lossy();
    assert!(name.ends_with(" pieces.3mf") && !name.contains(['/', ':', '?']), "{name}");
}
