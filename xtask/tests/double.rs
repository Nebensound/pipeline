//! The double of crates.io, of its index and of the GitHub API that the test
//! cases of a publish target run against: what it starts from and how it
//! answers, request by request.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::TcpStream;

use serde_json::{Value, json};
use xtask::double::{
    Double, GITHUB_TOKEN, IMAGE, OIDC_REQUEST, OIDC_TOKEN, PAGE, REGISTRY_TOKEN, TOKEN, base64,
    sha256,
};

/// One request to the double: the status and the body of its answer.
fn http(double: &Double, method: &str, path: &str, token: &str, body: &[u8]) -> (u16, String) {
    let address = double.address.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(address).unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nAuthorization: {token}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer[9..12].parse().unwrap();
    let body = answer.split_once("\r\n\r\n").unwrap().1.to_owned();
    (status, body)
}

fn get(double: &Double, path: &str) -> (u16, String) {
    http(double, "GET", path, "", b"")
}

/// The body of a publish call.
fn upload(name: &str, vers: &str, file: &[u8]) -> Vec<u8> {
    let header = json!({ "name": name, "vers": vers }).to_string();
    let mut body = u32::try_from(header.len()).unwrap().to_le_bytes().to_vec();
    body.extend_from_slice(header.as_bytes());
    body.extend_from_slice(&u32::try_from(file.len()).unwrap().to_le_bytes());
    body.extend_from_slice(file);
    body
}

const KNOWN: &str = r#"
[environment]
branches = ["main"]

[[crate]]
name     = "Case-Lib"
versions = [{ vers = "1.0.0", cksum = "artifact" }, { vers = "0.9.0", cksum = "abc", yanked = true }]
"#;

fn artifacts() -> BTreeMap<String, String> {
    BTreeMap::from([("Case-Lib-1.0.0.crate".to_owned(), "f00d".to_owned())])
}

#[test]
fn the_index_lists_what_the_file_says_and_the_checksum_of_an_artifact() {
    let double = Double::start(KNOWN, &artifacts()).unwrap();

    let (status, body) = get(&double, "/index/ca/se/case-lib");
    assert_eq!(status, 200);
    let lines: Vec<Value> = body
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            json!({ "name": "Case-Lib", "vers": "1.0.0", "cksum": "f00d", "yanked": false }),
            json!({ "name": "Case-Lib", "vers": "0.9.0", "cksum": "abc", "yanked": true }),
        ]
    );
    assert_eq!(get(&double, "/index/ot/he/other").0, 404);
    assert_eq!(
        double.calls(),
        ["GET /index/ca/se/case-lib", "GET /index/ot/he/other"]
    );
}

#[test]
fn a_file_the_double_cannot_take_is_named() {
    let none = BTreeMap::new();
    for (text, problem) in [
        ("[crate", "double.toml is no TOML"),
        (
            "[[crate]]\nversions = []\n",
            "a [[crate]] of double.toml names no crate",
        ),
        (
            "[[crate]]\nname = \"x\"\nversions = [{ vers = \"1.0.0\", cksum = \"artifact\" }]\n",
            "double.toml takes the checksum of x-1.0.0.crate, and no build of the case made it",
        ),
    ] {
        let error = Double::start(text, &none).err().unwrap().to_string();
        assert!(error.contains(problem), "{error}");
    }
}

