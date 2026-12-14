//! The one limit on how many collections a YAML or a JSON file the tool
//! reads may hold inside one another: held by the YAML and the JSON check,
//! and by every other reader of the tool, on files far deeper than any real
//! one, without running out of stack. The tests run on the test threads'
//! stack, which is smaller than the program's.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::path::Path;

use nebensound_repo::nesting::{self, ALIASED, ALIASED_BYTES, LIMIT, TooDeep};
use nebensound_repo::run::Finding;
use nebensound_repo::run::schemas::{Document, json_document};
use nebensound_repo::run::{json, python, yaml};
use support::laughs;
use yaml_rust2::{Yaml, YamlLoader};

/// Far deeper than any real file: deep enough to run every reader that
/// recurses out of stack.
const DEEP: usize = 100_000;

/// `depth` flow sequences inside one another, the innermost empty.
fn flow(depth: usize) -> String {
    format!("{}{}", "[".repeat(depth), "]".repeat(depth))
}

/// `depth` block sequences inside one another on one line, the innermost
/// holding `x`.
fn block(depth: usize) -> String {
    format!("{}x\n", "- ".repeat(depth))
}

/// `depth` block mappings inside one another, one per line.
fn mappings(depth: usize) -> String {
    let mut text = String::new();
    for level in 0..depth {
        text.push_str(&"  ".repeat(level));
        text.push_str("a:\n");
    }
    text
}

/// The finding of a file nested too deep, at `position`.
fn refused(position: (usize, usize)) -> Finding {
    Finding {
        position: Some(position),
        message: nesting::refused(),
    }
}

#[test]
fn the_limit_is_the_one_serde_json_holds() {
    assert_eq!(LIMIT, 128);
    assert!(serde_json::from_str::<serde_json::Value>(&flow(LIMIT - 1)).is_ok());
    let error = serde_json::from_str::<serde_json::Value>(&flow(LIMIT)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "recursion limit exceeded at line 1 column 128"
    );
    assert_eq!(
        nesting::refused(),
        "128 collections inside one another, and the tool reads at most 127"
    );
}

#[test]
fn a_yaml_file_as_deep_as_the_limit_allows_is_read_and_one_level_deeper_is_refused() {
    for (text, deeper, place) in [
        (block(LIMIT - 1), block(LIMIT), (1, 2 * LIMIT - 1)),
        (flow(LIMIT - 1), flow(LIMIT), (1, LIMIT)),
        (mappings(LIMIT - 1), mappings(LIMIT), (LIMIT, 2 * LIMIT)),
    ] {
        assert_eq!(yaml::findings(text.as_bytes()), [], "{text}");
        assert!(nesting::load_yaml(&text).is_ok(), "{text}");
        assert_eq!(
            yaml::findings(deeper.as_bytes()),
            [refused(place)],
            "{deeper}"
        );
        let error = nesting::load_yaml(&deeper).unwrap_err();
        assert_eq!(error.info(), nesting::refused());
    }
}

#[test]
fn a_yaml_file_nested_far_too_deep_is_one_finding_and_no_crash() {
    // The scanner looks ahead along a line, and stops by itself at 255 flow
    // collections inside one another; the finding is still at the first one
    // that passes the limit, on one line and on many.
    let lines = format!("{}{}", "[\n".repeat(DEEP), "]\n".repeat(DEEP));
    for (text, place) in [
        (block(DEEP), (1, 2 * LIMIT - 1)),
        (flow(DEEP), (1, LIMIT)),
        (flow(256), (1, LIMIT)),
        (lines, (LIMIT, 1)),
        // Each line indented as deep as it lies: the text grows with the
        // square of the depth, 4 MB here.
        (mappings(2_000), (LIMIT, 2 * LIMIT)),
    ] {
        assert_eq!(yaml::findings(text.as_bytes()), [refused(place)]);
        assert!(nesting::load_yaml(&text).is_err());
        // The reader of a file held against a schema refuses it the same way.
        assert_eq!(
            yaml::schema_findings("{}", text.as_bytes()),
            [refused(place)]
        );
    }
}

