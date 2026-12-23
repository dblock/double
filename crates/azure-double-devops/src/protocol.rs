//! The released client's discovery and API-version negotiation.

use azure_double_ambient::ServiceClock;
use azure_double_bearer as bearer;
use azure_double_directory::Directory;
use azure_double_provider::http::header::ACCEPT;
use azure_double_provider::http::{Method, StatusCode};
pub(crate) use azure_double_provider::response::json as json_response;
use azure_double_provider::{Call, Host, Response};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::{Rfc2822, Rfc3339};

pub(crate) const LOCAL_MARKER: &str = "azure-double-local";

pub(crate) fn error(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(status, &json!({ "message": message, "typeKey": code }))
}

/// The organization's OAuth token endpoint refuses a request with HTTP 400 and an OAuth 2.0
/// `error` code, as [RFC 6749 section 5.2](https://www.rfc-editor.org/rfc/rfc6749#section-5.2)
/// describes. It isn't a Microsoft Entra ID sign-in, so it carries no AADSTS numbers.
pub(crate) fn oauth_error(code: &str) -> Response {
    json_response(StatusCode::BAD_REQUEST, &json!({ "error": code }))
}

pub(crate) fn unsupported(message: &str) -> Response {
    error(
        StatusCode::NOT_IMPLEMENTED,
        "AzureDoubleUnsupported",
        message,
    )
}

/// The `404` for a project that neither the API created nor an imported fixture names.
pub(crate) fn project_not_found() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "ProjectNotFound",
        "No project with this ID or name exists in this organization.",
    )
}
pub(crate) fn organization_url(call: &Call<'_>) -> String {
    format!(
        "{}{}/",
        call.origins
            .get(Host::DevOps)
            .expect("the DevOps listener is running"),
        call.param("organization")
            .expect("the route captures the organization")
    )
}

/// The resource areas this provider serves, each at the organization URL. The released Node
/// client discovers them through `_apis/resourceAreas`; the portal's extension host resolves them
/// for the SDK's location service.
pub(crate) fn resource_areas(call: &Call<'_>) -> Vec<Value> {
    let url = organization_url(call);
    [
        ("79134c72-4a58-4b42-976c-04e7115f32bf", "core"),
        ("4e080c62-fa21-4fbc-8fef-2a10a2b38049", "git"),
        ("fb13a388-40dd-4a04-b530-013a739c72ef", "policy"),
        ("5264459e-e5e0-4bd8-b118-0985e68a4ec5", "pipelines"),
        ("965220d5-5bb9-42cf-8d67-9b146df2a5a4", "build"),
    ]
    .iter()
    .map(|(id, name)| json!({ "id": id, "name": name, "locationUrl": url }))
    .collect()
}

pub(crate) fn origin(call: &Call<'_>, host: Host) -> String {
    let uri: azure_double_provider::http::Uri = call
        .origins
        .get(host)
        .expect("the listener is running")
        .parse()
        .expect("origins are validated URLs");
    format!(
        "{}://{}",
        uri.scheme_str().expect("an origin has a scheme"),
        uri.authority().expect("an origin has an authority")
    )
}

pub(crate) fn query<'a>(call: &'a Call<'_>, name: &str) -> Option<&'a str> {
    call.request.uri().query()?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (decoded_name(key) == name).then_some(value)
    })
}

/// The released client percent-encodes query names, so `$skip` arrives as `%24skip`.
fn decoded_name(name: &str) -> std::borrow::Cow<'_, str> {
    percent_encoding::percent_decode_str(name).decode_utf8_lossy()
}

/// Azure DevOps' resource identifier and resource URI, as [Build Azure DevOps integrations with
/// Microsoft Entra OAuth apps](https://learn.microsoft.com/en-us/azure/devops/integrate/get-started/authentication/entra-oauth?view=azure-devops#tips-for-building-and-migrating)
/// gives them. A version 1.0 token names the one its client asked for in `aud`, and a version 2.0
/// token names the identifier.
const AUDIENCES: [&str; 2] = [
    "499b84ac-1321-427f-aa17-267ca6975798",
    "https://app.vssps.visualstudio.com",
];

