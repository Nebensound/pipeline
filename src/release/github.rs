//! The calls of the GitHub REST API the release stage makes, and the one
//! `declare` makes for the visibility of the repository, through curl.
//!
//! Every request goes through curl ([`super::curl`]), the token on curl's
//! standard input, never on its command line.
//!
//! Every call is made once. A request that wrote something and whose answer
//! was lost would write twice if it were repeated, so a failed call fails the
//! stage, and the re-run takes up what it left.
//!
//! An archive is uploaded the same way: curl reads the file itself, named in
//! its configuration, to the address GitHub gives the release for its assets.
//!
//! The artifacts of a run are listed here, and the address of an artifact's
//! archive asked for; curl follows no redirect, so the token goes to the API
//! alone. The archive itself is fetched without it ([`super::artifacts`]).

use std::ffi::OsString;
use std::path::Path;

use serde_json::{Value, json};

use super::curl::{self, Body, Service};
use crate::build::cargo_package::encoded;

/// What a call of the API needs: the repository and how to reach it.
#[derive(Clone, PartialEq, Eq)]
pub struct GitHub {
    /// The address of the API, without a slash at the end, such as
    /// `https://api.github.com`.
    pub api: String,
    /// The repository as `owner/name`.
    pub repository: String,
    /// The token of the call: for the release stage one that may write to the
    /// repository, for the visibility the read token of the run.
    pub token: String,
    /// Where curl is looked for: the `PATH`.
    pub search_path: OsString,
    /// The protocols a request may use, in the form curl's `--proto` takes:
    /// `=https` in a run.
    pub protocols: String,
}

impl std::fmt::Debug for GitHub {
    // The token is shown as stars, so that no `{:?}` puts it in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHub")
            .field("api", &self.api)
            .field("repository", &self.repository)
            .field("token", &"***")
            .field("search_path", &self.search_path)
            .field("protocols", &self.protocols)
            .finish()
    }
}

/// A release as the list of the repository's releases names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Its number.
    pub id: u64,
    /// The tag it records.
    pub tag: String,
    /// Whether it is still a draft.
    pub draft: bool,
    /// Where its assets are uploaded to, as GitHub names it, with the
    /// template of the query behind it.
    pub upload: String,
}

/// A draft the stage created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// Its number.
    pub id: u64,
    /// Where its assets are uploaded to, as GitHub names it.
    pub upload: String,
}

/// An asset of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// Its number.
    pub id: u64,
    /// The name of its file.
    pub name: String,
    /// Whether its upload went through: GitHub keeps an asset whose upload
    /// broke off as well, in another state.
    pub uploaded: bool,
    /// Its digest as GitHub gives it, such as `sha256:<hex>`, if it gives one.
    pub digest: Option<String>,
}

/// A published release, as GitHub shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// Its page.
    pub url: String,
    /// Whether GitHub holds it immutable.
    pub immutable: bool,
}

/// An artifact of a workflow run, as the listing of the run's artifacts
/// names it. Its name is the build's, and untrusted: a build runs code of the
/// repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// Its number.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// The size of its archive, in bytes.
    pub size: u64,
    /// The digest of its archive as GitHub gives it, such as `sha256:<hex>`,
    /// if it gives one.
    pub digest: Option<String>,
    /// Whether it expired, and its archive is gone.
    pub expired: bool,
}

/// Which branches may run a job in an environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deployable {
    /// The repository has no such environment.
    Missing,
    /// Every branch: it has no deployment branch policy.
    Every,
    /// The protected branches, whichever those are.
    Protected,
    /// The branches and tags its policies name, each name with its type,
    /// `branch` or `tag`.
    Named(Vec<(String, String)>),
}

/// A deployment of GitHub Pages, as GitHub created it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployment {
    /// Its number, as GitHub gives it: a number or a text.
    pub id: String,
    /// The address of the site.
    pub page: String,
}

