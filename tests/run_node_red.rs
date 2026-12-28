//! `nebensound-repo run node-red`: what the tool makes of the files of
//! Node-RED. It judges them itself, so nothing here stands in for a program.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeSet;

use nebensound_repo::run::node_red::{credentials, identifier, judged, modules, subflows};
use serde_json::{Value, json};

/// A tab, the node every fixture lies on.
const TAB: &str = "aaaaaaaaaaaaaaaa";
/// An identifier no fixture defines.
const NOWHERE: &str = "ffffffffffffffff";

/// A value the way Node-RED writes it.
fn written(value: &Value) -> String {
    let mut out = Vec::new();
    let indent = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut writer = serde_json::Serializer::with_formatter(&mut out, indent);
    serde::Serialize::serialize(value, &mut writer).unwrap();
    String::from_utf8(out).unwrap()
}

/// The findings on a text, each as `line:column: message`.
fn findings(text: &str) -> Vec<String> {
    let known: BTreeSet<String> = subflows(text.as_bytes()).into_iter().collect();
    judged(text.as_bytes(), &known)
        .into_iter()
        .map(|finding| {
            let (line, column) = finding.position.unwrap();
            format!("{line}:{column}: {}", finding.message)
        })
        .collect()
}

/// The messages on a tab and these nodes, written as Node-RED does.
fn on(nodes: &[Value]) -> Vec<String> {
    let mut all = vec![json!({"id": TAB, "type": "tab", "label": "Flow 1"})];
    all.extend_from_slice(nodes);
    findings(&written(&Value::from(all)))
        .into_iter()
        .map(|finding| finding.split_once(": ").unwrap().1.to_owned())
        .collect()
}

#[test]
fn a_flow_with_every_kind_of_reference_passes() {
    assert_eq!(
        on(&[
            json!({"id": "s", "type": "subflow", "env": [],
                   "in": [{"x": 1, "y": 2, "wires": [{"id": "s1"}]}],
                   "out": [{"x": 1, "y": 2, "wires": [{"id": "s1", "port": 0}, {"id": "s", "port": 0}]}],
                   "status": {"x": 1, "y": 1, "wires": [{"id": "s1", "port": 0}]}}),
            json!({"id": "s1", "type": "function", "z": "s", "wires": [[]]}),
            json!({"id": "g", "type": "group", "z": TAB, "nodes": ["i", "x"]}),
            json!({"id": "x", "type": "inject", "z": TAB, "g": "g", "once": false, "x": -1.50e2,
                   "wires": [["i"], []]}),
            json!({"id": "i", "type": "subflow:s", "z": TAB, "g": "g", "wires": [["lo"]]}),
            json!({"id": "lo", "type": "link out", "z": TAB, "links": ["li"]}),
            json!({"id": "li", "type": "link in", "z": TAB, "links": ["lo"], "wires": [["m"]]}),
            json!({"id": "c", "type": "catch", "z": TAB, "scope": ["m"], "wires": [[]]}),
            json!({"id": "c2", "type": "catch", "z": TAB, "scope": null, "wires": [[]]}),
            json!({"id": "bbbbbbbbbbbbbbbb", "type": "mqtt-broker", "z": "", "credentials": {}}),
            json!({"id": "m", "type": "mqtt out", "z": TAB, "broker": "bbbbbbbbbbbbbbbb",
                   "server": "example.org", "credentials": null,
                   "env": [{"name": "KEY", "type": "cred", "value": ""},
                           {"name": "GLOBAL", "type": "cred", "value": "__PWRD__"},
                           {"name": "A", "type": "str", "value": "x"}, 1],
                   "wires": []}),
        ]),
        [""; 0]
    );
    assert!(findings("[]").is_empty());
    assert!(findings("[]\n").is_empty());
}