/// Accepts the fictional marker as a bearer token or as the Basic password, or, when `directory`
/// is there, a Microsoft Entra access token for Azure DevOps from one of its tenants that the
/// instance's authority signed and that is current on `clock`.
pub(crate) fn authorize(
    call: &Call<'_>,
    directory: Option<&Directory>,
    clock: &ServiceClock,
) -> Result<(), Response> {
    let authorization = authorization(call);
    if authorization.strip_prefix("Bearer ") == Some(LOCAL_MARKER)
        || basic_marker(authorization, LOCAL_MARKER)
        || directory.is_some_and(|directory| {
            bearer::verify(
                call,
                directory,
                clock,
                || call.origins.get(Host::Authority).map(str::to_owned),
                &AUDIENCES,
                "Azure DevOps",
            )
            .is_some()
        })
    {
        return Ok(());
    }
    if authorization == "Bearer azure-double-local-read" {
        return if matches!(*call.request.method(), Method::GET | Method::OPTIONS) {
            Ok(())
        } else {
            Err(error(
                StatusCode::FORBIDDEN,
                "ReadOnlyLocalMarker",
                "The fictional read-only extension marker does not allow writes.",
            ))
        };
    }
    let message = if directory.is_some() {
        "Send the fictional marker 'azure-double-local' as a bearer token or as the Basic password, or a current Microsoft Entra access token for Azure DevOps from this instance's authority as a bearer token, never real credentials."
    } else {
        "Send the fictional marker 'azure-double-local' as a bearer token or as the Basic password, never real credentials."
    };
    Err(error(
        StatusCode::UNAUTHORIZED,
        "LocalMarkerRequired",
        message,
    ))
}

pub(crate) fn authorization<'a>(call: &'a Call<'_>) -> &'a str {
    call.request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

/// Whether an `Authorization` header sends the fictional marker with Basic authentication. The
/// published contract's `accessToken` scheme takes any user name with the token as the password.
pub(crate) fn basic_marker(header: &str, marker: &str) -> bool {
    use base64::Engine;
    header
        .strip_prefix("Basic ")
        .and_then(|encoded| {
            base64::engine::general_purpose::STANDARD
                .decode(encoded.trim())
                .ok()
        })
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|pair| {
            pair.split_once(':')
                .is_some_and(|(_, token)| token == marker)
        })
}

pub(crate) fn decoded_query(call: &Call<'_>, name: &str) -> Result<Option<String>, Response> {
    query(call, name)
        .map(|value| {
            percent_encoding::percent_decode_str(&value.replace('+', " "))
                .decode_utf8()
                .map(std::borrow::Cow::into_owned)
                .map_err(|_invalid| {
                    error(
                        StatusCode::BAD_REQUEST,
                        "InvalidQuery",
                        "Query parameters must contain UTF-8.",
                    )
                })
        })
        .transpose()
}

/// The `$skip` and `$top` of a list, which default to no offset and no limit.
pub(crate) fn paging(call: &Call<'_>) -> Result<(usize, usize), Response> {
    let number = |name: &str| -> Result<Option<usize>, Response> {
        decoded_query(call, name)?
            .map(|text| {
                text.parse().map_err(|_invalid| {
                    unsupported(&format!("{name} must be a non-negative integer."))
                })
            })
            .transpose()
    };
    Ok((
        number("$skip")?.unwrap_or(0),
        number("$top")?.unwrap_or(usize::MAX),
    ))
}

/// Refuses a `searchCriteria.includeLinks` other than `false` for a list whose items carry no
/// `_links`.
pub(crate) fn refuse_links(call: &Call<'_>, list: &str) -> Result<(), Response> {
    if decoded_query(call, "searchCriteria.includeLinks")?.is_some_and(|links| links != "false") {
        return Err(unsupported(&format!(
            "{list} carry no _links. Send searchCriteria.includeLinks=false or omit it."
        )));
    }
    Ok(())
}

pub(crate) fn input<T: DeserializeOwned>(call: &Call<'_>) -> Result<T, Response> {
    let value: Value = serde_json::from_slice(call.request.body()).map_err(|_invalid| {
        error(
            StatusCode::BAD_REQUEST,
            "InvalidJson",
            "The request body must be JSON.",
        )
    })?;
    serde_json::from_value(value)
        .map_err(|why| unsupported(&format!("{} request: {why}", call.route)))
}

pub(crate) fn service_time(clock: &ServiceClock) -> Result<(String, i64), Response> {
    let now = OffsetDateTime::from(clock.now());
    let date = now.format(&Rfc3339).map_err(|_invalid| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "InvalidServiceTime",
            "The service clock cannot be formatted as RFC3339.",
        )
    })?;
    Ok((date, now.unix_timestamp()))
}

/// Parses an RFC 3339 date, or the RFC 2822 date the released Node client sends for a `Date`.
pub(crate) fn date(text: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text, &Rfc3339)
        .or_else(|_invalid| OffsetDateTime::parse(text, &Rfc2822))
        .ok()
}

pub(crate) fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}

