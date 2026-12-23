//! Smart HTTP over the Git REST repository snapshots: Git wire v2 upload-pack for clone and fetch,
//! and receive-pack for push.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::Read;

use azure_double_ambient::ServiceClock;
use azure_double_directory::Directory;
use azure_double_provider::http::{HeaderValue, Method, StatusCode, header};
use azure_double_provider::{BODY_LIMIT, Call, Host, Response};
use flate2::read::GzDecoder;

use crate::commits::{invalid, object_id};
use crate::git::{Git, Repository, reach};
use crate::projects::Projects;
use crate::protocol::{authorize, error, unsupported};
use crate::scenarios::Scenarios;

mod pack;
mod receive;
mod unpack;

pub(crate) const DISCOVERY: &str = "devops.git.discovery";
pub(crate) const UPLOAD: &str = "devops.git.uploadPack";
pub(crate) const RECEIVE: &str = "devops.git.receivePack";

const ADVERTISEMENT: &str = "application/x-git-upload-pack-advertisement";
const REQUEST: &str = "application/x-git-upload-pack-request";
const RESULT: &str = "application/x-git-upload-pack-result";
const MAX_PACKET: usize = 65_520;

/// The smart HTTP routes under a repository's clone URL.
pub(crate) const ROUTES: [(&str, Method, &str); 3] = [
    (
        DISCOVERY,
        Method::GET,
        "/{organization}/{projectName}/_git/{repositoryName}/info/refs",
    ),
    (
        UPLOAD,
        Method::POST,
        "/{organization}/{projectName}/_git/{repositoryName}/git-upload-pack",
    ),
    (
        RECEIVE,
        Method::POST,
        "/{organization}/{projectName}/_git/{repositoryName}/git-receive-pack",
    ),
];

pub(crate) fn handle(
    git: &Git,
    projects: &Projects,
    scenarios: &Scenarios,
    (directory, clock): (Option<&Directory>, &ServiceClock),
    call: &Call<'_>,
) -> Response {
    if !call
        .origins
        .get(Host::DevOps)
        .is_some_and(|origin| origin.starts_with("https://"))
    {
        return unsupported("Smart Git uses the Azure DevOps HTTPS listener.");
    }
    if let Err(mut response) = authorize(call, directory, clock) {
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"Azure Double\""),
        );
        return response;
    }

    let organization = call.param("organization").expect("organization");
    let project = projects.id_by_name(
        organization,
        call.param("projectName").expect("project name"),
    );
    let Some((key, repository)) = project
        .clone()
        .zip(
            percent_encoding::percent_decode_str(
                call.param("repositoryName").expect("repository name"),
            )
            .decode_utf8()
            .ok(),
        )
        .and_then(|(id, name)| git.by_name(organization, &id, &name))
    else {
        return text(StatusCode::NOT_FOUND, "Repository not found.\n");
    };

    let query = call.request.uri().query();
    if call.route == DISCOVERY && query == Some("service=git-receive-pack") {
        return receive::advertise(&repository);
    }
    if call.route == RECEIVE {
        let scope = [
            Some(organization),
            project.as_deref(),
            repository.metadata["id"].as_str(),
        ];
        let in_review = || scenarios.active_branches_in(scope, None);
        let response = receive::receive(git, (&key, &repository), &in_review, call);
        scenarios.follow(git, scope);
        return response;
    }
    if !call
        .request
        .headers()
        .get("git-protocol")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(':').any(|item| item == "version=2"))
    {
        return unsupported("Smart Git reads require Git wire protocol version 2.");
    }
    if call.route == DISCOVERY {
        if query != Some("service=git-upload-pack") {
            return unsupported("Smart Git discovery serves only git-upload-pack.");
        }
        let mut body = Vec::new();
        for line in [
            "version 2\n",
            "ls-refs\n",
            "fetch\n",
            "object-format=sha1\n",
        ] {
            packet(&mut body, line.as_bytes());
        }
        body.extend_from_slice(b"0000");
        return wire(ADVERTISEMENT, body);
    }
    if query.is_some()
        || call
            .request
            .headers()
            .get(header::CONTENT_TYPE)
            .is_none_or(|value| value != REQUEST)
    {
        return invalid("Send a Git upload-pack request without query parameters.");
    }
    let body = match decoded(
        call.request.headers().get(header::CONTENT_ENCODING),
        call.request.body(),
    ) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some((command, arguments)) = request(&body) else {
        return invalid("The Git upload-pack request has invalid packet framing or capabilities.");
    };
    match command {
        "ls-refs" => refs(&repository, &arguments),
        "fetch" => fetch(&repository, &arguments),
        _ => unsupported("Git upload-pack supports only ls-refs and fetch."),
    }
}

