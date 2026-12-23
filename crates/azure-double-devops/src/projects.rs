//! Project metadata and completed operations, committed together without a lock.

use std::collections::BTreeMap;

use azure_double_ambient::Randomness;
use azure_double_provider::http::StatusCode;
use azure_double_provider::{Call, Response};
use azure_double_state::{Precondition, Store};
use serde_json::{Value, json};

use crate::protocol::{error, json_response, organization_url, query, unsupported};

const KEY: &str = "projects";

#[derive(Debug)]
pub(crate) struct Projects {
    store: Store<Database>,
}

#[derive(Clone, Debug)]
struct Database {
    randomness: Randomness,
    organizations: BTreeMap<String, Organization>,
}

#[derive(Clone, Debug, Default)]
struct Organization {
    projects: BTreeMap<String, Value>,
    operations: BTreeMap<String, Value>,
}

impl Projects {
    /// Resolve a REST name once so Git, reviews and generated URLs use the same stored ID.
    pub(crate) fn named_project_params(
        &self,
        call: &Call<'_>,
    ) -> Option<Vec<(&'static str, String)>> {
        let index = call
            .params
            .iter()
            .position(|(key, _)| *key == "projectId")?;
        let segment = &call.params[index].1;
        let current = self.store.get(KEY)?;
        let org = current
            .value
            .organizations
            .get(call.param("organization")?)?;
        if org.projects.contains_key(segment) {
            return None;
        }
        let mut params = call.params.to_vec();
        params[index].1 = org.id_by_name(segment)?;
        Some(params)
    }

    pub(crate) fn id_by_name(&self, organization: &str, segment: &str) -> Option<String> {
        let current = self.store.get(KEY)?;
        current
            .value
            .organizations
            .get(organization)?
            .id_by_name(segment)
    }

    pub(crate) fn metadata(&self, organization: &str, id: &str) -> Option<Value> {
        self.store
            .get(KEY)?
            .value
            .organizations
            .get(organization)?
            .projects
            .get(id)
            .cloned()
    }

    pub(crate) fn new(randomness: Randomness) -> Self {
        let store = Store::new();
        let _ = store.put(
            KEY,
            Database {
                randomness,
                organizations: BTreeMap::new(),
            },
            Precondition::Absent,
        );
        Self { store }
    }

