use super::*;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("turbo-deps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(crate::canon::canonicalize(dir).unwrap())
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn report(&self) -> Report {
        Report::new(self.0.join("deps.json"), self.0.clone())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn paths_are_relative_to_the_root_and_absolute_outside_it() {
    let folder = Folder::new("names");
    let report = folder.report();
    assert_eq!(report.name(&folder.0.join("src/pay.ts")), "src/pay.ts");
    assert_eq!(report.name(Path::new("/other/pay.ts")), "/other/pay.ts");
}

#[test]
fn the_hash_is_of_the_content_only() {
    let folder = Folder::new("hash");
    let path = folder.file("pay.js", "content");
    let time = SystemTime::now() - std::time::Duration::from_secs(1000);
    let first = state(&path);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(time).unwrap();
    let second = state(&path);
    assert_ne!(first, second);
    assert_eq!(content_hash(&first), content_hash(&second));
    assert_eq!(
        content_hash(&first),
        Some("ed7002b439e9ac845f22357d822bac1444730fbdb6016d3ec9432297b9ec9f73")
    );
    assert_eq!(content_hash("<turbo-test:unreadable>"), None);
    assert_eq!(state(&folder.0.join("absent.js")), MISSING);
    assert_eq!(state(&folder.0), "");
}

#[test]
fn a_file_seen_in_two_states_makes_the_list_incomplete() {
    let folder = Folder::new("two-states");
    let path = folder.file("pay.js", "");
    let mut test = Test::default();
    let report = folder.report();
    report.add_file(&mut test, &path, "1:aa", "file");
    report.add_file(&mut test, &path, "2:aa", "module");
    assert!(test.why.is_empty(), "{:?}", test.why);
    assert_eq!(test.deps["pay.js"].kind, "module");
    report.add_file(&mut test, &path, "2:bb", "file");
    assert_eq!(test.deps["pay.js"].kind, "module");
    assert!(test.why.contains("a file changed during the run"));
}

#[test]
fn a_link_is_listed_with_its_target_and_the_content_behind_it() {
    let folder = Folder::new("link");
    let real = folder.file("real/pay.js", "content");
    let link = folder.0.join("pay.js");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let deps = Fingerprints::from([
        (format!("{RESOLUTION}{}", key(&link)), key(&real)),
        (key(&real), state(&real)),
    ]);
    let mut test = Test::default();
    folder.report().add_deps(&mut test, &deps);
    assert!(test.why.is_empty(), "{:?}", test.why);
    let dep = &test.deps["pay.js"];
    assert_eq!(dep.target.as_deref(), Some("real/pay.js"));
    assert_eq!(dep.hash, test.deps["real/pay.js"].hash);
    assert_eq!(test.deps["real/pay.js"].target, None);
}

#[test]
fn resolver_probes_list_missing_files_and_folders() {
    let folder = Folder::new("probes");
    folder.file("there.js", "");
    folder.file("folder/index.js", "");
    let probe = |name: &str| format!("{CANDIDATE}{}", key(&folder.0.join(name)));
    let deps = Fingerprints::from([
        (probe("absent.ts"), MISSING.into()),
        (probe("folder"), "directory".into()),
        (probe("there.js"), "file".into()),
        (
            format!("{RESOLUTION}{}", key(&folder.0.join("gone.js"))),
            MISSING.into(),
        ),
        (UNRESOLVED.into(), String::new()),
        (
            key(&folder.0.join("dark.js")),
            "<turbo-test:unreadable>".into(),
        ),
    ]);
    let mut test = Test::default();
    folder.report().add_deps(&mut test, &deps);
    let kinds: Vec<_> = test
        .deps
        .iter()
        .map(|(p, d)| (p.as_str(), d.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("absent.ts", "missing"),
            ("folder", "folder"),
            ("gone.js", "missing"),
            ("there.js", "module")
        ]
    );
    assert_eq!(test.deps["absent.ts"].hash, None);
    let why: Vec<_> = test.why.iter().map(String::as_str).collect();
    assert_eq!(why, ["a dependency could not be read"]);
}

#[test]
fn a_native_nobody_placed_is_a_gap() {
    assert!(way_of("__ttAddedLater").is_none());
    assert!(!is_placed("__ttAddedLater"));
    assert!(matches!(way_of("__ttSha1"), Some(Way::Known)));
}

#[test]
fn only_an_earlier_list_may_be_replaced() {
    let folder = Folder::new("replace");
    let report = folder.report();
    assert!(is_replaceable(&report.target));
    assert_eq!(report.write(), 0);
    assert!(is_replaceable(&report.target));
    assert!(is_replaceable(&folder.file("empty", "")));
    for text in ["test('a', () => {});", "{}", r#"{"version":1,"tests":[]}"#] {
        assert!(!is_replaceable(&folder.file("other", text)), "{text}");
    }
    assert!(!is_replaceable(&folder.0));
    assert!(!is_replaceable(Path::new("/dev/null")));
}

#[test]
fn a_list_goes_through_a_link_and_keeps_the_mode_of_the_file() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let folder = Folder::new("through");
    let real = folder.file("out/real.json", "");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
    let report = folder.report();
    symlink("out/real.json", &report.target).unwrap();
    // an empty file, an earlier list, and a link that leads to nothing yet
    for _ in 0..2 {
        assert_eq!(report.write(), 0);
        assert!(is_list(&real));
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    std::fs::remove_file(&real).unwrap();
    assert_eq!(report.write(), 0);
    assert!(is_list(&real));
    assert!(report.target.is_symlink());
    assert_eq!(std::fs::read_dir(folder.0.join("out")).unwrap().count(), 1);
}

#[test]
fn a_missing_path_has_the_real_path_it_would_have() {
    use std::os::unix::fs::symlink;
    let folder = Folder::new("would-be");
    folder.file("real/there.js", "");
    symlink("real", folder.0.join("link")).unwrap();
    symlink("link/gone.js", folder.0.join("dangling")).unwrap();
    symlink("loop", folder.0.join("loop")).unwrap();
    let at = |name: &str| destination(&folder.0.join(name));
    assert_eq!(at("link/a/b.js"), folder.0.join("real/a/b.js"));
    assert_eq!(at("dangling"), folder.0.join("real/gone.js"));
    assert_eq!(at("link/there.js"), folder.0.join("real/there.js"));
    assert_eq!(at("loop"), folder.0.join("loop"));
}

#[test]
fn a_path_seen_missing_and_as_a_folder_is_a_gap() {
    let folder = Folder::new("missing-folder");
    let path = folder.0.join("z");
    let report = folder.report();
    let mut test = Test::default();
    report.insert(&mut test, &path, "missing", None);
    report.insert(&mut test, &path, "folder", None);
    assert!(test.why.contains("a file changed during the run"));
}

#[test]
fn focused_tests_are_found_as_whole_words() {
    for source in [
        "test.only('a')",
        "describe.only.each([])",
        "fit('a')",
        "x; fdescribe('a')",
    ] {
        assert!(uses_only(source), "{source}");
    }
    for source in [
        "benefit('a')",
        "_fit('a')",
        "chart.fit('a')",
        "test('only')",
    ] {
        assert!(!uses_only(source), "{source}");
    }
}

#[test]
fn a_component_block_in_another_file_is_a_gap() {
    let gap = |name: &str, text: &str| source_gap(Path::new(name), text);
    let external = "<template src=\"./pay.html\"></template><script>export default {}</script>";
    assert_eq!(
        gap("pay.vue", external),
        Some("a component keeps a block in another file")
    );
    let inline = "<template><img src=\"./pay.png\"></template><script setup></script>";
    assert_eq!(gap("pay.vue", inline), None);
    assert_eq!(gap("pay.js", external), None);
    assert_eq!(
        gap("node_modules/kit/pay.js", "import.meta.glob('./*')"),
        None
    );
}

#[test]
fn a_file_changed_since_the_run_began_is_a_gap() {
    let folder = Folder::new("changed");
    let path = folder.file("pay.js", "");
    let later = SystemTime::now() + std::time::Duration::from_secs(1000);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(later).unwrap();
    // a link whose target the run did not fingerprint: its state is read afterwards
    let link = format!("{RESOLUTION}{}", key(&folder.0.join("alias.js")));
    let deps = Fingerprints::from([(link, key(&path))]);
    let mut test = Test::default();
    folder.report().add_deps(&mut test, &deps);
    assert_eq!(test.deps["alias.js"].kind, "module");
    assert!(test.why.contains("a file changed during the run"));
}

#[test]
fn a_word_in_a_loaded_config_is_no_missing_import() {
    let folder = Folder::new("loaded-config");
    let shared = folder.file("shared.ts", "export default {};");
    let text =
        "// adapted from 'no-such-package'\nimport shared from './shared';\nexport default shared;";
    let config = folder.file("unit.config.ts", text);
    let capture = || run_history::capture_loaded_config(&config);
    let ((), inputs) = run_history::recorded(capture);
    assert!(!inputs.contains_key(UNRESOLVED), "{inputs:?}");
    for file in [&config, &shared] {
        assert!(inputs.contains_key(&key(file)), "{inputs:?}");
    }
}
