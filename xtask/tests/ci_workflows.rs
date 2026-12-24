//! The CI workflow calls every `ci-*.yml` file, so that one CI run covers every job.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use yaml_rust2::{Yaml, YamlLoader};

fn load(path: &Path) -> Yaml {
    let text = fs::read_to_string(path).expect("a readable workflow");
    YamlLoader::load_from_str(&text)
        .expect("valid YAML")
        .remove(0)
}

/// A file that the CI workflow doesn't call never runs. A file with a trigger of its own runs
/// outside the CI run, so the release workflow, which follows that run, wouldn't wait for it.
#[test]
fn the_ci_workflow_calls_every_ci_file_and_nothing_else_triggers_them() {
    let workflows = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows");

    let ci = load(&workflows.join("ci.yml"));
    let called: BTreeSet<String> = ci["jobs"]
        .as_hash()
        .unwrap()
        .values()
        .map(|job| job["uses"].as_str().expect("a call").to_owned())
        .collect();

    let mut files = BTreeSet::new();
    for entry in fs::read_dir(&workflows).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if !name.starts_with("ci-") {
            continue;
        }
        let triggers: Vec<_> = load(&workflows.join(&name))["on"]
            .as_hash()
            .unwrap()
            .keys()
            .map(|trigger| trigger.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(triggers, ["workflow_call"], "{name}");
        files.insert(format!("./.github/workflows/{name}"));
    }
    assert_eq!(called, files);
}
