use super::*;

/// A fresh folder whose files are settled: nothing in it changed in the last seconds.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("turbo-inputs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::canon::canonicalize(dir).unwrap()
}

fn cached(dir: &Path, inputs: &[&Path]) -> PathBuf {
    let mut seen = Inputs::new();
    inputs.iter().for_each(|path| seen.add(path));
    let cache = dir.join("cache.cjs");
    write(&cache, "code();\n", &seen);
    cache
}

fn set_modified(path: &Path, time: SystemTime) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// The recorded times of the only input of `cache`.
fn recorded_times(cache: &Path) -> (u64, u64) {
    let text = std::fs::read_to_string(cache).unwrap();
    let list: Value = serde_json::from_str(text.rsplit_once(MARK).unwrap().1).unwrap();
    (list[0][2].as_u64().unwrap(), list[0][3].as_u64().unwrap())
}

#[test]
fn a_bundle_is_served_until_an_input_changes() {
    let dir = folder("served");
    let (file, absent) = (dir.join("a.js"), dir.join("absent.js"));
    let sub = dir.join("sub");
    std::fs::write(&file, "one").unwrap();
    std::fs::create_dir(&sub).unwrap();
    let inputs = [&*file, &absent, &sub];
    let cache = cached(&dir, &inputs);
    assert_eq!(read(&cache).as_deref(), Some("code();\n"));

    std::fs::write(&absent, "").unwrap();
    assert_eq!(read(&cache), None, "a path that was missing");
    std::fs::remove_file(&absent).unwrap();
    assert!(read(&cache).is_some());

    std::fs::write(&file, "two").unwrap();
    assert_eq!(read(&cache), None, "the same size");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(read(&cache), None, "a file that is gone");
    std::fs::write(&file, "one").unwrap();
    assert!(read(&cache).is_some(), "the same content again");

    std::fs::remove_dir(&sub).unwrap();
    assert_eq!(read(&cache), None, "a folder that is gone");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_cache_without_a_whole_list_is_not_served() {
    let dir = folder("list");
    let file = dir.join("a.js");
    std::fs::write(&file, "one").unwrap();
    let cache = cached(&dir, &[&file]);
    let text = std::fs::read_to_string(&cache).unwrap();
    let start = text.find(MARK).unwrap();
    for cut in [start, start + 5, start + MARK.len(), text.len() - 1] {
        std::fs::write(&cache, &text[..cut]).unwrap();
        assert_eq!(read(&cache), None, "cut at {cut}");
    }
    for entry in ["[[]]", "[[1]]", r#"[["a",1,2,3,"x",null]]"#, "{}"] {
        std::fs::write(&cache, format!("code();{MARK}{entry}")).unwrap();
        assert_eq!(read(&cache), None, "{entry}");
    }
    assert_eq!(read(&dir.join("no-cache")), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_edit_that_keeps_the_size_and_the_time_is_seen() {
    let dir = folder("kept-time");
    let file = dir.join("a.js");
    let old = SystemTime::now() - Duration::from_secs(1000);
    std::fs::write(&file, "one").unwrap();
    set_modified(&file, old);
    let cache = cached(&dir, &[&file]);
    // recorded while it was fresh: the times say nothing yet
    assert_eq!(recorded_times(&cache), (0, 0));
    std::fs::write(&file, "two").unwrap();
    set_modified(&file, old);
    assert_eq!(read(&cache), None);
    // recorded as settled: the change time tells
    let State::File { len, hash, .. } = observe(&file, None).unwrap() else {
        panic!("a file");
    };
    let meta = std::fs::metadata(&file).unwrap();
    let settled = State::File {
        len,
        hash,
        times: times(&meta),
        real: None,
    };
    assert!(matches!(check(&file, &settled), Check::Same));
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&file, "one").unwrap();
    set_modified(&file, old);
    assert!(matches!(check(&file, &settled), Check::Changed));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_same_content_with_other_times_is_served_and_recorded_again() {
    let dir = folder("moved");
    let file = dir.join("a.js");
    std::fs::write(&file, "one").unwrap();
    let meta = std::fs::metadata(&file).unwrap();
    let state = |times| State::File {
        len: 3,
        times,
        hash: hash(b"one"),
        real: None,
    };
    let other = state((5, 5));
    assert!(matches!(check(&file, &other), Check::Moved(_)));
    let entry = to_json(file.to_str().unwrap(), &other);
    let cache = dir.join("cache.cjs");
    std::fs::write(&cache, format!("code();{}", trailer(vec![entry]))).unwrap();
    assert_eq!(read(&cache).as_deref(), Some("code();"));
    assert_ne!(recorded_times(&cache), (5, 5));
    assert!(matches!(check(&file, &state(times(&meta))), Check::Same));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_link_that_leads_elsewhere_is_a_change_even_with_the_same_content() {
    let dir = folder("link");
    for name in ["a.js", "b.js"] {
        std::fs::write(dir.join(name), "one").unwrap();
    }
    let link = dir.join("link.js");
    std::os::unix::fs::symlink("a.js", &link).unwrap();
    let cache = cached(&dir, &[&link]);
    assert!(read(&cache).is_some());
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("b.js", &link).unwrap();
    assert_eq!(read(&cache), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_list_ends_no_comment_early() {
    let dir = folder("separators");
    let file = dir.join("a\u{2028}b\u{2029}c\nd.js");
    std::fs::write(&file, "one").unwrap();
    let cache = cached(&dir, &[&file]);
    let text = std::fs::read_to_string(&cache).unwrap();
    let list = text.rsplit_once(MARK).unwrap().1;
    assert!(!list.contains(['\u{2028}', '\u{2029}', '\n']), "{list}");
    assert!(read(&cache).is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_metafile_names_the_files_and_what_was_tried_before_them() {
    let dir = folder("metafile");
    for (name, text) in [
        ("i.js", ""),
        ("z/index.js", ""),
        ("alias/q.ts", ""),
        ("package.json", "{}"),
    ] {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let meta = r#"{ "inputs": {
        "i.js": { "imports": [
            { "path": "z/index.js", "original": "./z" },
            { "path": "alias/q.ts", "original": "@/q" },
            { "path": "react", "original": "react", "external": true }
        ] },
        "z/index.js": { "imports": [] },
        "alias/q.ts": { "imports": [] }
    } }"#;
    let later = SystemTime::now() + Duration::from_secs(5);
    let inputs = Inputs::from_metafile(meta, &dir, later).unwrap();
    let state = |name: &str| inputs.seen.get(&dir.join(name)).cloned().flatten();
    for name in ["i.js", "z/index.js", "alias/q.ts", "package.json"] {
        assert!(matches!(state(name), Some(State::File { .. })), "{name}");
    }
    for name in [
        "z.tsx",
        "z.js",
        "z/package.json",
        "z/index.ts",
        "alias/q.tsx",
    ] {
        assert_eq!(state(name), Some(State::Missing), "{name}");
    }
    assert_eq!(state("z"), Some(State::Folder));
    assert_eq!(state("react"), None);
    // a file that changed while esbuild ran may have been read before
    let earlier = SystemTime::now() - Duration::from_secs(5);
    assert!(Inputs::from_metafile(meta, &dir, earlier).is_none());
    assert!(Inputs::from_metafile("{", &dir, later).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_tsconfig_is_an_input_with_what_it_extends() {
    let dir = folder("tsconfig");
    std::fs::create_dir(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{"extends":["./base","./gone"]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("base.json"), r#"{"extends":"./tsconfig.json"}"#).unwrap();
    let mut inputs = Inputs::new();
    inputs.add_tsconfig(&dir.join("src/setup.ts"), &dir.join("tsconfig.json"));
    let names: Vec<_> = inputs
        .seen
        .keys()
        .map(|path| path.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["base.json", "gone.json", "tsconfig.json", "tsconfig.json"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
