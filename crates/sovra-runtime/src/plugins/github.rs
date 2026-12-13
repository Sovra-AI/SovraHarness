//! Reads one GitHub repository at a single commit. Public repositories are read with
//! unsigned requests, so the person's GitHub access never leaves for them. Only when
//! GitHub answers "not found" and the person is signed in does the reader ask again
//! with their access; a repository it can then see is private, and every later read
//! of it is signed and goes through GitHub's API. File contents are pinned to one
//! commit, so a branch moving during the download cannot mix two versions.

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use futures::{StreamExt as _, TryStreamExt as _};
use serde::Deserialize;
use sovra_core::github::GitHubKey;
use sovra_core::plugins::{
    FetchedFile, GitHubHosts, GitHubPin, GitHubRepository, MAX_GITHUB_FILE_BYTES,
    MAX_GITHUB_RESOURCE_BYTES, MAX_MODULE_BYTES, MAX_WORKSPACE_ASSET_BYTES, PluginEntry,
    PluginStore, RepositorySnapshot, WORKSPACE_MANIFEST_PATH, WorkspaceManifest, plan_repository,
    valid_commit,
};
use sovra_core::skills::SkillError;

const MAX_METADATA_BYTES: usize = 1024 * 1024;
const MAX_TREE_BYTES: usize = 8 * 1024 * 1024;
/// Skill folders can hold dozens of small files; a few at a time keeps adding quick
/// without opening many connections at once.
const PARALLEL_DOWNLOADS: usize = 6;

pub(super) struct Head {
    pub(super) commit: String,
    pub(super) description: Option<String>,
}

#[derive(Deserialize)]
struct RepositoryInfo {
    default_branch: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize)]
struct Visibility {
    #[serde(default)]
    private: bool,
}

/// One finished download, tagged with the skill (by plan index) it belongs to.
pub(super) struct Snapshot {
    pub(super) entry: PluginEntry,
    pub(super) bytes: Vec<u8>,
    pub(super) pin: GitHubPin,
    pub(super) left_out: Vec<String>,
}

/// An error sentence as a clause: "The skill name…." becomes "the skill name…".
/// One client for every GitHub read (see `super::downloader` for why).
fn client() -> Result<reqwest::Client, SkillError> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    // Redirects are refused so a moved repository is reported, not silently followed.
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        // A large listing on a slow connection keeps going while data arrives.
        .read_timeout(super::DOWNLOAD_IDLE)
        .timeout(super::DOWNLOAD_LONGEST)
        .user_agent("Sovra")
        .build()
        .map_err(|_| SkillError("The GitHub reader could not start.".into()))?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

pub(super) struct Reader {
    client: reqwest::Client,
    hosts: GitHubHosts,
    /// The person's GitHub access, used only for repositories in `private`.
    access: Option<GitHubKey>,
    /// `owner/name` (lowercase) of repositories GitHub showed only with `access`.
    private: Mutex<BTreeSet<String>>,
}

/// Why one request failed; "not found" may still be a private repository.
enum Failure {
    NotFound,
    Other(SkillError),
}

impl From<SkillError> for Failure {
    fn from(error: SkillError) -> Self {
        Self::Other(error)
    }
}

/// Where one read goes: an API path with an optional query, or a file at a commit.
enum Read<'a> {
    Api(&'a [&'a str], Option<(&'a str, &'a str)>),
    File { commit: &'a str, path: &'a str },
}

fn key_of(repository: &GitHubRepository) -> String {
    format!("{}/{}", repository.owner, repository.name).to_ascii_lowercase()
}

impl Reader {
    pub(super) fn new(hosts: &GitHubHosts, access: Option<GitHubKey>) -> Result<Self, SkillError> {
        Ok(Self {
            client: client()?,
            hosts: hosts.clone(),
            access,
            private: Mutex::new(BTreeSet::new()),
        })
    }