/// The query parameters a route accepts.
fn allowed_query(route: &str) -> &'static [&'static str] {
    match route {
        "devops.projects.get" => &["api-version", "includeCapabilities", "includeHistory"],
        "devops.operations.get" => &["api-version", "pluginId"],
        "devops.refs.list" => &["api-version", "filter"],
        "devops.pullRequests.list" => &[
            "api-version",
            "searchCriteria",
            "searchCriteria.status",
            "searchCriteria.targetRefName",
            "searchCriteria.sourceRefName",
            "searchCriteria.reviewerId",
            "searchCriteria.includeLinks",
            "searchCriteria.minTime",
            "searchCriteria.maxTime",
            "searchCriteria.queryTimeRangeType",
            "$skip",
            "$top",
        ],
        "devops.pullRequests.byProject" => &[
            "api-version",
            "searchCriteria",
            "searchCriteria.repositoryId",
            "searchCriteria.status",
            "searchCriteria.targetRefName",
            "searchCriteria.sourceRefName",
            "searchCriteria.reviewerId",
            "searchCriteria.includeLinks",
            "searchCriteria.minTime",
            "searchCriteria.maxTime",
            "searchCriteria.queryTimeRangeType",
            "$skip",
            "$top",
        ],
        "devops.pushes.list" => &[
            "api-version",
            "$skip",
            "$top",
            "searchCriteria.fromDate",
            "searchCriteria.includeRefUpdates",
            "searchCriteria.includeLinks",
        ],
        "devops.iterations.list" => &["api-version", "includeCommits"],
        "devops.evaluations.list" => &["api-version", "artifactId", "includeNotApplicable"],
        "devops.policyConfigurations.list" => &["api-version", "scope", "policyType"],
        "devops.pushes.get" => &["api-version", "includeCommits", "includeRefUpdates"],
        "devops.items.get" => &[
            "api-version",
            "path",
            "includeContent",
            "versionDescriptor.version",
            "versionDescriptor.versionType",
        ],
        _ => &["api-version"],
    }
}

pub(crate) fn check_version(call: &Call<'_>) -> Result<(), Response> {
    let allowed = allowed_query(call.route);
    let mut seen = Vec::new();
    for pair in call
        .request
        .uri()
        .query()
        .into_iter()
        .flat_map(|query| query.split('&'))
    {
        let Some((name, _)) = pair.split_once('=') else {
            return Err(unsupported("Query parameters must include a value."));
        };
        let name = decoded_name(name);
        if !allowed.contains(&name.as_ref()) || seen.contains(&name) {
            return Err(unsupported(
                "Unknown or repeated query parameters are outside this experimental scenario.",
            ));
        }

        seen.push(name);
    }
    let header_version = call
        .request
        .headers()
        .get(ACCEPT)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| {
            header
                .split(';')
                .find_map(|part| part.trim().strip_prefix("api-version="))
        });
    let query_version = query(call, "api-version");
    if call.request.method() == Method::OPTIONS
        && query_version.is_none()
        && header_version.is_none()
    {
        return Ok(());
    }
    let versions = versions(call.route);
    let version = query_version.or(header_version);
    if version.is_none_or(|version| !versions.contains(&version))
        || header_version.is_some_and(|sent| Some(sent) != version)
    {
        return Err(unsupported(&format!(
            "This experimental provider accepts only api-version {} on this route.",
            versions.join(" or ")
        )));
    }
    Ok(())
}

/// The API versions a route accepts. The pull request status and update routes also take
/// 7.2-preview.2, the version the published Git 7.2 reference gives for them.
fn versions(route: &str) -> &'static [&'static str] {
    match route {
        "devops.evaluations.list" => &["7.1-preview.1"],
        "devops.statuses.list"
        | "devops.statuses.create"
        | "devops.statuses.update"
        | "devops.pullRequest.update" => &["7.1", "7.2-preview.2"],
        _ => &["7.1"],
    }
}

