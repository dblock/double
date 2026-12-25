//! Checks what the release downloads.
use std::fs;
use std::path::{Path, PathBuf};

use yaml_rust2::YamlLoader;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace")
        .to_path_buf()
}

#[test]
fn downloads_only_artifacts_that_every_run_uploads() {
    let source = fs::read_to_string(root().join(".github/workflows/release.yml"))
        .expect("the release workflow reads");
    let workflow = YamlLoader::load_from_str(&source)
        .expect("the workflow parses")
        .remove(0);
    let uploaded: Vec<&str> = workflow["jobs"]["release-files"]["steps"]
        .as_vec()
        .expect("release-files has steps")
        .iter()
        .filter(|step| step["if"].is_badvalue())
        .filter(|step| {
            step["uses"]
                .as_str()
                .is_some_and(|uses| uses.starts_with("actions/upload-artifact@"))
        })
        .filter_map(|step| step["with"]["name"].as_str())
        .collect();
    let source = fs::read_to_string(root().join("rcr.toml")).expect("rcr.toml reads");
    let config: toml::Table = source.parse().expect("rcr.toml is TOML");
    let downloads: Vec<&str> = config["download"]
        .as_array()
        .expect("rcr.toml downloads artifacts")
        .iter()
        .map(|download| download["artifact"].as_str().expect("an artifact name"))
        .collect();
    assert!(downloads.contains(&"release-files"), "{downloads:?}");
    for artifact in downloads {
        assert!(uploaded.contains(&artifact), "{artifact}: {uploaded:?}");
    }
}