    fn is_private(&self, repository: &GitHubRepository) -> bool {
        self.private
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&key_of(repository))
    }

    /// One read of `repository`, unsigned unless it is known to be private. A "not
    /// found" with access available asks GitHub once, signed, whether the person can
    /// see the repository; if so it is private and the read is repeated signed.
    async fn read(
        &self,
        repository: &GitHubRepository,
        read: Read<'_>,
        accept: &str,
        limit: usize,
    ) -> Result<Vec<u8>, SkillError> {
        if !self.is_private(repository) {
            match self.unsigned(repository, &read, accept, limit).await {
                Ok(bytes) => return Ok(bytes),
                Err(Failure::Other(error)) => return Err(error),
                Err(Failure::NotFound) => {
                    let Some(access) = &self.access else {
                        return Err(SkillError(NOT_FOUND_SIGNED_OUT.into()));
                    };
                    let probe = address(
                        &self.hosts.api,
                        &["repos", &repository.owner, &repository.name],
                    )?;
                    match self
                        .get(
                            probe,
                            "application/vnd.github+json",
                            MAX_METADATA_BYTES,
                            Some(access),
                        )
                        .await
                    {
                        // Only a repository GitHub itself calls private is read with
                        // the access. A missing file in a public repository stays an
                        // unsigned "not found", so public reads never carry it.
                        Ok(bytes)
                            if serde_json::from_slice::<Visibility>(&bytes)
                                .is_ok_and(|visibility| visibility.private) =>
                        {
                            self.private
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .insert(key_of(repository));
                        }
                        Ok(_) => return Err(SkillError(NOT_FOUND_PUBLIC.into())),
                        Err(Failure::NotFound) => {
                            return Err(SkillError(NOT_FOUND_SIGNED_IN.into()));
                        }
                        Err(Failure::Other(error)) => return Err(error),
                    }
                }
            }
        }
        let access = self.access.as_ref();
        let url = match read {
            Read::Api(segments, query) => api_address(&self.hosts.api, segments, query)?,
            Read::File { commit, path } => {
                // Private files come from the contents API, which honours the access.
                let mut segments = vec![
                    "repos",
                    repository.owner.as_str(),
                    repository.name.as_str(),
                    "contents",
                ];
                segments.extend(path.split('/'));
                api_address(&self.hosts.api, &segments, Some(("ref", commit)))?
            }
        };
        let accept = match read {
            Read::File { .. } => "application/vnd.github.raw",
            Read::Api(..) => accept,
        };
        self.get(url, accept, limit, access)
            .await
            .map_err(|failure| match failure {
                Failure::NotFound => SkillError(NOT_FOUND_SIGNED_IN.into()),
                Failure::Other(error) => error,
            })
    }

    async fn unsigned(
        &self,
        repository: &GitHubRepository,
        read: &Read<'_>,
        accept: &str,
        limit: usize,
    ) -> Result<Vec<u8>, Failure> {
        let url = match read {
            Read::Api(segments, query) => api_address(&self.hosts.api, segments, *query)?,
            Read::File { commit, path } => {
                let mut segments =
                    vec![repository.owner.as_str(), repository.name.as_str(), commit];
                segments.extend(path.split('/'));
                address(&self.hosts.raw, &segments)?
            }
        };
        self.get(url, accept, limit, None).await
    }

    /// The newest commit on the repository's default branch.
    pub(super) async fn head(&self, repository: &GitHubRepository) -> Result<Head, SkillError> {
        let base = ["repos", repository.owner.as_str(), repository.name.as_str()];
        let info: RepositoryInfo = serde_json::from_slice(
            &self
                .read(
                    repository,
                    Read::Api(&base, None),
                    "application/vnd.github+json",
                    MAX_METADATA_BYTES,
                )
                .await?,
        )
        .map_err(|_| SkillError("GitHub returned unexpected repository details.".into()))?;
        let mut commit_path = base.to_vec();
        commit_path.push("commits");
        commit_path.extend(info.default_branch.split('/'));
        let commit = self
            .read(
                repository,
                Read::Api(&commit_path, None),
                "application/vnd.github.sha",
                MAX_METADATA_BYTES,
            )
            .await?;
        let commit = String::from_utf8(commit)
            .ok()
            .map(|text| text.trim().to_owned())
            .filter(|text| valid_commit(text))
            .ok_or_else(|| SkillError("GitHub returned an unexpected commit identifier.".into()))?;
        Ok(Head {
            commit,
            description: info.description,
        })
    }

    /// Reads the skill files and MCP manifests at `head` and builds the package.
    pub(super) async fn snapshot(
        &self,
        repository: &GitHubRepository,
        head: Head,
        store: &dyn PluginStore,
    ) -> Result<Snapshot, SkillError> {
        let plan = plan_repository(
            &self
                .read(
                    repository,
                    Read::Api(
                        &[
                            "repos",
                            &repository.owner,
                            &repository.name,
                            "git",
                            "trees",
                            &head.commit,
                        ],
                        Some(("recursive", "1")),
                    ),
                    "application/vnd.github+json",
                    MAX_TREE_BYTES,
                )
                .await?,
        )?;
        let commit = head.commit.as_str();
        // Every file goes through one queue so a repository of many small skills is
        // not read one skill at a time. Instructions and manifests are required:
        // the first that fails stops the add. Skill files are optional extras, so a
        // failed or non-text one becomes `None` and is counted as left out.
        let mut jobs: Vec<
            futures::future::BoxFuture<'_, Result<(usize, FetchedFile), SkillError>>,
        > = Vec::new();
        for (index, skill) in plan.skills.iter().enumerate() {
            let path = skill.path.clone();
            let order = jobs.len();
            jobs.push(Box::pin(async move {
                let bytes = self
                    .file(repository, commit, &path, MAX_GITHUB_FILE_BYTES)
                    .await?;
                Ok((order, FetchedFile::Instructions(index, bytes)))
            }));
            for (path, relative) in &skill.resources {
                let (path, relative) = (path.clone(), relative.clone());
                let order = jobs.len();
                jobs.push(Box::pin(async move {
                    let text = self
                        .file(repository, commit, &path, MAX_GITHUB_RESOURCE_BYTES)
                        .await
                        .ok()
                        .and_then(|bytes| String::from_utf8(bytes).ok());
                    Ok((order, FetchedFile::Resource(index, relative, text)))
                }));
            }
        }
        for path in &plan.manifests {
            let path = path.clone();
            let order = jobs.len();
            jobs.push(Box::pin(async move {
                let bytes = self
                    .file(repository, commit, &path, MAX_GITHUB_FILE_BYTES)
                    .await?;
                Ok((order, FetchedFile::Manifest(path, bytes)))
            }));
        }
        if let Some(path) = plan.module.clone() {
            let order = jobs.len();
            jobs.push(Box::pin(async move {
                let bytes = self
                    .file(repository, commit, &path, MAX_MODULE_BYTES)
                    .await?;
                Ok((order, FetchedFile::Module(bytes)))
            }));
        }
        // Unordered, so one slow file does not hold the other slots while downloads
        // queued after it have already finished.
        let mut fetched: Vec<(usize, FetchedFile)> = futures::stream::iter(jobs)
            .buffer_unordered(PARALLEL_DOWNLOADS)
            .try_collect()
            .await?;

        // Back in queue order: each skill's instructions come before its files, and the
        // result does not depend on which download finished first.
        fetched.sort_unstable_by_key(|(order, _)| *order);
        let workspace = fetched
            .iter()
            .find_map(|(_, file)| match file {
                FetchedFile::Manifest(path, bytes) if path == WORKSPACE_MANIFEST_PATH => {
                    Some(bytes.as_slice())
                }
                _ => None,
            })
            .map(WorkspaceManifest::parse)
            .transpose()?;
        if let Some(manifest) = workspace {
            manifest.check_files(&plan.workspace_files)?;
            let assets: Vec<_> =
                futures::stream::iter(manifest.assets.into_keys().map(|path| async move {
                    let bytes = self
                        .file(repository, commit, &path, MAX_WORKSPACE_ASSET_BYTES)
                        .await?;
                    let text = String::from_utf8(bytes).map_err(|_| {
                        SkillError("A workspace file is not readable UTF-8 text.".into())
                    })?;
                    Ok::<_, SkillError>(FetchedFile::WorkspaceAsset(path, text))
                }))
                .buffer_unordered(PARALLEL_DOWNLOADS)
                .try_collect()
                .await?;
            for asset in assets {
                fetched.push((fetched.len(), asset));
            }
        }
        let snapshot = RepositorySnapshot::assemble(
            repository.clone(),
            head.commit,
            head.description,
            plan,
            fetched.into_iter().map(|(_, fetched)| fetched),
            |folder, text| store.read_skill_file(folder, text),
        );
        let left_out = snapshot.left_out.clone();
        snapshot.package().map(|(entry, bytes, pin)| Snapshot {
            entry,
            bytes,
            pin,
            left_out,
        })
    }

    async fn file(
        &self,
        repository: &GitHubRepository,
        commit: &str,
        path: &str,
        limit: usize,
    ) -> Result<Vec<u8>, SkillError> {
        self.read(repository, Read::File { commit, path }, "text/plain", limit)
            .await
            .map_err(|error| SkillError(format!("{path}: {error}")))
    }

    async fn get(
        &self,
        url: reqwest::Url,
        accept: &str,
        limit: usize,
        access: Option<&GitHubKey>,
    ) -> Result<Vec<u8>, Failure> {
        let mut request = self
            .client
            .get(url)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(access) = access {
            request = request.bearer_auth(access.as_str());
        }
        let response = request.send().await.map_err(|_| {
            SkillError("GitHub could not be reached. Check your internet connection.".into())
        })?;
        let status = response.status().as_u16();
        match status {
            200..=299 => Ok(super::read_limited(response, limit).await?),
            301 | 302 | 307 | 308 => Err(SkillError(
                "This repository has moved or been renamed. Paste its new address.".into(),
            )
            .into()),
            404 => Err(Failure::NotFound),
            401 if access.is_some() => Err(SkillError(
                "GitHub no longer accepts Sovra's connection. Connect GitHub again on Connections, then try again."
                    .into(),
            )
            .into()),
            403 | 429 => Err(SkillError(
                "GitHub is limiting how often this computer can ask. Wait an hour and try again."
                    .into(),
            )
            .into()),
            _ => Err(SkillError(format!("GitHub returned HTTP {status}. Try again later.")).into()),
        }
    }
}