#[test]
fn the_publish_call_takes_a_known_crate_once_with_the_token_of_the_case() {
    let double = Double::start(KNOWN, &artifacts()).unwrap();
    let path = "/api/v1/crates/new";
    let body = upload("case-lib", "1.1.0", b"the crate");

    let (status, answer) = http(&double, "PUT", path, "wrong", &body);
    assert_eq!(status, 403, "{answer}");
    assert!(answer.contains("does not match"), "{answer}");

    let (status, answer) = http(&double, "PUT", path, TOKEN, b"\x01\x00");
    assert_eq!(
        (status, answer.contains("invalid upload request")),
        (400, true)
    );
    let mut longer = body.clone();
    longer.push(0);
    assert_eq!(http(&double, "PUT", path, TOKEN, &longer).0, 400);

    let stranger = upload("stranger", "1.0.0", b"x");
    let (status, answer) = http(&double, "PUT", path, TOKEN, &stranger);
    assert_eq!(status, 403);
    assert!(answer.contains("Trusted Publishing tokens do not support creating new crates"));

    let again = upload("case-lib", "1.0.0", b"x");
    let (status, answer) = http(&double, "PUT", path, TOKEN, &again);
    assert_eq!(status, 400);
    assert!(
        answer.contains("crate version `1.0.0` is already uploaded"),
        "{answer}"
    );

    let (status, answer) = http(&double, "PUT", path, TOKEN, &body);
    assert_eq!(status, 200, "{answer}");
    assert!(answer.contains("warnings"));
    let (_, listed) = get(&double, "/index/ca/se/case-lib");
    let last: Value = serde_json::from_str(listed.lines().last().unwrap()).unwrap();
    assert_eq!(
        last,
        json!({ "name": "case-lib", "vers": "1.1.0", "cksum": sha256(b"the crate"), "yanked": false })
    );
}

#[test]
fn the_github_api_keeps_the_releases_the_stage_writes() {
    let double = Double::start(KNOWN, &artifacts()).unwrap();
    let repo = "/github/repos/case/case";

    assert_eq!(
        get(&double, &format!("{repo}/releases?per_page=100&page=1")),
        (200, "[]".to_owned())
    );
    let (status, _) = http(
        &double,
        "POST",
        &format!("{repo}/git/refs"),
        "",
        br#"{"ref": "refs/tags/v1"}"#,
    );
    assert_eq!(status, 201);
    let (status, notes) = http(
        &double,
        "POST",
        &format!("{repo}/releases/generate-notes"),
        "",
        b"{}",
    );
    assert_eq!((status, notes.contains("The notes.")), (200, true));
    let (status, created) = http(
        &double,
        "POST",
        &format!("{repo}/releases"),
        "",
        br#"{"tag_name": "v1", "draft": true}"#,
    );
    assert_eq!(status, 201);
    let created: Value = serde_json::from_str(&created).unwrap();
    assert_eq!(created["id"], 1);
    assert!(created["upload_url"].as_str().unwrap().contains("{?name}"));

    let (status, patched) = http(
        &double,
        "PATCH",
        &format!("{repo}/releases/1"),
        "",
        br#"{"draft": false}"#,
    );
    assert_eq!(status, 200);
    let patched: Value = serde_json::from_str(&patched).unwrap();
    assert_eq!(patched["draft"], false);
    let (status, shown) = get(&double, &format!("{repo}/releases/1"));
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&shown).unwrap()["immutable"],
        true
    );
    // A PATCH without fields changes nothing.
    assert_eq!(
        http(&double, "PATCH", &format!("{repo}/releases/1"), "", b"null").0,
        200
    );
    assert_eq!(get(&double, &format!("{repo}/releases/7")).0, 404);
    assert_eq!(get(&double, &format!("{repo}/elsewhere")).0, 404);
    assert_eq!(get(&double, "/nowhere").0, 404);
}