/// Git compresses a request body larger than 1024 bytes with gzip.
fn decoded<'a>(encoding: Option<&HeaderValue>, body: &'a [u8]) -> Result<Cow<'a, [u8]>, Response> {
    match encoding.map(HeaderValue::as_bytes) {
        None | Some(b"identity") => Ok(Cow::Borrowed(body)),
        Some(b"gzip" | b"x-gzip") => {
            let mut out = Vec::new();
            let limit = u64::try_from(BODY_LIMIT).expect("the body limit fits in u64") + 1;
            if GzDecoder::new(body)
                .take(limit)
                .read_to_end(&mut out)
                .is_err()
            {
                return Err(invalid("The Git request is not valid gzip."));
            }
            if out.len() > BODY_LIMIT {
                return Err(error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "RequestTooLarge",
                    "The decompressed Git request exceeds the body limit.",
                ));
            }
            Ok(Cow::Owned(out))
        }
        Some(_) => Err(error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "UnsupportedContentEncoding",
            "Git requests accept only gzip content encoding.",
        )),
    }
}

fn text(status: StatusCode, body: &'static str) -> Response {
    azure_double_provider::http::Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(body.into())
        .expect("static Git response headers")
}

fn wire(content_type: &'static str, body: Vec<u8>) -> Response {
    azure_double_provider::http::Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-cache")
        .body(body.into())
        .expect("static Git response headers")
}

fn packet(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(format!("{:04x}", data.len() + 4).as_bytes());
    out.extend_from_slice(data);
}

enum Packet<'a> {
    Line(&'a str),
    Delimiter,
    Flush,
}

fn read_packet<'a>(input: &mut &'a [u8]) -> Option<Packet<'a>> {
    let (length, rest) = input.split_at_checked(4)?;
    if !length.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let size = usize::from_str_radix(std::str::from_utf8(length).ok()?, 16).ok()?;
    *input = rest;
    match size {
        0 => Some(Packet::Flush),
        1 => Some(Packet::Delimiter),
        4..=MAX_PACKET => {
            let (line, rest) = input.split_at_checked(size - 4)?;
            *input = rest;
            let line = std::str::from_utf8(line).ok()?;
            Some(Packet::Line(line.strip_suffix('\n').unwrap_or(line)))
        }
        _ => None,
    }
}

fn request(mut input: &[u8]) -> Option<(&str, Vec<&str>)> {
    let Packet::Line(first) = read_packet(&mut input)? else {
        return None;
    };
    let command = first.strip_prefix("command=")?;
    loop {
        match read_packet(&mut input)? {
            Packet::Delimiter => break,
            Packet::Line("object-format=sha1") => {}
            _ => return None,
        }
    }
    let mut arguments = Vec::new();
    loop {
        match read_packet(&mut input)? {
            Packet::Line(line) => arguments.push(line),
            Packet::Flush if input.is_empty() => return Some((command, arguments)),
            _ => return None,
        }
    }
}

fn refs(repository: &Repository, arguments: &[&str]) -> Response {
    let mut symrefs = false;
    let mut prefixes = Vec::new();
    for argument in arguments {
        match *argument {
            "symrefs" => symrefs = true,
            "peel" => {}
            arg if arg.starts_with("ref-prefix ") => prefixes.push(&arg["ref-prefix ".len()..]),
            _ => return unsupported("The Git ls-refs argument is not supported."),
        }
    }
    let requested =
        |name: &str| prefixes.is_empty() || prefixes.iter().any(|prefix| name.starts_with(prefix));
    let mut body = Vec::new();
    if let Some(branch) = repository.metadata["defaultBranch"].as_str()
        && let Some(id) = repository.refs.get(branch)
        && requested("HEAD")
    {
        let attribute = if symrefs {
            format!(" symref-target:{branch}")
        } else {
            String::new()
        };
        let line = format!("{id} HEAD{attribute}\n");
        if line.len() + 4 > MAX_PACKET {
            return invalid("The default branch name exceeds Git's packet size.");
        }
        packet(&mut body, line.as_bytes());
    }
    for (name, id) in repository.refs.iter().filter(|(name, _)| requested(name)) {
        let line = format!("{id} {name}\n");
        if line.len() + 4 > MAX_PACKET {
            return invalid("A branch name exceeds Git's packet size.");
        }
        packet(&mut body, line.as_bytes());
    }
    body.extend_from_slice(b"0000");
    wire(RESULT, body)
}

