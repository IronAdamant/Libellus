//! `src/velum/` embeds Velum's `0.3.4` subset verbatim (`compact.rs`,
//! `crypto.rs`, `fence.rs`, `health.rs`, `json.rs`, `json_parse.rs`, `privacy*.rs`, `root.rs`, `stamp.rs`, `unicode*.rs`).
//! These tests fail if any copied file drifts from the pinned hashes or
//! fails Sigillum's stamp conformance vectors.

use std::fs;
use std::path::Path;

use libellus::json::{self, Value};
use libellus::velum::crypto::sha256_hex;
use libellus::velum::stamp::{canonicalise, hash, verify, CanonError, Scheme, Stamp};

const EXPECTED_FILES: &[(&str, &str)] = &[
    (
        "compact.rs",
        "f921bdfe8708f3e95f95b5a8bdba7826728ecf39a0a60de7ac1661aedf40e82e",
    ),
    (
        "crypto.rs",
        "2a776531d786a0f01cc657cc6020f3a1a9c5aa1c97a8e419c0086e1bf50cebfd",
    ),
    (
        "fence.rs",
        "9e4c2ab32c2667f655f986a4ed04cc69516010ecded46063db5dc40496082715",
    ),
    (
        "health.rs",
        "77e2f54b859266d7f2dec6a0576b89588ba65de3236a8052f1c736e8336158cf",
    ),
    (
        "json.rs",
        "4e130db194726393f9d8ff383b94ba596b7052b6535a1e75c4088bc22fd7c0be",
    ),
    (
        "json_parse.rs",
        "c514d82dc0007cb31761d68683a041f3c139bb2e2612b581a46e8d6a56d3e989",
    ),
    (
        "privacy.rs",
        "f74a4a935ce0b8c4323aef665367b9f484d0fcd881e9dc3d8e1f707e846a1f4a",
    ),
    (
        "privacy_context.rs",
        "8984b6569b115b6ece717f676c94d3f6552e44baa0fe06b4a6d0e368a2db7a92",
    ),
    (
        "privacy_context_eval.rs",
        "4339fac4c540c4626454aa00493bf0096ec6e2a02c95dd1e846b964f043d40d4",
    ),
    (
        "privacy_pem.rs",
        "4f705e8cd59996fc8a575a57914d3180c54c568c6c33d0edd575aee0fa709705",
    ),
    (
        "privacy_placeholders.rs",
        "79c887a0b68efc44f570cbc81e1d00a9cb6f3b6750a938a505790a7961d0c63f",
    ),
    (
        "privacy_tokens.rs",
        "6ff86326d56a101319cd83c0bec92bb6b3bf2470d78234d474dd693ac82b1116",
    ),
    (
        "privacy_tokens_helpers.rs",
        "a819574b18a9690805a565c610a71550a2c1ce4625ceaa664590c24fe25a63b5",
    ),
    (
        "privacy_tokens_more.rs",
        "541072057235a86fc7d69de46820470738b3fbef1b4efbea05fdee55c45bb610",
    ),
    (
        "privacy_tokens_prefixes.rs",
        "1e6718ec3f1fab4b9a6f572fdf2bb16d9ac520855957727dd3c79cc0a3d30bff",
    ),
    (
        "privacy_tokens_urls.rs",
        "6bf90c58be038fde0e964df4b403a140110f548b4fcde0f1c1861a6d3f4cc0e3",
    ),
    (
        "root.rs",
        "dfdad08d597fc9a9f80e6bab7831c61f90e4560ecbc3dee182372dff03dd8a7e",
    ),
    (
        "stamp.rs",
        "ba9ebcf492419381b73f6507bf029915f8c47984eaaf0e8bc5d28bfcd9b5ec65",
    ),
    (
        "unicode.rs",
        "d1898f8403b8d3fa9f1ea9cc049f61f86ee99dd29e8d52d1f62d1c5c5049e815",
    ),
    (
        "unicode_nfkc.rs",
        "bbbab19ecbabc908fa1a14d63a732968b9b41740872dec8015cdf70bf0330060",
    ),
    (
        "unicode_tables.rs",
        "77d6c0e0b3ec48f219a4e5c9398e09ee5c5d21e24052bc5adeafb2e722f3738e",
    ),
];

fn normalize_crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[test]
fn velum_subset_matches_pinned_hashes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/velum");
    for &(name, expected) in EXPECTED_FILES {
        let raw = fs::read(dir.join(name)).unwrap_or_else(|e| panic!("read {name}: {e}"));
        let actual = sha256_hex(&normalize_crlf(&raw));
        assert_eq!(
            actual, expected,
            "src/velum/{name} drifted from pinned Velum release"
        );
    }
}

fn unhex(h: &str) -> Vec<u8> {
    (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn conformance_vectors() {
    let doc = json::parse(include_str!("sigillum/vectors.json")).unwrap();
    let cases = doc.get("cases").and_then(Value::as_array).unwrap();
    assert!(cases.len() >= 30);
    let field = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).map(str::to_string);
    for c in cases {
        let name = field(c, "name").unwrap();
        let scheme = Scheme::from_name(&field(c, "scheme").unwrap()).unwrap();
        let input = match (field(c, "input"), field(c, "input_hex")) {
            (Some(t), None) => t.into_bytes(),
            (None, Some(h)) => unhex(&h),
            _ => panic!("{name}: input or input_hex"),
        };
        if let Some(err) = field(c, "error") {
            assert_eq!(err, "not-utf8", "{name}");
            assert!(
                matches!(
                    canonicalise(&input, scheme),
                    Err(CanonError::NotUtf8 { .. })
                ),
                "{name}"
            );
            continue;
        }
        if let Some(canonical) = field(c, "canonical") {
            assert_eq!(
                canonicalise(&input, scheme).unwrap(),
                canonical.as_bytes(),
                "{name}"
            );
        }
        let want = field(c, "stamp").unwrap();
        let stamp = Stamp::parse(&want).unwrap();
        assert_eq!(hash(&input, scheme).unwrap(), stamp, "{name}");
        assert_eq!(hash(&input, scheme).unwrap().to_string(), want, "{name}");
        assert!(verify(&input, &stamp).unwrap().matches, "{name}");
    }
}

#[test]
fn the_crate_uses_the_same_copy() {
    assert_eq!(
        libellus::note::c1_stamp("hello"),
        "sha256-c1:5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"
    );
}