#[test]
fn a_reference_that_leads_nowhere_is_a_finding() {
    let gone = |kind: &str, to: &str, name: &str| {
        let said = format!(
            "the node \"n\" of the type {kind:?} names {to:?} in {name}, and the file holds no \
             such node"
        );
        // The editor leaves these two behind itself.
        if ["links", "scope"].contains(&name) {
            said + "; it may have been deleted: open this node in the editor, correct what it is \
                    linked to or watches, and deploy again"
        } else {
            said
        }
    };
    for (node, to, name) in [
        (json!({"id": "n", "type": "debug", "z": "t"}), "t", "z"),
        (json!({"id": "n", "type": "debug", "g": "t"}), "t", "g"),
        (
            json!({"id": "n", "type": "inject", "wires": [[], ["t"]]}),
            "t",
            "wires",
        ),
        (
            json!({"id": "n", "type": "group", "nodes": ["t"]}),
            "t",
            "nodes",
        ),
        (
            json!({"id": "n", "type": "link out", "links": ["t"]}),
            "t",
            "links",
        ),
        (
            json!({"id": "n", "type": "status", "scope": ["t"]}),
            "t",
            "scope",
        ),
        (
            json!({"id": "n", "type": "subflow", "in": [{"wires": [{"id": "t"}]}]}),
            "t",
            "in",
        ),
        (
            json!({"id": "n", "type": "subflow", "status": {"wires": [{"id": "t"}]}}),
            "t",
            "status",
        ),
        (
            json!({"id": "n", "type": "mqtt in", "broker": NOWHERE}),
            NOWHERE,
            "broker",
        ),
    ] {
        let kind = node["type"].as_str().unwrap().to_owned();
        assert_eq!(on(&[node]), [gone(&kind, to, name)]);
    }
    // A member of a node nobody knows is no reference.
    assert_eq!(
        on(&[json!({"id": "n", "type": "x", "links": ["t"], "topic": NOWHERE})]),
        [""; 0]
    );
}

#[test]
fn a_node_lies_on_a_tab_and_in_a_group() {
    assert_eq!(
        on(&[
            json!({"id": "n", "type": "debug", "z": "m", "g": TAB}),
            json!({"id": "m", "type": "debug", "z": TAB}),
        ]),
        [
            "the node \"n\" of the type \"debug\" names \"m\" in z, which is a node of the type \
             \"debug\" and no tab or subflow",
            "the node \"n\" of the type \"debug\" names \"aaaaaaaaaaaaaaaa\" in g, which is a \
             node of the type \"tab\" and no group",
        ]
    );
}

#[test]
fn a_subflow_comes_from_any_flow_file_of_the_unit() {
    let text = written(&json!([{"id": "n", "type": "subflow:s"}]));
    assert_eq!(
        findings(&text),
        [
            "4:17: the node \"n\" is an instance of the subflow \"s\", which no flow file of the \
             unit defines"
        ]
    );
    let elsewhere = written(&json!([{"id": "s", "type": "subflow"}, {"id": "t"}, 1]));
    let known = subflows(elsewhere.as_bytes()).into_iter().collect();
    assert!(judged(text.as_bytes(), &known).is_empty());
    assert!(subflows(b"{}").is_empty());
    assert!(subflows(b"[").is_empty());
}

#[test]
fn the_structure_of_a_flow_file_is_held() {
    let text = written(&json!([
        {"id": "a", "type": "tab"},
        {"id": "a", "type": "tab"},
        {"id": "", "type": "tab"},
        {"id": "b", "type": 1},
        "c"
    ]));
    assert_eq!(
        findings(&text),
        [
            "7:15: the id \"a\" stands on an earlier node already",
            "10:5: the node lacks an id or a type; both are text that is not empty",
            "14:5: the node lacks an id or a type; both are text that is not empty",
            "18:5: every entry of a flow file is a node, an object with an id and a type",
        ]
    );
    assert_eq!(
        findings("{}"),
        ["1:1: no flow file of Node-RED: it is an array of nodes"]
    );
    assert!(findings("[1,]")[0].contains("not valid JSON: "));
    let found = judged(b"[\"\xe9\"]", &BTreeSet::new());
    assert!(found[0].message.contains("it is not UTF-8"), "{found:?}");
}

#[test]
fn a_credential_in_a_node_is_a_finding() {
    let carries = |kind: &str| {
        format!(
            "the node \"n\" of the type {kind:?} carries a credential, which Node-RED keeps in a \
             file of its own: take it out here, and replace it, since the history keeps it"
        )
    };
    for held in [json!({"password": "x"}), json!("x")] {
        assert_eq!(
            on(&[json!({"id": "n", "type": "mqtt-broker", "credentials": held})]),
            [carries("mqtt-broker")]
        );
    }
    assert_eq!(
        on(&[json!({"id": "n", "type": "x",
                    "env": [{"name": "KEY", "type": "cred", "value": "x"}]})]),
        [carries("x")]
    );
}