#[test]
fn a_value_an_alias_stands_for_counts_as_deep_as_its_anchor() {
    // An anchor 100 collections deep, named by an alias inside 27 more: the
    // value lies inside 127 collections and is read.
    let anchor = format!(
        "a: &deep {}\nb: {}*deep{}\n",
        flow(100),
        "[".repeat(26),
        "]".repeat(26)
    );
    assert_eq!(yaml::findings(anchor.as_bytes()), []);
    assert!(nesting::load_yaml(&anchor).is_ok());
    // One more around the alias, and the alias passes the limit where it
    // stands.
    let deeper = format!(
        "a: &deep {}\nb: {}*deep{}\n",
        flow(100),
        "[".repeat(27),
        "]".repeat(27)
    );
    assert_eq!(yaml::findings(deeper.as_bytes()), [refused((2, 31))]);
    // Aliases of aliases add up, whatever each one alone holds: each anchor
    // holds the one before it inside 20 more collections.
    let wrapped = |name: &str, inner: &str| {
        format!(
            "{name}: &{name} {}{inner}{}\n",
            "[".repeat(20),
            "]".repeat(20)
        )
    };
    let mut chained = wrapped("a0", "");
    for step in 1..6 {
        chained.push_str(&wrapped(&format!("a{step}"), &format!("*a{}", step - 1)));
    }
    assert_eq!(yaml::findings(chained.as_bytes()), [], "{chained}");
    chained.push_str(&wrapped("a6", "*a5"));
    assert_eq!(
        yaml::findings(chained.as_bytes()),
        [refused((7, 29))],
        "{chained}"
    );
    // A scalar adds nothing, and an alias of its own anchor while it is still
    // open stands for nothing yet.
    let scalar = format!(
        "a: &s x\nb: {}*s{}\nc: &c [*c]\n",
        "[".repeat(126),
        "]".repeat(126)
    );
    assert_eq!(yaml::findings(scalar.as_bytes()), []);
}

#[test]
fn an_alias_names_an_anchor_of_its_own_document_only() {
    // The anchor of the first document is not counted for the second, whose
    // alias names no anchor: the parser says so.
    let text = format!(
        "--- &deep {}\n--- {}*deep{}\n",
        flow(100),
        "[".repeat(50),
        "]".repeat(50)
    );
    let found = yaml::findings(text.as_bytes());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0].message,
        "not valid YAML: the alias \"*deep\" names no anchor declared before it in its document"
    );
}

#[test]
fn a_yaml_file_that_does_not_parse_is_named_by_the_parser_within_the_limit() {
    let text = format!("{}: :\n", flow(10));
    assert!(nesting::yaml(&text).is_ok());
    let found = yaml::findings(text.as_bytes());
    assert!(
        found[0].message.starts_with("not valid YAML: "),
        "{found:?}"
    );
}

#[test]
fn a_yaml_file_broken_before_it_is_that_deep_gets_the_parser_s_error() {
    for text in [
        // In a block, and on a line the scanner reads ahead along, past its
        // own limit of 255 flow collections.
        format!("a: b: c\n{}", block(DEEP)),
        format!("[a]]{}", "[".repeat(DEEP)),
        format!("{{a: b: c}} {}", "[".repeat(DEEP)),
    ] {
        let counted = nesting::yaml(&text)
            .err()
            .map(|error| error.info().to_owned());
        assert_ne!(counted, Some(nesting::refused()), "{text:.20}");
        let found = yaml::findings(text.as_bytes());
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].message.starts_with("not valid YAML: "),
            "{found:?}"
        );
        assert_eq!(
            found[0].position.map(|(line, _)| line),
            Some(1),
            "{found:?}"
        );
    }
}

#[test]
fn a_yaml_file_broken_only_after_its_128th_collection_gets_the_finding() {
    let text = format!("{}]", flow(200));
    assert_eq!(yaml::findings(text.as_bytes()), [refused((1, LIMIT))]);
}