/// Why a read of the API failed, and whether the failure is transient: no
/// answer at all, a status of the 5xx kind, or 429, too many requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    /// What went wrong, in a sentence.
    pub message: String,
    /// Whether the failure is transient.
    pub transient: bool,
}

/// How long a call of GitHub may take at most, in seconds.
pub const CALL_TIME: u64 = 60;

/// How long the upload of an archive to a release may take at most, in
/// seconds.
pub const UPLOAD_TIME: u64 = 600;

/// How many releases one page of the list holds: the most GitHub gives.
const PAGE: usize = 100;

impl GitHub {
    /// How GitHub shows the repository: `public`, `private` or `internal`.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails or its answer names no
    /// visibility.
    pub fn visibility(&self) -> Result<String, String> {
        let answer = self.call("GET", "", None)?;
        text(&answer, "visibility", "GET", "the repository")
    }

    /// Every release of the repository, drafts included, page by page.
    ///
    /// # Errors
    ///
    /// Returns a sentence when a call fails or its answer is not a list of
    /// releases.
    pub fn releases(&self) -> Result<Vec<Listed>, String> {
        let mut all = Vec::new();
        for page in 1.. {
            let path = format!("releases?per_page={PAGE}&page={page}");
            let answer = self.call("GET", &path, None)?;
            let entries = answer
                .as_array()
                .ok_or_else(|| unexpected("GET", &path, "a list"))?;
            for entry in entries {
                all.push(Listed {
                    id: number(entry, "a release", "GET", &path)?,
                    tag: text(entry, "tag_name", "GET", &path)?,
                    draft: flag(entry, "draft", "GET", &path)?,
                    upload: text(entry, "upload_url", "GET", &path)?,
                });
            }
            if entries.len() < PAGE {
                break;
            }
        }
        Ok(all)
    }

    /// Creates a lightweight tag on a commit.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails.
    pub fn create_tag(&self, tag: &str, commit: &str) -> Result<(), String> {
        let body = json!({ "ref": format!("refs/tags/{tag}"), "sha": commit });
        self.call("POST", "git/refs", Some(&body)).map(drop)
    }

    /// The notes GitHub generates for a tag, against the tag before it.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails or its answer holds no notes.
    pub fn generate_notes(&self, tag: &str, previous: &str) -> Result<String, String> {
        let path = "releases/generate-notes";
        let body = json!({ "tag_name": tag, "previous_tag_name": previous });
        let answer = self.call("POST", path, Some(&body))?;
        text(&answer, "body", "POST", path)
    }

    /// Creates a release of a tag as a draft, a full release, and returns its
    /// number and where its assets go.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails or its answer holds no number
    /// or no address for the assets.
    pub fn create_draft(
        &self,
        tag: &str,
        commit: &str,
        title: &str,
        notes: &str,
    ) -> Result<Draft, String> {
        let path = "releases";
        let body = json!({
            "tag_name": tag,
            "target_commitish": commit,
            "name": title,
            "body": notes,
            "draft": true,
            "prerelease": false,
        });
        let answer = self.call("POST", path, Some(&body))?;
        Ok(Draft {
            id: number(&answer, "a release", "POST", path)?,
            upload: text(&answer, "upload_url", "POST", path)?,
        })
    }

    /// Every asset of a release, page by page.
    ///
    /// # Errors
    ///
    /// Returns a sentence when a call fails or its answer is not a list of
    /// assets.
    pub fn assets(&self, release: u64) -> Result<Vec<Asset>, String> {
        let mut all = Vec::new();
        for page in 1.. {
            let path = format!("releases/{release}/assets?per_page={PAGE}&page={page}");
            let answer = self.call("GET", &path, None)?;
            let entries = answer
                .as_array()
                .ok_or_else(|| unexpected("GET", &path, "a list"))?;
            for entry in entries {
                all.push(asset(entry, "GET", &path)?);
            }
            if entries.len() < PAGE {
                break;
            }
        }
        Ok(all)
    }

    /// Deletes an asset of a draft.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails.
    pub fn delete_asset(&self, asset: u64) -> Result<(), String> {
        self.call("DELETE", &format!("releases/assets/{asset}"), None)
            .map(drop)
    }

