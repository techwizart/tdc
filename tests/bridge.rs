//! The canonical form is written twice, here and in `bridge/canon.py`. Both must agree on the same vectors.

mod common;

use serde_json::Value;
use tdl::canon;

#[test]
fn canonical_form_agrees_with_the_python_host() {
    let rows: Vec<Value> = serde_json::from_str(&common::read("tests/fixtures/bridge/canonical.json")).unwrap();
    assert!(rows.len() > 20);
    for r in rows {
        let text = r["text"].as_str().unwrap();
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(canon::canonical(&v), r["canonical"].as_str().unwrap(), "{text}");
        assert_eq!(canon::digest(&v), r["sha256"].as_str().unwrap(), "{text}");
    }
}