#[test]
fn a_line_past_the_scanner_s_own_limit_broken_before_the_128th_gets_its_error() {
    // The scanner stops at the 256th flow collection before the parser sees
    // the first; the text before that holds the error the parser names.
    let alias = format!("[*nope, {}]", flow(300));
    let found = yaml::findings(alias.as_bytes());
    assert_eq!(
        found,
        [Finding {
            position: Some((1, 2)),
            message: "not valid YAML: the alias \"*nope\" names no anchor declared before it \
                      in its document"
                .to_owned(),
        }]
    );
    let anchors = format!("&a &b {}", flow(300));
    let found = yaml::findings(anchors.as_bytes());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].message.starts_with("not valid YAML: ")
            && !found[0].message.contains("recursion limit"),
        "{found:?}"
    );
    assert_eq!(
        found[0].position.map(|(line, _)| line),
        Some(1),
        "{found:?}"
    );
}

#[test]
fn a_json_file_the_reader_cannot_read_gets_its_error_wherever_it_lies() {
    // Broken after the 128th collection: the reader's error, in each reader.
    let after = format!("{} x", flow(200));
    let strict = json::strict_finding(after.as_bytes()).unwrap();
    assert_eq!(strict.position, Some((1, 402)), "{strict:?}");
    assert!(strict.message.starts_with("not valid JSON: "), "{strict:?}");
    for found in [
        json::commented_finding(after.as_bytes()),
        json::json5_finding(after.as_bytes()),
    ] {
        let found = found.unwrap();
        assert_eq!(found.position, Some((1, 402)), "{found:?}");
        assert!(found.message.starts_with("not valid JSON"), "{found:?}");
    }
    let unclosed = "[".repeat(300);
    let found = json::commented_finding(unclosed.as_bytes()).unwrap();
    assert_eq!(found.position, Some((1, 301)), "{found:?}");
    assert!(found.message.starts_with("not valid JSONC: "), "{found:?}");
    // Past the parser's own limit, 512, it stops there first: the finding.
    let past = "[".repeat(600);
    assert_eq!(
        json::commented_finding(past.as_bytes()),
        Some(refused((1, LIMIT)))
    );
}

#[test]
fn a_json_file_as_deep_as_the_limit_allows_is_read_and_one_level_deeper_is_refused() {
    let text = flow(LIMIT - 1);
    assert_eq!(json::strict_finding(text.as_bytes()), None);
    assert_eq!(json::commented_finding(text.as_bytes()), None);
    assert_eq!(json::json5_finding(text.as_bytes()), None);
    let deeper = flow(LIMIT);
    for found in [
        json::strict_finding(deeper.as_bytes()),
        json::commented_finding(deeper.as_bytes()),
        json::json5_finding(deeper.as_bytes()),
    ] {
        assert_eq!(found, Some(refused((1, LIMIT))));
    }
    // Objects count as lists do, on a line of their own too.
    // The reader of strict JSON counts its columns in bytes, the one of JSON
    // with comments in characters, as for every other finding of theirs.
    let objects = format!("\n  {}1{}", "{\"é\": ".repeat(LIMIT), "}".repeat(LIMIT));
    assert_eq!(
        json::strict_finding(objects.as_bytes()),
        Some(refused((2, 3 + 7 * (LIMIT - 1))))
    );
    assert_eq!(
        json::commented_finding(objects.as_bytes()),
        Some(refused((2, 3 + 6 * (LIMIT - 1))))
    );
}

#[test]
fn a_json_file_nested_far_too_deep_is_one_finding_and_no_crash() {
    let text = flow(DEEP);
    assert_eq!(
        json::strict_finding(text.as_bytes()),
        Some(refused((1, LIMIT)))
    );
    assert_eq!(
        json::commented_finding(text.as_bytes()),
        Some(refused((1, LIMIT)))
    );
    assert_eq!(
        json::json5_finding(text.as_bytes()),
        Some(refused((1, LIMIT)))
    );
    assert_eq!(json_document(&text), Document::default());
    assert_eq!(json_document(&flow(LIMIT)), Document::default());
    assert_ne!(json_document(&flow(LIMIT - 1)), Document::default());
}