    /// Uploads a file as an asset named `name` to the address `upload` a
    /// release gives for its assets, and returns the asset as GitHub holds it.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails or its answer is no asset.
    pub fn upload(&self, upload: &str, name: &str, file: &Path) -> Result<Asset, String> {
        // GitHub names the address with the template of its query behind it,
        // `{?name,label}`.
        let address = upload
            .split_once('{')
            .map_or(upload, |(address, _)| address);
        let url = format!("{address}?name={}", encoded(name));
        let answer = self.request("POST", &url, &url, &Body::File(file), false)?;
        asset(&answer, "POST", &url)
    }

    /// Publishes a draft as a full release, marked as the latest release or
    /// not: GitHub honours that mark only in the call that publishes.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails.
    pub fn publish(&self, id: u64, latest: bool) -> Result<(), String> {
        let body = json!({
            "draft": false,
            "prerelease": false,
            "make_latest": if latest { "true" } else { "false" },
        });
        self.call("PATCH", &format!("releases/{id}"), Some(&body))
            .map(drop)
    }

    /// A release as GitHub shows it.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails or its answer holds no page.
    pub fn release(&self, id: u64) -> Result<Shown, String> {
        let path = format!("releases/{id}");
        let answer = self.call("GET", &path, None)?;
        Ok(Shown {
            url: text(&answer, "html_url", "GET", &path)?,
            immutable: answer["immutable"] == Value::Bool(true),
        })
    }

    /// Every artifact of the workflow run `run`, page by page.
    ///
    /// # Errors
    ///
    /// Returns a sentence when a call fails or its answer is not a list of
    /// artifacts, each with its number, name, size and whether it expired.
    pub fn artifacts(&self, run: u64) -> Result<Vec<Artifact>, String> {
        let mut all = Vec::new();
        for page in 1.. {
            let path = format!("actions/runs/{run}/artifacts?per_page={PAGE}&page={page}");
            let answer = self.call("GET", &path, None)?;
            let entries = answer["artifacts"]
                .as_array()
                .ok_or_else(|| unexpected("GET", &path, "`artifacts`"))?;
            for entry in entries {
                all.push(Artifact {
                    id: number(entry, "an artifact", "GET", &path)?,
                    name: text(entry, "name", "GET", &path)?,
                    size: entry["size_in_bytes"]
                        .as_u64()
                        .ok_or_else(|| unexpected("GET", &path, "`size_in_bytes`"))?,
                    digest: entry["digest"].as_str().map(ToOwned::to_owned),
                    expired: flag(entry, "expired", "GET", &path)?,
                });
            }
            if entries.len() < PAGE {
                break;
            }
        }
        Ok(all)
    }

    /// Where the archive of the artifact `id` lies: the address the API
    /// redirects to. The redirect is not followed, so the token reaches the
    /// API alone.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails, GitHub refuses it, or answers
    /// without a redirect.
    pub fn archive_address(&self, id: u64) -> Result<String, String> {
        let path = format!("actions/artifacts/{id}/zip");
        let url = format!("{}/repos/{}/{path}", self.api, self.repository);
        let headers = self.headers();
        let (status, answer, address) =
            curl::redirect(&self.service(&headers, CALL_TIME), &url, &path)?;
        if !(200..400).contains(&status) {
            return Err(refused("GitHub", "GET", &path, status, &answer));
        }
        if !(300..400).contains(&status) || address.is_empty() {
            return Err(unexpected("GET", &path, "a redirect to the archive"));
        }
        Ok(address)
    }

