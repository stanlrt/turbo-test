use super::platform::relative;
use super::*;
use std::os::unix::fs::{symlink, MetadataExt};

#[test]
fn a_path_is_seen_from_the_working_directory() {
    for (from, to, seen) in [
        ("/a/b", "/a/b", "./../b"),
        ("/a/b", "/a", "./../../a"),
        ("/a/b", "/", "./../.."),
        ("/a/b", "/a/b/.", "./."),
        ("/a/b", "/a/.", "./.."),
        ("/a/b", "/a/b/c", "./c"),
        ("/a/b", "/a/b//link/../c", "./link/../c"),
        ("/a/b", "/a/bc", "./../bc"),
        ("/a/b", "/x/y", "./../../x/y"),
        ("/a/b", "/a/c/", "./../c/"),
        ("/a/b", "/a/c/.", "./../c/."),
        ("/a/b", "/a/link/../c", "./../link/../c"),
        ("/", "/a", "./a"),
    ] {
        let found = relative(Path::new(from), Path::new(to));
        assert_eq!(found.as_os_str(), seen, "{to} from {from}");
    }
}

/// A new thread starts without a working directory of its own.
fn on_a_thread(name: &str, work: impl FnOnce(PathBuf) + Send + 'static) {
    let root = std::env::temp_dir().join(format!("tt-{name}-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let inside = root.clone();
    let done = std::thread::spawn(move || {
        reset();
        work(inside);
    })
    .join();
    std::fs::remove_dir_all(root).unwrap();
    done.unwrap();
}

const PART: &str = "a-name-of-forty-bytes-that-is-a-directory";

/// Goes down until the path is longer than the system takes.
fn go_deep(root: &Path) -> PathBuf {
    let mut at = enter(root).unwrap();
    while at.as_os_str().len() < 5000 {
        let next = Reachable::new(at.join(PART));
        std::fs::create_dir(&*next).unwrap();
        at = enter(next.full()).unwrap();
        assert_eq!(at, next.full());
    }
    at
}

#[test]
fn a_call_keeps_its_directory_when_the_test_leaves_it() {
    on_a_thread("reachable-kept", |root| {
        let deep = go_deep(&root);
        let file = Reachable::new(deep.join("file"));
        assert_eq!(file.full(), deep.join("file"));
        enter(&root).unwrap();
        std::fs::write(&*file, "text").unwrap();
        assert_eq!(std::fs::read(&*file).unwrap(), b"text");
        // from here the way down is too long itself
        assert!(std::fs::read(&*Reachable::new(deep.join("file"))).is_err());
    });
}

#[test]
fn a_parent_has_its_full_path() {
    on_a_thread("reachable-parent", |root| {
        let deep = go_deep(&root);
        for path in ["a/b/c", "../a/b/c"] {
            let path = Reachable::new(deep.join(path));
            let parent = path.parent().unwrap();
            assert_eq!(path.full_parent(parent), path.full().parent().unwrap());
        }
    });
}

#[test]
fn links_lead_to_the_real_directory() {
    on_a_thread("reachable-links", |root| {
        let deep = go_deep(&root);
        let at = |name: &str| Reachable::new(deep.join(name));
        std::fs::create_dir_all(&*at("real/in")).unwrap();
        symlink("real/in", &*at("down")).unwrap();
        symlink(&root, &*at("out")).unwrap();
        symlink("loop", &*at("loop")).unwrap();
        let inside = enter(&deep.join("down/../../down")).unwrap();
        assert_eq!(inside, deep.join("real/in"));
        let above = std::fs::metadata(&*Reachable::new(deep.join("real"))).unwrap();
        let again = enter(&inside.join("..")).unwrap();
        assert_eq!(again, deep.join("real"));
        let here = std::fs::metadata(&*Reachable::new(again)).unwrap();
        assert_eq!(here.ino(), above.ino());
        let error = enter(&deep.join("loop")).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ELOOP));
        assert_eq!(enter(&deep.join("out")).unwrap(), root);
    });
}