#[test]
fn brackets_in_a_string_or_a_comment_are_not_counted() {
    let quoted = format!(
        "[\"{}\", // {}\n /* {} */ 1]",
        flow(DEEP),
        flow(DEEP),
        flow(DEEP)
    );
    let options = jsonc_parser::ParseOptions::default();
    assert!(nesting::read_jsonc(&quoted, &options).is_ok());
    assert_eq!(json::commented_finding(quoted.as_bytes()), None);
}

#[test]
fn json_with_comments_broken_before_it_is_that_deep_gets_the_parser_s_error() {
    // Closers that do not match: the parser stops at the first `}`.
    let mismatched = "[[}".repeat(130);
    for found in [
        json::commented_finding(mismatched.as_bytes()),
        json::json5_finding(mismatched.as_bytes()),
    ] {
        let found = found.unwrap();
        assert_eq!(found.position, Some((1, 3)), "{found:?}");
        assert!(found.message.starts_with("not valid JSON"), "{found:?}");
    }
    // A value that is none, and a character no token starts with.
    for (text, place) in [
        (format!("[x{}", flow(DEEP)), (1, 2)),
        (format!("{}#{}", "[".repeat(10), "[".repeat(DEEP)), (1, 11)),
    ] {
        let found = json::commented_finding(text.as_bytes()).unwrap();
        assert_eq!(found.position, Some(place), "{found:?}");
        assert!(found.message.starts_with("not valid JSONC: "), "{found:?}");
    }
}

#[test]
fn json_with_comments_is_counted_after_the_parser_read_it_or_stopped_at_its_own_limit() {
    let options = jsonc_parser::ParseOptions::default();
    // The parser reads 512 collections inside one another and stops at the
    // 513th, without running out of stack; either way the refusal stands at
    // the 128th.
    for depth in [512, 513] {
        let error = nesting::read_jsonc(&flow(depth), &options).unwrap_err();
        assert_eq!(
            error.to_string(),
            "128 collections inside one another, and the tool reads at most 127 on line 1 \
             column 128"
        );
    }
    let broken = nesting::read_jsonc("[", &options).unwrap_err();
    assert!(matches!(broken, nesting::Unread::Broken(_)), "{broken:?}");
    assert!(broken.to_string().contains("line 1"), "{broken}");
}

#[test]
fn a_refusal_of_json_names_its_place() {
    let deep = TooDeep { line: 3, column: 7 };
    assert_eq!(
        deep.to_string(),
        "128 collections inside one another, and the tool reads at most 127 on line 3 column 7"
    );
}

#[test]
fn strict_json_is_counted_outside_its_strings() {
    // Brackets in a string, also after an escaped quote, and the lines before
    // count nothing but the line.
    let text = format!(
        "{{\"a\\\"[{{\": \"{}\\\\\",\n\"b\": {}{}}}",
        flow(DEEP),
        "[".repeat(LIMIT),
        "]".repeat(LIMIT)
    );
    assert_eq!(
        nesting::json(text.as_bytes()),
        Err(TooDeep {
            line: 2,
            column: LIMIT + 4
        })
    );
    assert_eq!(
        json::strict_finding(text.as_bytes()),
        Some(refused((2, LIMIT + 4)))
    );
    let within = format!("[\"{}\", {}]", flow(DEEP), flow(LIMIT - 2));
    assert_eq!(nesting::json(within.as_bytes()), Ok(()));
    assert_eq!(json::strict_finding(within.as_bytes()), None);
    // A file the reader stops at is its finding, however deep it lies.
    let broken = format!("[x{}", flow(DEEP));
    let found = json::strict_finding(broken.as_bytes()).unwrap();
    assert_eq!(found.position, Some((1, 2)), "{found:?}");
}