    /// Which branches may run a job in the environment `name`, as its
    /// deployment branch policy says.
    ///
    /// # Errors
    ///
    /// Returns a sentence when a call fails or its answer is no environment
    /// or no list of branch policies.
    pub fn deployable(&self, name: &str) -> Result<Deployable, String> {
        let path = format!("environments/{}", encoded(name));
        let url = format!("{}/repos/{}/{path}", self.api, self.repository);
        let answer = self.request("GET", &url, &path, &Body::None, true)?;
        if answer.is_null() {
            return Ok(Deployable::Missing);
        }
        let policy = &answer["deployment_branch_policy"];
        if !policy.is_null() && flag(policy, "custom_branch_policies", "GET", &path)? {
            let mut all = Vec::new();
            for page in 1.. {
                let listing =
                    format!("{path}/deployment-branch-policies?per_page={PAGE}&page={page}");
                let answer = self.call("GET", &listing, None)?;
                let entries = answer["branch_policies"]
                    .as_array()
                    .ok_or_else(|| unexpected("GET", &listing, "`branch_policies`"))?;
                for entry in entries {
                    let kind = entry["type"].as_str().unwrap_or("branch").to_owned();
                    all.push((text(entry, "name", "GET", &listing)?, kind));
                }
                if entries.len() < PAGE {
                    break;
                }
            }
            return Ok(Deployable::Named(all));
        }
        if !policy.is_null() && flag(policy, "protected_branches", "GET", &path)? {
            return Ok(Deployable::Protected);
        }
        Ok(Deployable::Every)
    }

    /// Creates a deployment of GitHub Pages from the artifact `artifact` of
    /// the run, for the commit `commit`, with the OIDC token of the job, as
    /// `actions/deploy-pages` creates one. It names no environment, so GitHub
    /// takes its default, `github-pages`.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails or its answer holds no number
    /// of a deployment or no address of the site.
    pub fn deploy_pages(
        &self,
        artifact: u64,
        commit: &str,
        oidc: &str,
    ) -> Result<Deployment, String> {
        let path = "pages/deployments";
        let body = json!({
            "artifact_id": artifact,
            "pages_build_version": commit,
            "oidc_token": oidc,
        });
        let answer = self.call("POST", path, Some(&body))?;
        let id = match &answer["id"] {
            Value::Number(number) => number.to_string(),
            Value::String(text) if !text.is_empty() => text.clone(),
            _ => return Err(unexpected("POST", path, "the number of a deployment")),
        };
        Ok(Deployment {
            id,
            page: text(&answer, "page_url", "POST", path)?,
        })
    }

    /// The status of the deployment of GitHub Pages `id`, such as
    /// `deployment_in_progress` or `succeed`.
    ///
    /// # Errors
    ///
    /// Returns why the read failed, and whether the failure is transient: no
    /// answer at all, a status of the 5xx kind, or 429, too many requests. An
    /// answer without a status is not.
    pub fn pages_status(&self, id: &str) -> Result<String, Unread> {
        let path = format!("pages/deployments/{}", encoded(id));
        let url = format!("{}/repos/{}/{path}", self.api, self.repository);
        let headers = self.headers();
        let (status, answer) = curl::request(
            &self.service(&headers, CALL_TIME),
            "GET",
            &url,
            &path,
            &Body::None,
        )
        .map_err(|message| Unread {
            message,
            transient: true,
        })?;
        if !(200..300).contains(&status) {
            return Err(Unread {
                message: refused("GitHub", "GET", &path, status, &answer),
                transient: status >= 500 || status == 429,
            });
        }
        serde_json::from_str::<Value>(&answer)
            .ok()
            .and_then(|answer| answer["status"].as_str().map(ToOwned::to_owned))
            .ok_or_else(|| Unread {
                message: unexpected("GET", &path, "`status`"),
                transient: false,
            })
    }

    /// Cancels the deployment of GitHub Pages `id`.
    ///
    /// # Errors
    ///
    /// Returns a sentence when the call fails.
    pub fn cancel_pages(&self, id: &str) -> Result<(), String> {
        // An empty body, so that the request carries its length.
        let path = format!("pages/deployments/{}/cancel", encoded(id));
        self.call("POST", &path, Some(&json!({}))).map(drop)
    }