#[test]
fn the_releases_hold_the_assets_that_go_up_and_their_signatures() {
    let double = Double::start(KNOWN, &artifacts()).unwrap();
    let releases = "/github/repos/case/case/releases";
    for _ in 0..2 {
        assert_eq!(http(&double, "POST", releases, "", b"{}").0, 201);
    }
    let held = get(&double, &format!("{releases}/1/assets?per_page=100&page=1"));
    assert_eq!(held, (200, "[]".to_owned()));
    assert_eq!(double.holds(&[]), None);

    let (status, answer) = http(&double, "POST", "/uploads/1?name=a", "", b"the asset");
    assert_eq!(status, 201);
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(
        answer,
        json!({
            "id": 1,
            "name": "a",
            "state": "uploaded",
            "digest": format!("sha256:{}", sha256(b"the asset")),
        })
    );
    // No release, no number and no name.
    for path in [
        "/uploads/3?name=a",
        "/uploads/0?name=a",
        "/uploads/x?name=a",
        "/uploads/1",
    ] {
        assert_eq!(http(&double, "POST", path, "", b"x").0, 404, "{path}");
    }
    assert_eq!(double.holds(&["a"]), None);
    assert_eq!(
        double.holds(&["b"]).as_deref(),
        Some("the releases hold the assets [\"a\"], and the case names [\"b\"]")
    );

    // A signature is one of 64 bytes, of the asset of its own release.
    assert_eq!(
        http(&double, "POST", "/uploads/1?name=a.sig", "", &[0; 64]).0,
        201
    );
    assert_eq!(
        double.holds(&["a", "a.sig"]).as_deref(),
        Some("a.sig is no signature of an asset a of its release")
    );
    let double = Double::start(KNOWN, &artifacts()).unwrap();
    assert_eq!(http(&double, "POST", releases, "", b"{}").0, 201);
    assert_eq!(
        http(&double, "POST", "/uploads/1?name=a.sig", "", b"x").0,
        201
    );
    assert_eq!(
        double.holds(&["a.sig"]).as_deref(),
        Some("a.sig is no signature of an asset a of its release")
    );
    assert_eq!(http(&double, "POST", "/uploads/1?name=a", "", b"y").0, 201);
    assert!(double.holds(&["a.sig", "a"]).is_some());

    // The signature the same test vector of RFC 8032 gives for no bytes.
    let signature = "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33b\
                     acc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
    let signature: Vec<u8> = (0..64)
        .map(|index| u8::from_str_radix(&signature[2 * index..2 * index + 2], 16).unwrap())
        .collect();
    let double = Double::start(KNOWN, &artifacts()).unwrap();
    assert_eq!(http(&double, "POST", releases, "", b"{}").0, 201);
    assert_eq!(http(&double, "POST", "/uploads/1?name=a", "", b"").0, 201);
    assert_eq!(
        http(&double, "POST", "/uploads/1?name=a.sig", "", &signature).0,
        201
    );
    assert_eq!(double.holds(&["a", "a.sig"]), None);
}

#[test]
fn the_environment_is_what_the_file_says() {
    let repo = "/github/repos/case/case/environments/stable";
    let none = BTreeMap::new();

    let double = Double::start("", &none).unwrap();
    assert_eq!(get(&double, repo).0, 404);

    let double = Double::start("[environment]\nevery-branch = true\n", &none).unwrap();
    let (_, body) = get(&double, repo);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["deployment_branch_policy"],
        Value::Null
    );

    let double = Double::start("[environment]\nprotected-branches = true\n", &none).unwrap();
    let (_, body) = get(&double, repo);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["deployment_branch_policy"],
        json!({ "protected_branches": true, "custom_branch_policies": false })
    );

    let double = Double::start(KNOWN, &artifacts()).unwrap();
    let (_, body) = get(
        &double,
        &format!("{repo}/deployment-branch-policies?per_page=100&page=1"),
    );
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({ "total_count": 1, "branch_policies": [{ "name": "main", "type": "branch" }] })
    );
}

#[test]
fn a_request_that_breaks_off_gets_no_answer() {
    let double = Double::start("", &BTreeMap::new()).unwrap();
    let address = double.address.strip_prefix("http://").unwrap();
    for sent in [
        &b"\r\n"[..],
        b"GET /x HTTP/1.1\r\nContent-Length: many\r\n\r\n",
        b"GET",
    ] {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(sent).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "");
    }
    // It still answers after them.
    assert_eq!(get(&double, "/nowhere").0, 404);
}

#[test]
fn a_double_that_cannot_listen_is_named() {
    let error = Double::start_on("256.0.0.1:0", "", &BTreeMap::new())
        .err()
        .unwrap()
        .to_string();
    assert!(
        error.contains("the double cannot listen on 256.0.0.1:0"),
        "{error}"
    );
}

#[test]
fn a_request_that_is_no_text_or_ends_early_gets_no_answer() {
    let double = Double::start("", &BTreeMap::new()).unwrap();
    let address = double.address.strip_prefix("http://").unwrap();
    for sent in [
        &b"\xff\xfe / HTTP/1.1\r\n\r\n"[..],
        b"GET / HTTP/1.1\r\n\xff\xfe: x\r\n\r\n",
        b"GET / HTTP/1.1\r\nContent-Length: 10\r\n\r\nshort",
    ] {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(sent).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "");
    }
}