#[test]
fn pyright_s_configuration_nested_too_deep_is_not_read() {
    let error = python::pyright::settings(Path::new("pyrightconfig.json"), &flow(DEEP))
        .expect_err("too deep");
    assert_eq!(
        error,
        "Pyright's configuration cannot be read: 128 collections inside one another, and the \
         tool reads at most 127 on line 1 column 128"
    );
}

/// How many values a loaded YAML value holds, itself included: each scalar,
/// list and mapping one, and each key of a mapping one.
fn values(yaml: &Yaml) -> usize {
    match yaml {
        Yaml::Array(items) => 1 + items.iter().map(values).sum::<usize>(),
        Yaml::Hash(hash) => {
            1 + hash
                .iter()
                .map(|(key, value)| values(key) + values(value))
                .sum::<usize>()
        }
        _ => 1,
    }
}

#[test]
fn the_loader_copies_what_an_alias_stands_for_so_aliases_of_aliases_grow_tenfold_a_line() {
    // Loaded as the loader of `yaml-rust2` loads it, without the tool's
    // count: each line of the file is some 50 bytes, and each one makes the
    // value ten times as large. Four lines are enough to show it; nine would
    // expand to a thousand million values.
    let mut before = 1;
    for levels in 1..=4 {
        let text = laughs(levels);
        let loaded = YamlLoader::load_from_str(&text).unwrap();
        let last = &loaded[0][format!("l{levels}").as_str()];
        let held = values(last);
        assert_eq!(
            held,
            (10_usize.pow(u32::try_from(levels).unwrap() + 1) - 1) / 9
        );
        assert_eq!(held, 10 * before + 1);
        assert!(text.len() < 60 * (levels + 1), "{text}");
        before = held;
    }
}

/// The finding of a file whose aliases expand to too many values, at
/// `position`.
fn too_many(position: (usize, usize)) -> Finding {
    Finding {
        position: Some(position),
        message: nesting::aliased(),
    }
}

/// The finding of a file whose aliases expand to too much text, at
/// `position`.
fn too_long(position: (usize, usize)) -> Finding {
    Finding {
        position: Some(position),
        message: nesting::aliased_bytes(),
    }
}

#[test]
fn the_refusals_of_aliases_name_their_bound_once_and_end_before_the_place() {
    assert_eq!(ALIASED, 100_000);
    assert_eq!(ALIASED_BYTES, 1_000_000);
    assert_eq!(
        nesting::aliased(),
        "aliases expand to more than 100000 values, which the tool does not read; write the \
         values out instead of using aliases."
    );
    assert_eq!(
        nesting::aliased_bytes(),
        "aliases expand to more than 1000000 bytes of text, which the tool does not read; write \
         the values out instead of using aliases."
    );
    // A reader that names the place adds it after the sentence.
    let error = nesting::yaml(&laughs(5)).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("{} at byte 290 line 6 column 45", nesting::aliased())
    );
}

#[test]
fn aliases_of_aliases_are_refused_at_the_alias_that_passes_the_bound() {
    // Four lines expand to 12340 values through their aliases, and are read.
    assert!(nesting::load_yaml(&laughs(4)).is_ok());
    assert_eq!(yaml::findings(laughs(4).as_bytes()), []);
    // On the fifth line each alias expands to 11111 values: the eighth passes
    // the bound, where it stands. Were the count to let it through, the file
    // would load as some 120000 values, and the test would fail, not hang.
    let text = laughs(5);
    let error = nesting::load_yaml(&text).unwrap_err();
    assert!(nesting::refuses(&error), "{error}");
    assert_eq!(yaml::findings(text.as_bytes()), [too_many((6, 45))]);
    assert_eq!(
        yaml::schema_findings("{}", text.as_bytes()),
        [too_many((6, 45))]
    );
    // Nine lines would expand to a thousand million values, thirty to far
    // more: the count alone, which builds no value, stops at the same alias.
    for levels in [9, 30] {
        let error = nesting::yaml(&laughs(levels)).unwrap_err();
        assert_eq!(error.info(), nesting::aliased(), "{levels}");
        assert_eq!(
            (error.marker().line(), error.marker().col() + 1),
            (6, 45),
            "{levels}"
        );
    }
}