    /// One call of the API on the repository: `path` below
    /// `repos/<owner>/<name>/`, or the repository itself for an empty one,
    /// with a JSON body if one is given: the answer of a call that succeeded.
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let mut url = format!("{}/repos/{}", self.api, self.repository);
        if !path.is_empty() {
            url.push('/');
            url.push_str(path);
        }
        let body = body.map_or(Body::None, Body::Json);
        self.request(method, &url, path, &body, false)
    }

    /// One request to `url`, named `path` in what it says: the answer of a
    /// request that succeeded, [`Value::Null`] for one that answered with
    /// nothing, as a deletion does.
    ///
    /// With `missing`, an answer `404` is [`Value::Null`] as well, for a
    /// read of what may not exist.
    fn request(
        &self,
        method: &str,
        url: &str,
        path: &str,
        body: &Body<'_>,
        missing: bool,
    ) -> Result<Value, String> {
        let headers = self.headers();
        let max_time = if matches!(body, Body::File(_)) {
            UPLOAD_TIME
        } else {
            CALL_TIME
        };
        let (status, answer) =
            curl::request(&self.service(&headers, max_time), method, url, path, body)?;
        if status == 404 && missing {
            return Ok(Value::Null);
        }
        if !(200..300).contains(&status) {
            return Err(refused("GitHub", method, path, status, &answer));
        }
        if answer.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&answer).map_err(|_| unexpected(method, path, "JSON"))
    }
}

impl GitHub {
    /// The headers of every call of the API, the token's among them.
    fn headers(&self) -> [String; 3] {
        [
            "Accept: application/vnd.github+json".to_owned(),
            "X-GitHub-Api-Version: 2022-11-28".to_owned(),
            format!("Authorization: Bearer {}", self.token),
        ]
    }

    /// The API as a service of curl, with these headers and this limit of
    /// time.
    fn service<'s>(&'s self, headers: &'s [String], max_time: u64) -> Service<'s> {
        Service {
            name: "GitHub",
            search_path: &self.search_path,
            protocols: &self.protocols,
            headers,
            max_time,
            secret_address: false,
        }
    }
}

/// The sentence for a request a service refused: its status and the message
/// of its answer, `message` in GitHub's JSON or the first `detail` of the
/// `errors` in that of crates.io, else the answer as it is.
pub(crate) fn refused(
    service: &str,
    method: &str,
    path: &str,
    status: u16,
    answer: &str,
) -> String {
    let parsed = serde_json::from_str::<Value>(answer).ok();
    let message = parsed
        .as_ref()
        .and_then(|value| {
            value["message"]
                .as_str()
                .or_else(|| value["errors"][0]["detail"].as_str())
        })
        .map_or_else(|| answer.trim().to_owned(), ToOwned::to_owned);
    format!("{service} refused {method} {path} with {status}: {message}")
}

/// The sentence for an answer that lacks what the call expects.
fn unexpected(method: &str, path: &str, what: &str) -> String {
    format!("GitHub answered {method} {path} without {what}")
}

/// The number of a release or an asset (`what`) in an answer.
fn number(value: &Value, what: &str, method: &str, path: &str) -> Result<u64, String> {
    value["id"]
        .as_u64()
        .ok_or_else(|| unexpected(method, path, &format!("the number of {what}")))
}

/// An asset in an answer.
fn asset(value: &Value, method: &str, path: &str) -> Result<Asset, String> {
    Ok(Asset {
        id: number(value, "an asset", method, path)?,
        name: text(value, "name", method, path)?,
        uploaded: text(value, "state", method, path)? == "uploaded",
        digest: value["digest"].as_str().map(ToOwned::to_owned),
    })
}

/// A text field of an answer.
fn text(value: &Value, field: &str, method: &str, path: &str) -> Result<String, String> {
    value[field]
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| unexpected(method, path, &format!("`{field}`")))
}

/// A yes or no field of an answer.
fn flag(value: &Value, field: &str, method: &str, path: &str) -> Result<bool, String> {
    value[field]
        .as_bool()
        .ok_or_else(|| unexpected(method, path, &format!("`{field}`")))
}