pub(crate) fn git_locations() -> Response {
    let resources = [
        (
            "225f7195-f9c7-4d14-ab28-a83f7ff77e1f",
            "repositories",
            "{project}/_apis/git/{resource}/{repositoryId}",
            2,
        ),
        (
            "ea98d07b-3c87-4971-8ede-a613694ffb55",
            "pushes",
            "{project}/_apis/git/repositories/{repositoryId}/{resource}/{pushId}",
            3,
        ),
        (
            "c2570c3b-5b3f-41b8-98bf-5407bfde8d58",
            "commits",
            "{project}/_apis/git/repositories/{repositoryId}/{resource}/{commitId}",
            2,
        ),
        (
            "2d874a60-a811-4f62-9c9f-963a6ea0a55b",
            "refs",
            "{project}/_apis/git/repositories/{repositoryId}/{resource}",
            2,
        ),
        (
            "fb93c0db-47ed-4a31-8c20-47552878fb44",
            "items",
            "{project}/_apis/git/repositories/{repositoryId}/{resource}",
            1,
        ),
        (
            "9946fd70-0d40-406e-b686-b4744cbbcc37",
            "pullRequests",
            "{project}/_apis/git/repositories/{repositoryId}/{resource}/{pullRequestId}",
            2,
        ),
        (
            "01a46dea-7d46-4d40-bc84-319e7c260d99",
            "pullRequests",
            "{project}/_apis/git/{resource}/{pullRequestId}",
            2,
        ),
        (
            "a5d28130-9cd2-40fa-9f08-902e7daa9efb",
            "pullRequests",
            "{project}/_apis/git/{resource}",
            2,
        ),
        (
            "b5f6bb4f-8d1e-4d79-8d11-4c9172c99c35",
            "statuses",
            "{project}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/{resource}/{statusId}",
            1,
        ),
        (
            "f22387e3-984e-4c52-9c6d-fbb8f14c812d",
            "labels",
            "{project}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/{resource}/{labelIdOrName}",
            1,
        ),
        (
            "d43911ee-6958-46b0-a42b-8445b8a0d004",
            "iterations",
            "{project}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/{resource}/{iterationId}",
            2,
        ),
        (
            "4b6702c7-aa35-4b89-9c96-b9abf6d3e540",
            "reviewers",
            "{project}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/{resource}/{reviewerId}",
            1,
        ),
        (
            "ab6e2e5d-a0b7-4153-b64a-a4efe0d49449",
            "threads",
            "{project}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/{resource}/{threadId}",
            1,
        ),
        (
            "965a3ec7-5ed8-455a-bdcb-835a5ea7fe7b",
            "comments",
            "{project}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/threads/{threadId}/{resource}/{commentId}",
            1,
        ),
    ];
    area_locations("git", &resources)
}

/// One area's locations, each released at 7.1, so the client negotiates the version Learn gives.
/// Each entry is the location ID, resource name, route template and resource version.
pub(crate) fn area_locations(area: &str, resources: &[(&str, &str, &str, u32)]) -> Response {
    let values: Vec<_> = resources.iter().map(|(id, name, template, version)| json!({
        "id": id, "area": area, "resourceName": name, "routeTemplate": template,
        "resourceVersion": version, "minVersion": "7.1", "maxVersion": "7.1", "releasedVersion": "7.1",
    })).collect();
    json_response(
        StatusCode::OK,
        &json!({ "count": values.len(), "value": values }),
    )
}

/// The policy area's served locations. The evaluations location's released version stays below
/// its maximum, so the client, which asks for 7.2-preview.1, negotiates 7.1-preview.1, the version
/// the Learn reference gives Evaluations - List. The configurations location is released at 7.1,
/// the version the Learn reference gives each Configurations operation.
pub(crate) fn policy_locations() -> Response {
    let location = |id: &str, resource: &str, template: &str, released: &str| {
        json!({
            "id": id, "area": "policy", "resourceName": resource, "routeTemplate": template,
            "resourceVersion": 1, "minVersion": "7.1", "maxVersion": "7.1", "releasedVersion": released,
        })
    };
    json_response(
        StatusCode::OK,
        &json!({
            "count": 2,
            "value": [
                location("c23ddff5-229c-4d04-a80b-0fdce9f360c8", "evaluations", "{project}/_apis/policy/{resource}", "0.0"),
                location(
                    "dad91cbe-d183-45f8-9c6e-9c1164472121", "configurations",
                    "{project}/_apis/policy/{resource}/{configurationId}", "7.1",
                ),
            ],
        }),
    )
}

pub(crate) fn locations(core: bool) -> Response {
    let (id, area, resource, template, resource_version) = if core {
        (
            "603fe2ac-9723-48b9-88ad-09305aa6c6e1",
            "core",
            "projects",
            "_apis/{resource}/{projectId}",
            4,
        )
    } else {
        (
            "e81700f7-3be2-46de-8624-2eb35882fcaa",
            "Location",
            "resourceAreas",
            "_apis/{resource}",
            1,
        )
    };
    json_response(
        StatusCode::OK,
        &json!({
            "count": 1,
            "value": [{
                "id": id, "area": area, "resourceName": resource, "routeTemplate": template,
                "resourceVersion": resource_version, "minVersion": "7.1",
                "maxVersion": "7.1", "releasedVersion": "7.1",
            }],
        }),
    )
}
