//! The npm packages and server.json carry the crate's version, so a release
//! tag publishes one version everywhere. `npm/pack-check.sh` checks the same
//! with node and also packs; this test runs with `cargo test` alone.
use libellus::json::{self, Value};
use std::fs;
use std::path::Path;

const PLATFORMS: &[&str] = &[
    "linux-x64",
    "linux-arm64",
    "darwin-x64",
    "darwin-arm64",
    "windows-x64",
];

fn read(rel: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{rel}: {e}"));
    json::parse(&text).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no {k} in {}", v.to_json()))
}

#[test]
fn npm_packages_and_server_json_match_the_crate_version() {
    let ver = env!("CARGO_PKG_VERSION");
    let server = read("server.json");
    assert_eq!(s(&server, "name"), "io.github.IronAdamant/libellus");
    assert_eq!(s(&server, "version"), ver, "server.json version");
    let entry = &server.get("packages").and_then(Value::as_array).unwrap()[0];
    assert_eq!(s(entry, "identifier"), "@iron_adamant/libellus");
    assert_eq!(s(entry, "version"), ver, "server.json package version");

    let main = read("npm/libellus/package.json");
    assert_eq!(s(&main, "name"), "@iron_adamant/libellus");
    assert_eq!(s(&main, "version"), ver, "npm/libellus version");
    assert_eq!(s(&main, "mcpName"), s(&server, "name"));
    let bins = main.get("bin").unwrap();
    assert_eq!(s(bins, "libellus"), "bin/libellus.js");
    assert_eq!(s(bins, "libellus-mcp"), "bin/libellus-mcp.js");
    let optional = main.get("optionalDependencies").unwrap();
    for p in PLATFORMS {
        let name = format!("@iron_adamant/libellus-{p}");
        assert_eq!(s(optional, &name), ver, "optionalDependencies {name}");
        let plat = read(&format!("npm/libellus-{p}/package.json"));
        assert_eq!(s(&plat, "name"), name);
        assert_eq!(s(&plat, "version"), ver, "npm/libellus-{p} version");
    }
}