const NOT_FOUND_SIGNED_OUT: &str = "Sovra couldn't find that repository on GitHub. Check the address. If it is private, connect GitHub on Connections first, then try again.";
const NOT_FOUND_PUBLIC: &str =
    "Sovra couldn't find that on GitHub. Check the address and try again.";
const NOT_FOUND_SIGNED_IN: &str = "Sovra couldn't find that repository on GitHub, and your GitHub account can't see it either. Check the address, or ask its owner to give you access.";

/// [`address`] with an optional query pair.
fn api_address(
    base: &str,
    segments: &[&str],
    query: Option<(&str, &str)>,
) -> Result<reqwest::Url, SkillError> {
    let mut url = address(base, segments)?;
    if let Some((name, value)) = query {
        url.query_pairs_mut().append_pair(name, value);
    }
    Ok(url)
}

/// Joins path segments onto a host, percent-encoding each one.
fn address(base: &str, segments: &[&str]) -> Result<reqwest::Url, SkillError> {
    let mut url = reqwest::Url::parse(base)
        .map_err(|_| SkillError("The GitHub address is not configured correctly.".into()))?;
    url.path_segments_mut()
        .map_err(|()| SkillError("The GitHub address is not configured correctly.".into()))?
        .pop_if_empty()
        .extend(segments);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn addresses_encode_each_segment_and_keep_the_base_path() {
        let url = address(
            "https://raw.example/base/",
            &["owner", "repo", "abc", "my skills", "SKILL.md"],
        )
        .unwrap();
        assert_eq!(
            url.as_str(),
            "https://raw.example/base/owner/repo/abc/my%20skills/SKILL.md"
        );
    }
}