fn fetch(repository: &Repository, arguments: &[&str]) -> Response {
    let mut wants = BTreeSet::new();
    let mut haves = BTreeSet::new();
    let mut done = false;
    for argument in arguments {
        match *argument {
            "done" => done = true,
            "thin-pack" | "no-progress" | "include-tag" | "ofs-delta" => {}
            arg => {
                let Some((kind, id)) = arg.split_once(' ') else {
                    return unsupported("The Git fetch argument is not supported.");
                };
                match kind {
                    "want" if object_id(id) => {
                        wants.insert(id);
                    }
                    "have" if object_id(id) => {
                        haves.insert(id);
                    }
                    _ => {
                        return unsupported(
                            "Git fetch supports only full object IDs for want and have.",
                        );
                    }
                }
            }
        }
    }
    let reachable = reach(
        repository,
        repository.refs.values().map(String::as_str),
        &BTreeSet::new(),
    );
    if wants.is_empty() || !wants.is_subset(&reachable) {
        return invalid("Git fetch needs a commit reachable from a branch for each want.");
    }

    let mut body = Vec::new();
    if done {
        let known: BTreeSet<&str> = haves
            .into_iter()
            .filter(|id| repository.commits.contains_key(*id))
            .collect();
        let parents = known.iter().flat_map(|id| {
            repository.commits[*id].metadata["parents"]
                .as_array()
                .expect("a commit has parents")
                .iter()
                .map(|parent| parent.as_str().expect("a parent is an ID"))
        });
        let ancestors = reach(repository, parents, &BTreeSet::new());
        let common: BTreeSet<&str> = known.union(&ancestors).copied().collect();
        let selected = reach(repository, wants, &common);
        // The client has every object reachable from a have, so the snapshots of the haves that
        // no other have reaches name the trees and blobs to leave out.
        let boundary = known
            .iter()
            .filter(|id| !ancestors.contains(**id))
            .map(|id| &repository.commits[*id]);
        let Ok(pack) = pack::build(selected.iter().map(|id| &repository.commits[*id]), boundary)
        else {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "GitPackFailed",
                "Could not encode the Git pack.",
            );
        };
        packet(&mut body, b"packfile\n");
        for block in pack.chunks(MAX_PACKET - 5) {
            let mut line = Vec::with_capacity(block.len() + 1);
            line.push(1);
            line.extend_from_slice(block);
            packet(&mut body, &line);
        }
    } else {
        packet(&mut body, b"acknowledgments\n");
        let mut common = haves.intersection(&reachable).peekable();
        if common.peek().is_none() {
            packet(&mut body, b"NAK\n");
        }
        for id in common {
            packet(&mut body, format!("ACK {id}\n").as_bytes());
        }
    }
    body.extend_from_slice(b"0000");
    wire(RESULT, body)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use azure_double_provider::BODY_LIMIT;
    use azure_double_provider::http::{HeaderValue, StatusCode};
    use flate2::{Compression, write::GzEncoder};

    use super::{decoded, packet, request};

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(data).expect("compress in memory");
        encoder.finish().expect("compress in memory")
    }

    #[test]
    fn upload_request_accepts_gzip_within_the_body_limit() {
        let mut body = Vec::new();
        packet(&mut body, b"command=fetch\n");
        body.extend_from_slice(b"0001");
        for _ in 0..40 {
            packet(
                &mut body,
                b"have 0123456789abcdef0123456789abcdef01234567\n",
            );
        }
        body.extend_from_slice(b"0000");
        assert!(body.len() > 1024);
        let gzip_header = HeaderValue::from_static("gzip");
        let compressed = gzip(&body);
        let decoded_body = decoded(Some(&gzip_header), &compressed).expect("decode gzip");
        let (command, arguments) = request(&decoded_body).expect("parse decoded request");
        assert_eq!((command, arguments.len()), ("fetch", 40));

        let status = |encoding: &'static str, data: &[u8]| {
            decoded(Some(&HeaderValue::from_static(encoding)), data)
                .expect_err("rejected body")
                .status()
        };
        assert_eq!(status("gzip", &body), StatusCode::BAD_REQUEST);
        assert_eq!(status("br", &body), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_eq!(
            status("gzip", &gzip(&vec![0; BODY_LIMIT + 1])),
            StatusCode::PAYLOAD_TOO_LARGE
        );
    }

    #[test]
    fn upload_request_requires_complete_packet_framing() {
        let mut body = Vec::new();
        packet(&mut body, b"command=ls-refs\n");
        packet(&mut body, b"object-format=sha1");
        body.extend_from_slice(b"0001");
        packet(&mut body, b"ref-prefix refs/heads/\n");
        body.extend_from_slice(b"0000");
        assert_eq!(
            request(&body),
            Some(("ls-refs", vec!["ref-prefix refs/heads/"]))
        );
        assert!(request(&body[..body.len() - 1]).is_none());
        body.extend_from_slice(b"0000");
        assert!(request(&body).is_none());
    }
}