#[test]
fn a_publish_body_that_breaks_off_anywhere_is_refused() {
    let double = Double::start(KNOWN, &artifacts()).unwrap();
    let header = br#"{"name": "case-lib", "vers": "2.0.0"}"#;
    let mut whole = 37_u32.to_le_bytes().to_vec();
    whole.extend_from_slice(header);
    let mut cut_after_json = whole.clone();
    cut_after_json.truncate(4 + 37);
    let mut too_short = whole.clone();
    too_short.extend_from_slice(&9_u32.to_le_bytes());
    too_short.extend_from_slice(b"abc");
    let mut no_json = 3_u32.to_le_bytes().to_vec();
    no_json.extend_from_slice(b"xyz");
    no_json.extend_from_slice(&0_u32.to_le_bytes());
    let mut longer_than_body = 99_u32.to_le_bytes().to_vec();
    longer_than_body.extend_from_slice(b"{}");
    assert_eq!(header.len(), 37);
    for body in [cut_after_json, too_short, no_json, longer_than_body] {
        let (status, answer) = http(&double, "PUT", "/api/v1/crates/new", TOKEN, &body);
        assert_eq!(status, 400, "{answer}");
    }
}

/// The whole answer of the double to a `GET`, its head and its body.
fn raw(double: &Double, path: &str) -> (String, Vec<u8>) {
    let address = double.address.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(address).unwrap();
    let head = format!("GET {path} HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let end = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    (
        String::from_utf8(answer[..end].to_vec()).unwrap(),
        answer[end + 4..].to_vec(),
    )
}

#[test]
fn the_artifacts_of_the_run_are_listed_and_each_archive_redirected_to() {
    let double = Double::start("", &BTreeMap::new()).unwrap();
    double.hand_on("crate-a@1.0.0@x", "a-1.0.0.crate", b"the crate");
    let archive = xtask::double::zipped("a-1.0.0.crate", b"the crate");

    let (status, body) = get(
        &double,
        "/github/repos/case/case/actions/runs/1/artifacts?per_page=100&page=1",
    );
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({
            "total_count": 1,
            "artifacts": [{
                "id": 1,
                "name": "crate-a@1.0.0@x",
                "size_in_bytes": archive.len(),
                "expired": false,
                "digest": format!("sha256:{}", sha256(&archive)),
            }],
        })
    );

    // The API redirects to the storage, which serves the archive.
    let (head, body) = raw(&double, "/github/repos/case/case/actions/artifacts/1/zip");
    assert!(head.starts_with("HTTP/1.1 302 "), "{head}");
    assert!(
        head.contains(&format!("\r\nLocation: {}/storage/1\r\n", double.address)),
        "{head}"
    );
    assert!(body.is_empty());
    let (head, body) = raw(&double, "/storage/1");
    assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
    assert_eq!(body, archive);

    for missing in [
        "/storage/2",
        "/storage/0",
        "/storage/x",
        "/github/repos/case/case/actions/artifacts/2/zip",
        "/github/repos/case/case/actions/artifacts/1",
    ] {
        assert_eq!(get(&double, missing).0, 404, "{missing}");
    }
}

#[test]
fn an_archive_holds_its_one_file_stored_at_its_top() {
    let archive = xtask::double::zipped("a-1.0.0.crate", b"the crate");
    let name = b"a-1.0.0.crate";
    // A local header, the name and the bytes as they are, with the CRC-32
    // of the bytes and their size twice.
    assert_eq!(&archive[..4], b"PK\x03\x04");
    assert_eq!(&archive[8..10], &[0, 0], "stored");
    assert_eq!(&archive[14..18], &0xb650_b6b5_u32.to_le_bytes());
    assert_eq!(&archive[18..22], &9_u32.to_le_bytes());
    assert_eq!(&archive[22..26], &9_u32.to_le_bytes());
    assert_eq!(&archive[30..43], name);
    assert_eq!(&archive[43..52], b"the crate");
    // The central directory, made on Unix, a plain file, and its end.
    assert_eq!(&archive[52..56], b"PK\x01\x02");
    assert_eq!(
        &archive[52 + 38..52 + 42],
        &(0o100_644_u32 << 16).to_le_bytes()
    );
    assert_eq!(&archive[52 + 46..52 + 59], name);
    let end = archive.len() - 22;
    assert_eq!(&archive[end..end + 4], b"PK\x05\x06");
    assert_eq!(&archive[end + 12..end + 16], &59_u32.to_le_bytes());
    assert_eq!(&archive[end + 16..end + 20], &52_u32.to_le_bytes());
}

