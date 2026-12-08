use super::*;
use sovra_core::training::{MarkedSource, POOL_SET_FORMAT};

fn overview() -> KnowledgeOverview {
    KnowledgeOverview {
        sources: vec![MarkedSource {
            origin: KnowledgeOrigin::Folder,
            name: "Recipes".into(),
            bytes: 11,
        }],
        more_sources: 0,
        bytes: 11,
        trimmed: false,
    }
}

#[test]
fn the_pool_folder_is_replaced_whole_and_holds_only_the_parts_and_notes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("training");
    let first = write_pool_set(&root, "Soup: boil.", &overview(), 1).unwrap();
    assert_eq!(first.parts, 1);
    assert_eq!(first.bytes, 11);
    let folder = root.join(POOL_SET_FOLDER);
    assert_eq!(
        std::fs::read_to_string(folder.join("part-0001.txt")).unwrap(),
        "Soup: boil."
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(folder.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format"], POOL_SET_FORMAT);
    assert_eq!(manifest["parts"][0]["file"], "part-0001.txt");
    assert_eq!(manifest["parts"][0]["bytes"], 11);

    let long = "Line about bread.\n\n".repeat(POOL_PART_BYTES / 10);
    let long = long.trim_end();
    let second = write_pool_set(&root, long, &overview(), 2).unwrap();
    assert!(second.parts > 1);
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names.len(), second.parts as usize + 2);
    assert!(names.contains(&"README.txt".to_owned()));
    let mut joined = String::new();
    for index in 0..second.parts as usize {
        let part = std::fs::read_to_string(folder.join(pool_part_name(index))).unwrap();
        assert!(part.len() <= POOL_PART_BYTES);
        if !joined.is_empty() {
            joined.push_str("\n\n");
        }
        joined.push_str(&part);
    }
    assert_eq!(joined, long);
    // Nothing half-built or old is left beside it.
    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, vec![std::ffi::OsString::from(POOL_SET_FOLDER)]);
}

#[cfg(unix)]
#[test]
fn something_else_in_the_way_is_never_removed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("training");
    private_directory(&root).unwrap();
    std::fs::write(root.join(POOL_SET_FOLDER), "not ours").unwrap();
    assert!(write_pool_set(&root, "Soup: boil.", &overview(), 1).is_err());
    assert_eq!(
        std::fs::read_to_string(root.join(POOL_SET_FOLDER)).unwrap(),
        "not ours"
    );
}