    pub(crate) fn create(&self, call: &Call<'_>) -> Response {
        let input: Value = match serde_json::from_slice(call.request.body()) {
            Ok(input) => input,
            Err(_) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    "InvalidJson",
                    "The project body must be JSON.",
                );
            }
        };
        if let Err(response) = check_input(&input) {
            return response;
        }
        let organization = call
            .param("organization")
            .expect("the route captures organization");
        let base = organization_url(call);
        loop {
            let current = self.store.get(KEY).expect("the database is initialized");
            let mut next = (*current.value).clone();
            if next.organizations.get(organization).is_some_and(|org| {
                org.projects
                    .values()
                    .any(|project| project["name"] == input["name"])
            }) {
                return unsupported(
                    "Duplicate project names are outside this experimental scenario.",
                );
            }
            let project_id = next.randomness.next_guid().to_string();
            let operation_id = next.randomness.next_guid().to_string();
            let project_url = format!("{base}_apis/projects/{project_id}");
            let operation_url = format!("{base}_apis/operations/{operation_id}");
            let mut project = input.clone();
            project["id"] = Value::from(project_id.clone());
            project["state"] = Value::from("wellFormed");
            project["visibility"] = Value::from("private");
            project["url"] = Value::from(project_url.clone());
            let operation = json!({
                "id": operation_id,
                "status": "succeeded",
                "url": operation_url,
                "resultUrl": { "resultUrl": project_url },
            });
            let org = next
                .organizations
                .entry(organization.to_owned())
                .or_default();
            org.projects.insert(project_id, project);
            org.operations.insert(operation_id.clone(), operation);
            if self
                .store
                .put(KEY, next, Precondition::Matches(current.version))
                .is_ok()
            {
                return json_response(
                    StatusCode::ACCEPTED,
                    &json!({
                        "id": operation_id, "status": "queued", "url": operation_url,
                    }),
                );
            }
        }
    }

    pub(crate) fn list(&self, call: &Call<'_>) -> Response {
        let current = self.store.get(KEY).expect("the database is initialized");
        let organization = call.param("organization").expect("organization");
        let values: Vec<_> = current
            .value
            .organizations
            .get(organization)
            .into_iter()
            .flat_map(|org| org.projects.values())
            .cloned()
            .map(without_capabilities)
            .collect();
        json_response(
            StatusCode::OK,
            &json!({ "count": values.len(), "value": values }),
        )
    }

    pub(crate) fn get(&self, call: &Call<'_>) -> Response {
        if query(call, "includeHistory").is_some_and(|value| value != "false")
            || query(call, "includeCapabilities")
                .is_some_and(|value| value != "false" && value != "true")
        {
            return unsupported(
                "Project history and non-boolean capability selection are outside this scenario.",
            );
        }
        let Some(mut project) = self.find(call, "projectId", |org| &org.projects) else {
            return error(
                StatusCode::NOT_FOUND,
                "AzureDoubleProjectNotFound",
                "No project with this ID exists in this organization.",
            );
        };
        if query(call, "includeCapabilities") != Some("true") {
            project = without_capabilities(project);
        }
        json_response(StatusCode::OK, &project)
    }

    pub(crate) fn operation(&self, call: &Call<'_>) -> Response {
        if query(call, "pluginId").is_some() {
            return unsupported(
                "Plugin-specific operations are outside this experimental scenario.",
            );
        }
        self.find(call, "operationId", |org| &org.operations)
            .map_or_else(
                || {
                    error(
                        StatusCode::NOT_FOUND,
                        "AzureDoubleOperationNotFound",
                        "No operation with this ID exists in this organization.",
                    )
                },
                |operation| json_response(StatusCode::OK, &operation),
            )
    }

    fn find(
        &self,
        call: &Call<'_>,
        parameter: &str,
        entries: fn(&Organization) -> &BTreeMap<String, Value>,
    ) -> Option<Value> {
        let current = self.store.get(KEY)?;
        let org = current
            .value
            .organizations
            .get(call.param("organization")?)?;
        entries(org).get(call.param(parameter)?).cloned()
    }
}

impl Organization {
    fn id_by_name(&self, segment: &str) -> Option<String> {
        let name = percent_encoding::percent_decode_str(segment)
            .decode_utf8()
            .ok()?;
        self.projects
            .iter()
            .find(|(_, project)| project["name"] == name.as_ref())
            .map(|(id, _)| id.clone())
    }
}

fn without_capabilities(mut project: Value) -> Value {
    project
        .as_object_mut()
        .expect("a stored project is an object")
        .remove("capabilities");
    project
}

fn check_input(input: &Value) -> Result<(), Response> {
    let Some(fields) = input.as_object() else {
        return Err(unsupported(
            "Only a JSON object describing project metadata is supported.",
        ));
    };
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "name" | "description" | "visibility" | "capabilities"
        )
    }) || input["name"].as_str().is_none_or(str::is_empty)
        || input
            .get("description")
            .is_some_and(|value| !value.is_string())
        || input
            .get("visibility")
            .is_some_and(|value| value != "private" && value != 0)
        || input["capabilities"]
            != json!({
                "versioncontrol": { "sourceControlType": "Git" },
                "processTemplate": { "templateTypeId": "6b724908-ef14-45cf-84f8-768b5384da45" },
            })
    {
        return Err(unsupported(
            "Only named private projects with the documented Git/process-template capabilities and an optional description are supported.",
        ));
    }
    Ok(())
}