#[test]
fn the_listing_is_of_the_one_run_and_paged_as_github_pages_it() {
    let double = Double::start("", &BTreeMap::new()).unwrap();
    for n in 1..=3 {
        double.hand_on(&format!("artifact-{n}"), "file", b"x");
    }
    let names = |path: &str| -> (u64, Vec<String>) {
        let (status, body) = get(&double, path);
        assert_eq!(status, 200, "{path}");
        let listing: Value = serde_json::from_str(&body).unwrap();
        (
            listing["total_count"].as_u64().unwrap(),
            listing["artifacts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| format!("{}={}", entry["id"], entry["name"].as_str().unwrap()))
                .collect(),
        )
    };
    let run = "/github/repos/case/case/actions/runs/1/artifacts";

    assert_eq!(
        names(&format!("{run}?per_page=2&page=2")),
        (3, vec!["3=artifact-3".to_owned()])
    );
    assert_eq!(
        names(&format!("{run}?per_page=2&page=1")).1,
        ["1=artifact-1", "2=artifact-2"]
    );
    // Without a query, the first page of 30.
    assert_eq!(names(run).1.len(), 3);
    assert!(names(&format!("{run}?per_page=100&page=2")).1.is_empty());
    // Another run has no artifacts here.
    assert_eq!(
        get(
            &double,
            "/github/repos/case/case/actions/runs/2/artifacts?page=1"
        )
        .0,
        404
    );
}

#[test]
fn the_oidc_provider_hands_out_the_token_of_the_case_for_the_token_that_asks() {
    let double = Double::start("", &BTreeMap::new()).unwrap();

    let (status, body) = http(&double, "GET", "/oidc", "Bearer wrong", b"");
    assert_eq!(status, 401, "{body}");
    let (status, body) = http(
        &double,
        "GET",
        "/oidc",
        &format!("Bearer {OIDC_REQUEST}"),
        b"",
    );
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["value"],
        OIDC_TOKEN
    );
}

/// A request of the deployments of GitHub Pages with the run's token.
fn pages(double: &Double, method: &str, rest: &str, body: &Value) -> (u16, Value) {
    let (status, answer) = http(
        double,
        method,
        &format!("/github/repos/case/case/pages/deployments{rest}"),
        &format!("Bearer {GITHUB_TOKEN}"),
        body.to_string().as_bytes(),
    );
    (status, serde_json::from_str(&answer).unwrap_or(Value::Null))
}

/// A request that creates a deployment of the first artifact of the run.
fn deployment() -> Value {
    json!({ "artifact_id": 1, "pages_build_version": "abc", "oidc_token": OIDC_TOKEN })
}

#[test]
fn a_deployment_is_created_from_an_artifact_with_the_tokens_of_the_case() {
    let double = Double::start("", &BTreeMap::new()).unwrap();
    double.hand_on("site-.@1.0.0@abc", "artifact.tar", b"the pages");

    // Another token of the run is refused, and so is a request that names
    // no artifact of the run, another OIDC token, or no version.
    let (status, _) = http(
        &double,
        "POST",
        "/github/repos/case/case/pages/deployments",
        "Bearer wrong",
        deployment().to_string().as_bytes(),
    );
    assert_eq!(status, 403);
    for (key, value) in [
        ("artifact_id", json!(2)),
        ("artifact_id", json!(0)),
        ("artifact_id", json!("1")),
        ("oidc_token", json!("wrong")),
        ("pages_build_version", json!("")),
        ("pages_build_version", Value::Null),
    ] {
        let mut body = deployment();
        body[key] = value;
        assert_eq!(pages(&double, "POST", "", &body).0, 400, "{body}");
    }

    let (status, created) = pages(&double, "POST", "", &deployment());
    assert_eq!(status, 200);
    // Named by the version of its build, as GitHub names it.
    assert_eq!(created["id"], "abc");
    assert_eq!(created["page_url"], PAGE);
    // It succeeds at the first read, as the case names no statuses.
    assert_eq!(
        pages(&double, "GET", "/abc", &Value::Null),
        (200, json!({ "status": "succeed" }))
    );
    for missing in ["/1", "/x", "/abc/elsewhere"] {
        assert_eq!(
            pages(&double, "GET", missing, &Value::Null).0,
            404,
            "{missing}"
        );
    }
    assert_eq!(pages(&double, "PUT", "/abc", &Value::Null).0, 404);
}