#[test]
fn the_formatting_is_the_one_node_red_writes() {
    let text = written(&json!([{"id": "a", "type": "tab", "env": [], "o": {}, "n": null}]));
    assert!(findings(&text).is_empty());
    // The text of a string and of a number is taken as it stands.
    let escaped = "[\n    {\n        \"id\": \"\\u0061\\/\",\n        \"type\": \"tab\",\n        \
                   \"x\": 1.0E2\n    }\n]";
    assert!(findings(escaped).is_empty(), "{:?}", findings(escaped));
    for (text, place) in [
        (text.replace("    ", "  "), "2:3: "),
        (text.replace('\n', "\r\n"), "1:2: "),
        (format!("{text}\n\n"), "9:2: "),
        (format!("\u{feff}{text}"), "1:1: "),
        ("[ ]".to_owned(), "1:2: "),
    ] {
        let found = findings(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with(&format!("{place}not formatted the way Node-RED writes it")),
            "{found:?}"
        );
    }
}

#[test]
fn an_identifier_is_told_by_its_form() {
    for id in ["0123456789abcdef", "7c8e6f1.2ab", "4b81f69.0296208", "a.b"] {
        assert!(identifier(id), "{id}");
    }
    for id in [
        "0123456789ABCDEF",
        "0123456789abcde",
        "example.org",
        "10.0.0.1",
        "123456789.1",
        "1.123456789",
        ".a",
        "a.",
        "",
    ] {
        assert!(!identifier(id), "{id}");
    }
}

#[test]
fn the_modules_are_those_the_flows_name() {
    let text = json!([
        {"id": "a", "type": "global-config", "modules": {"x": "1.0.0", "y": 1}},
        {"id": "b", "type": "function", "libs": [
            {"var": "os", "module": "os"},
            {"var": "p", "module": "@acme/p@^2"},
            {"var": "q", "module": "@acme/q"},
            {"var": "x", "module": "x"},
            {"var": "y", "module": "y@3"},
            {"var": "z"},
            {"var": "fs", "module": "node:fs/promises"},
            {"var": "dns", "module": "dns/promises"},
            {"var": "fp", "module": "w/fp@4"},
            {"var": "s", "module": "@acme/s/deep/er@5"}
        ]}
    ])
    .to_string();
    let found = modules(format!("\u{feff}{text}").as_bytes()).unwrap();
    let shown: Vec<(&str, Option<&str>)> = found
        .iter()
        .map(|(name, version)| (name.as_str(), version.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("@acme/p", Some("^2")),
            ("@acme/q", None),
            ("@acme/s", Some("5")),
            ("w", Some("4")),
            ("x", Some("1.0.0")),
            ("y", Some("3")),
        ]
    );
    let twice = json!([
        {"type": "global-config", "modules": {"x": "1.0.0"}},
        {"type": "function", "libs": [{"module": "x@2.0.0"}]}
    ]);
    assert_eq!(
        modules(twice.to_string().as_bytes()).unwrap_err(),
        "names the module x at 2.0.0, and the flows of the unit name it at 1.0.0 as well; a \
         device holds one version of a module"
    );
    let unscoped = json!([{"type": "function", "libs": [{"module": "x"}, {"module": "x@1"}]},
                          {"type": "global-config", "modules": {"x": "2"}}]);
    assert!(modules(unscoped.to_string().as_bytes()).is_err());
    assert!(
        modules(b"{}")
            .unwrap_err()
            .starts_with("no flow file of Node-RED: ")
    );
}

#[test]
fn a_credentials_file_is_told_from_a_flow_file_by_its_name() {
    for path in [
        "flows_cred.json",
        "pump/flows_attic_cred.json",
        "flows_my_host_cred.json",
    ] {
        assert!(credentials(path), "{path}");
    }
    for path in [
        "flows.json",
        "flows_attic.json",
        "flows_cred/flows.json",
        "flowsx_cred.json",
        "flows_credible.json",
    ] {
        assert!(!credentials(path), "{path}");
    }
}
