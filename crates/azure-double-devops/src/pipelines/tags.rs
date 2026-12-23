//! The tags on a run's build. A run's ID is its build's ID.

use std::borrow::Cow;
use std::collections::BTreeSet;

use azure_double_provider::http::{Method, StatusCode};
use azure_double_provider::{Call, Host, Response, Route};
use serde_json::json;

use super::{Pipelines, number};
use crate::protocol::{area_locations, error, json_response};

pub(super) fn routes() -> impl Iterator<Item = Route> {
    [
        (
            "devops.pipelines.buildLocations",
            Method::OPTIONS,
            "/{organization}/_apis/build",
        ),
        (
            "devops.pipelines.tags.list",
            Method::GET,
            "/{organization}/{projectId}/_apis/build/builds/{buildId}/tags",
        ),
        (
            "devops.pipelines.tags.add",
            Method::PUT,
            "/{organization}/{projectId}/_apis/build/builds/{buildId}/tags/{tag}",
        ),
    ]
    .into_iter()
    .map(|(id, method, path)| Route {
        id,
        method,
        path,
        operation: None,
        host: Host::DevOps,
    })
}

/// The location of Tags - Add Build Tag and Tags - Get Build Tags.
pub(super) fn locations() -> Response {
    area_locations(
        "build",
        &[(
            "6e6114b2-8161-44c8-8f6c-c5505782427f",
            "tags",
            "{project}/_apis/build/builds/{buildId}/{resource}/{tag}",
            3,
        )],
    )
}

impl Pipelines {
    /// Answers Tags - Get Build Tags.
    pub(super) fn list_tags(&self, call: &Call<'_>, organization: &str) -> Response {
        let project = call.param("projectId").expect("the route captures it");
        let build = number(call, "buildId");
        self.read(organization, |org| {
            build
                .and_then(|build| org.runs.get(&build))
                .filter(|run| run.project == project)
                .map_or_else(build_missing, |run| tags_json(&run.tags))
        })
    }

    /// Answers Tags - Add Build Tag.
    pub(super) fn add_tag(&self, call: &Call<'_>, organization: &str) -> Response {
        let project = call.param("projectId").expect("the route captures it");
        let Some(build) = number(call, "buildId") else {
            return build_missing();
        };
        let tag = call.param("tag").expect("the route captures it");
        let tag = match percent_encoding::percent_decode_str(tag).decode_utf8() {
            Ok(tag) if !tag.trim().is_empty() => Cow::into_owned(tag),
            _ => {
                return error(
                    StatusCode::BAD_REQUEST,
                    "InvalidRequest",
                    "A tag must be UTF-8 and contain more than white space.",
                );
            }
        };
        self.store
            .try_update(|db| {
                let run = db
                    .organizations
                    .get_mut(organization)
                    .and_then(|org| org.runs.get_mut(&build))
                    .filter(|run| run.project == project)
                    .ok_or(())?;
                run.tags.insert(tag.clone());
                Ok(run.tags.clone())
            })
            .map_or_else(|()| build_missing(), |tags| tags_json(&tags))
    }
}

fn tags_json(tags: &BTreeSet<String>) -> Response {
    json_response(
        StatusCode::OK,
        &json!({ "count": tags.len(), "value": tags }),
    )
}

fn build_missing() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "BuildNotFoundException",
        "No build with this ID exists in this project.",
    )
}