#[test]
fn a_deployment_reads_the_statuses_of_the_file_and_ends_when_cancelled() {
    let text = "[pages]\nstatuses = [\"deployment_queued\", \"deployment_in_progress\"]\n";
    let double = Double::start(text, &BTreeMap::new()).unwrap();
    double.hand_on("site-.@1.0.0@abc", "artifact.tar", b"the pages");
    pages(&double, "POST", "", &deployment());

    let status = |double: &Double| pages(double, "GET", "/abc", &Value::Null).1["status"].clone();
    assert_eq!(status(&double), "deployment_queued");
    assert_eq!(status(&double), "deployment_in_progress");
    // The last status again and again, until the deployment is cancelled.
    assert_eq!(status(&double), "deployment_in_progress");
    assert_eq!(pages(&double, "POST", "/abc/cancel", &json!({})).0, 204);
    assert_eq!(status(&double), "deployment_cancelled");
}

#[test]
fn github_pages_turned_off_creates_no_deployment() {
    let double = Double::start("[pages]\nenabled = false\n", &BTreeMap::new()).unwrap();
    double.hand_on("site-.@1.0.0@abc", "artifact.tar", b"the pages");

    assert_eq!(
        pages(&double, "POST", "", &deployment()),
        (404, json!({ "message": "Not Found" }))
    );
}

/// One request to the double: the status, the head and the body of its
/// answer.
fn exchange(
    double: &Double,
    method: &str,
    path: &str,
    authorization: &str,
    body: &[u8],
) -> (u16, String, String) {
    let address = double.address.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(address).unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nAuthorization: {authorization}\r\nContent-Length: \
         {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer[9..12].parse().unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    (status, head.to_owned(), body.to_owned())
}

/// The token of the registry, as the stage carries it.
fn bearer() -> String {
    format!("Bearer {REGISTRY_TOKEN}")
}

#[test]
fn the_registry_hands_out_its_token_for_the_token_of_the_run_alone() {
    let double = Double::start("", &BTreeMap::new()).unwrap();

    // Without its token it names where to get one, on its own host.
    let (status, head, _) = exchange(&double, "GET", "/v2/", "", b"");
    assert_eq!(status, 401);
    assert!(
        head.contains(&format!(
            "WWW-Authenticate: Bearer realm=\"{}/token\",service=\"registry.case\"",
            double.address
        )),
        "{head}"
    );
    assert_eq!(
        exchange(&double, "GET", "/token?scope=x", "Basic wrong", b"").0,
        401
    );
    let basic = format!(
        "Basic {}",
        base64(format!("case:{GITHUB_TOKEN}").as_bytes())
    );
    let (status, _, body) = exchange(&double, "GET", "/token?scope=x", &basic, b"");
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({ "token": REGISTRY_TOKEN, "expires_in": 300 })
    );
    assert_eq!(exchange(&double, "GET", "/v2/", &bearer(), b"").0, 200);
    assert_eq!(
        exchange(&double, "GET", "/v2/other/image/tags/list", &bearer(), b"").0,
        404
    );
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    assert_eq!(base64(b"fooba"), "Zm9vYmE=");
}

