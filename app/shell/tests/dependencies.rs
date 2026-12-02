//! PLAN.md section 3: the Dynamic Island is the one program with a web view. Every other package of the workspace
//! must not reach `tauri`, `wry` or `webview2-com`, however indirectly. Read from `Cargo.lock`.

use std::collections::{HashMap, HashSet};

const LOCK: &str = include_str!("../../../Cargo.lock");
const WEB: [&str; 3] = ["tauri", "wry", "webview2-com"];

/// What each package depends on, and the packages of this workspace (they have no source). Versions of one name
/// are taken together, which can only find too much.
fn graph() -> (HashMap<&'static str, Vec<&'static str>>, Vec<&'static str>) {
    let mut depends: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut own = Vec::new();
    for package in LOCK.split("[[package]]").skip(1) {
        let name = package.lines().find_map(|line| line.strip_prefix("name = ")).expect("a package has a name").trim_matches('"');
        if !package.lines().any(|line| line.starts_with("source = ")) {
            own.push(name);
        }
        let list = package.split_once("dependencies = [").map_or("", |(_, rest)| rest.split_once(']').map_or(rest, |(list, _)| list));
        depends.entry(name).or_default().extend(list.lines().filter_map(|line| line.trim().trim_matches(['"', ',']).split(' ').next()).filter(|name| !name.is_empty()));
    }
    (depends, own)
}

fn reached(depends: &HashMap<&'static str, Vec<&'static str>>, from: &'static str) -> HashSet<&'static str> {
    let mut seen = HashSet::new();
    let mut next = vec![from];
    while let Some(name) = next.pop() {
        for &dependency in depends.get(name).into_iter().flatten() {
            if seen.insert(dependency) {
                next.push(dependency);
            }
        }
    }
    seen
}

#[test]
fn only_the_island_depends_on_a_web_view() {
    let (depends, own) = graph();
    assert!(own.contains(&"macify") && own.contains(&"macify-apps"), "{own:?}");
    let island = reached(&depends, "macify-island");
    assert!(WEB.iter().all(|web| island.contains(web)), "the reading of Cargo.lock finds what is there");
    for package in own.into_iter().filter(|&package| package != "macify-island") {
        let all = reached(&depends, package);
        let found: Vec<&&str> = WEB.iter().filter(|web| all.contains(*web)).collect();
        assert!(found.is_empty(), "{package} depends on {found:?}");
    }
}