#[test]
fn aliases_that_expand_to_as_many_values_as_the_bound_allows_are_read() {
    // A list of 9999 scalars is 10000 values; ten aliases of it expand to
    // the bound, and an eleventh passes it. A merge key is an alias as well.
    let anchor = format!("a: &a [{}]\n", vec!["x"; 9_999].join(", "));
    let ten = format!("{anchor}b: [{}]\n", ["*a"; 10].join(", "));
    assert!(nesting::load_yaml(&ten).is_ok());
    assert_eq!(yaml::findings(ten.as_bytes()), []);
    let merged = format!("{ten}c:\n  <<: *a\n");
    assert_eq!(yaml::findings(merged.as_bytes()), [too_many((4, 7))]);
    let eleven = format!("{anchor}b: [{}]\n", ["*a"; 11].join(", "));
    assert_eq!(yaml::findings(eleven.as_bytes()), [too_many((2, 45))]);
    // The anchor's own value counts nothing, however large it is: only what
    // its aliases expand to does.
    let large = format!("a: [{}]\n", vec!["x"; 2 * ALIASED].join(", "));
    assert_eq!(yaml::findings(large.as_bytes()), []);
}

#[test]
fn aliases_of_a_long_scalar_count_its_text_and_are_refused_past_the_bound() {
    // One alias of a scalar is one value, but the loader copies its text:
    // ten aliases of 100000 bytes expand to the bound and are read, and an
    // eleventh passes it. Were the count to let it through, the file would
    // load as a little over a megabyte of text.
    let scalar = "x".repeat(ALIASED_BYTES / 10);
    let anchor = format!("a: &a {scalar}\n");
    let ten = format!("{anchor}b: [{}]\n", ["*a"; 10].join(", "));
    assert!(nesting::load_yaml(&ten).is_ok());
    assert_eq!(yaml::findings(ten.as_bytes()), []);
    let eleven = format!("{anchor}b: [{}]\n", ["*a"; 11].join(", "));
    let error = nesting::load_yaml(&eleven).unwrap_err();
    assert!(nesting::refuses(&error), "{error}");
    assert_eq!(yaml::findings(eleven.as_bytes()), [too_long((2, 45))]);
    assert_eq!(
        yaml::schema_findings("{}", eleven.as_bytes()),
        [too_long((2, 45))]
    );
    // The scalars of a mapping count with their keys: each alias of this one
    // expands to 100002 bytes, and the tenth passes the bound.
    let half = "x".repeat(ALIASED_BYTES / 20);
    let mapping = format!(
        "a: &a {{k: {half}, l: {half}}}\nb: [{}]\n",
        ["*a"; 10].join(", ")
    );
    assert_eq!(yaml::findings(mapping.as_bytes()), [too_long((2, 41))]);
    // A scalar of a megabyte named a hundred thousand times would load as a
    // hundred gigabytes: the count alone, which builds no value, stops at its
    // second alias.
    let wide = format!(
        "a: &a {}\nb: [{}]\n",
        "x".repeat(ALIASED_BYTES),
        vec!["*a"; 99_999].join(", ")
    );
    let error = nesting::yaml(&wide).unwrap_err();
    assert_eq!(error.info(), nesting::aliased_bytes());
    assert_eq!((error.marker().line(), error.marker().col() + 1), (2, 9));
}

#[test]
fn the_aliases_of_every_document_of_a_file_count_together() {
    // Each document names its anchor six times, 60006 values; two documents
    // expand to more than the bound together, though each stays within it.
    let document = format!(
        "---\na: &a [{}]\nb: [{}]\n",
        vec!["x"; 10_000].join(", "),
        ["*a"; 6].join(", ")
    );
    assert_eq!(yaml::findings(document.as_bytes()), []);
    let two = format!("{document}{document}");
    let found = yaml::findings(two.as_bytes());
    assert_eq!(found, [too_many((6, 17))], "{found:?}");
}