#[test]
fn the_registry_takes_blobs_by_their_digest_and_a_manifest_whose_blobs_it_holds() {
    let double = Double::start("", &BTreeMap::new()).unwrap();
    let image = format!("/v2/{IMAGE}");
    let blob = b"a layer";
    let digest = format!("sha256:{}", sha256(blob));

    assert_eq!(
        exchange(
            &double,
            "HEAD",
            &format!("{image}/blobs/{digest}"),
            &bearer(),
            b""
        )
        .0,
        404
    );
    let (status, head, _) = exchange(
        &double,
        "POST",
        &format!("{image}/blobs/uploads/"),
        &bearer(),
        b"",
    );
    assert_eq!(status, 202);
    assert!(
        head.contains(&format!("Location: {image}/blobs/uploads/1")),
        "{head}"
    );
    let upload = format!("{image}/blobs/uploads/1");
    let query = format!("?digest={}", digest.replace(':', "%3A"));
    assert_eq!(
        exchange(
            &double,
            "PUT",
            &format!("{upload}?digest=sha256%3A00"),
            &bearer(),
            blob
        )
        .0,
        400
    );
    let (status, head, _) = exchange(&double, "PUT", &format!("{upload}{query}"), &bearer(), blob);
    assert_eq!(status, 201);
    assert!(
        head.contains(&format!("Docker-Content-Digest: {digest}")),
        "{head}"
    );
    let (status, _, body) = exchange(
        &double,
        "HEAD",
        &format!("{image}/blobs/{digest}"),
        &bearer(),
        b"",
    );
    assert_eq!((status, body.as_str()), (200, ""));

    let manifest = |layer: &str| {
        json!({ "config": { "digest": digest }, "layers": [{ "digest": layer }] })
            .to_string()
            .into_bytes()
    };
    let tag = format!("{image}/manifests/1.0.0");
    assert_eq!(
        exchange(&double, "PUT", &tag, &bearer(), &manifest("sha256:00")).0,
        400
    );
    assert_eq!(exchange(&double, "HEAD", &tag, &bearer(), b"").0, 404);
    let pushed = manifest(&digest);
    let (status, head, _) = exchange(&double, "PUT", &tag, &bearer(), &pushed);
    assert_eq!(status, 201);
    let own = format!("sha256:{}", sha256(&pushed));
    assert!(
        head.contains(&format!("Docker-Content-Digest: {own}")),
        "{head}"
    );
    let (status, head, _) = exchange(&double, "HEAD", &tag, &bearer(), b"");
    assert_eq!(status, 200);
    assert!(
        head.contains(&format!("Docker-Content-Digest: {own}")),
        "{head}"
    );
    assert_eq!(double.tags(), BTreeMap::from([("1.0.0".to_owned(), own)]));
    assert_eq!(exchange(&double, "DELETE", &tag, &bearer(), b"").0, 404);
}

#[test]
fn the_registry_starts_from_the_tags_of_the_file_and_answers_its_digest() {
    let text = "[registry]\nanswered = \"sha256:00\"\n\n[registry.tags]\n\"1.0.0\" = \"sha256:11\"\n\"2.0.0\" = 2\n";
    let double = Double::start(text, &BTreeMap::new()).unwrap();
    let image = format!("/v2/{IMAGE}");
    let (status, head, _) = exchange(
        &double,
        "HEAD",
        &format!("{image}/manifests/1.0.0"),
        &bearer(),
        b"",
    );
    assert_eq!(status, 200);
    assert!(head.contains("Docker-Content-Digest: sha256:11"), "{head}");
    let empty = json!({ "layers": [] }).to_string();
    let (status, head, _) = exchange(
        &double,
        "PUT",
        &format!("{image}/manifests/latest"),
        &bearer(),
        empty.as_bytes(),
    );
    // A manifest whose configuration the registry does not hold is refused;
    // one whose blobs it holds is answered with the digest the case names.
    assert_eq!(status, 400, "{head}");
    let double = Double::start("[registry]\nanswered = \"sha256:00\"\n", &BTreeMap::new()).unwrap();
    let blob = b"{}";
    let digest = format!("sha256:{}", sha256(blob));
    exchange(
        &double,
        "POST",
        &format!("{image}/blobs/uploads/"),
        &bearer(),
        b"",
    );
    exchange(
        &double,
        "PUT",
        &format!(
            "{image}/blobs/uploads/1?digest={}",
            digest.replace(':', "%3A")
        ),
        &bearer(),
        blob,
    );
    let manifest = json!({ "config": { "digest": digest }, "layers": [] }).to_string();
    let (status, head, _) = exchange(
        &double,
        "PUT",
        &format!("{image}/manifests/latest"),
        &bearer(),
        manifest.as_bytes(),
    );
    assert_eq!(status, 201);
    assert!(head.contains("Docker-Content-Digest: sha256:00"), "{head}");
}
