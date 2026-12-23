//! What the worker reports while it runs a job: timeline records, the live console feed, logs,
//! and the completion event. A completed job accepts no more reports.

use std::sync::Arc;

use azure_double_provider::http::{Method, StatusCode};
use azure_double_provider::{Bytes, Call, Response};
use serde_json::{Value, json};

use super::{Agents, Job, bad_request};
use crate::protocol::{error, input, json_response, organization_url, unsupported};

/// The routes the worker calls.
pub(super) const ROUTES: [(&str, Method, &str); 5] = [
    (
        "devops.agent.records.update",
        Method::PATCH,
        "/{organization}/{scopeIdentifier}/_apis/distributedtask/hubs/{hubName}/plans/{planId}/timelines/{timelineId}/records",
    ),
    (
        "devops.agent.feed",
        Method::POST,
        "/{organization}/{scopeIdentifier}/_apis/distributedtask/hubs/{hubName}/plans/{planId}/timelines/{timelineId}/records/{recordId}/feed",
    ),
    (
        "devops.agent.logs.create",
        Method::POST,
        "/{organization}/{scopeIdentifier}/_apis/distributedtask/hubs/{hubName}/plans/{planId}/logs",
    ),
    (
        "devops.agent.logs.append",
        Method::POST,
        "/{organization}/{scopeIdentifier}/_apis/distributedtask/hubs/{hubName}/plans/{planId}/logs/{logId}",
    ),
    (
        "devops.agent.events",
        Method::POST,
        "/{organization}/{scopeIdentifier}/_apis/distributedtask/hubs/{hubName}/plans/{planId}/events",
    ),
];

/// A report the worker sent, read from its request body.
enum Report {
    Records(Vec<Value>),
    Feed(Vec<String>),
    Log(Value),
    Append(Bytes),
    Completed(String),
}

impl Report {
    fn read(route: &str, call: &Call<'_>) -> Result<Self, Response> {
        if route == "logs.append" {
            return Ok(Self::Append(call.request.body().clone()));
        }
        let body: Value = input(call)?;
        let list = || {
            body["value"]
                .as_array()
                .ok_or_else(|| bad_request("The request body must hold a value array."))
        };
        match route {
            "records.update" => {
                let records = list()?;
                if records.iter().any(|record| !record["id"].is_string()) {
                    return Err(bad_request("Each timeline record needs a string id."));
                }
                Ok(Self::Records(records.clone()))
            }
            "feed" => list()?
                .iter()
                .map(|line| line.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .map(Self::Feed)
                .ok_or_else(|| bad_request("Each feed line must be a string.")),
            "logs.create" => Ok(Self::Log(body["path"].clone())),
            _ if body["name"] == "JobCompleted" => body["result"]
                .as_str()
                .map(|result| Self::Completed(result.to_owned()))
                .ok_or_else(|| bad_request("A JobCompleted event needs a result.")),
            _ => Err(unsupported(&format!(
                "Only the JobCompleted plan event is implemented, not {}.",
                body["name"].as_str().unwrap_or("an event without a name")
            ))),
        }
    }
}

enum Refusal {
    Missing,
    Finished,
}

impl Job {
    /// Merges the records the worker sent into the timeline, and answers with the merged ones.
    fn update_records(&mut self, records: &[Value]) -> Value {
        for record in records {
            let key = record["id"].as_str().unwrap_or_default().to_owned();
            let entry = self.records.entry(key).or_insert_with(|| json!({}));
            for (name, field) in record.as_object().into_iter().flatten() {
                if !field.is_null() {
                    entry[name] = field.clone();
                }
            }
        }
        let updated: Vec<_> = records
            .iter()
            .filter_map(|r| self.records.get(r["id"].as_str().unwrap_or_default()))
            .cloned()
            .collect();
        json!({ "count": updated.len(), "value": updated })
    }
}

impl Agents {
    pub(super) fn job_call(
        &self,
        route: &str,
        call: &Call<'_>,
        organization: &str,
        request: u64,
    ) -> Response {
        let report = match Report::read(route, call) {
            Ok(report) => report,
            Err(refusal) => return refusal,
        };
        let plan = call.param("planId").unwrap_or_default().to_owned();
        let timeline = call.param("timelineId").map(str::to_owned);
        let hub = call.param("hubName").unwrap_or_default().to_owned();
        let log = call.param("logId").and_then(|id| id.parse::<u64>().ok());
        let url = organization_url(call);
        let answer = self.store.try_update(|db| {
            let id = matches!(report, Report::Log(_)).then(|| db.id());
            let job = db
                .organization(organization)
                .jobs
                .get_mut(&request)
                .filter(|job| job.plan.eq_ignore_ascii_case(&plan))
                .filter(|job| {
                    timeline
                        .as_deref()
                        .is_none_or(|timeline| job.timeline.eq_ignore_ascii_case(timeline))
                })
                .ok_or(Refusal::Missing)?;
            if job.result.is_some() {
                return Err(Refusal::Finished);
            }
            Ok(match &report {
                Report::Records(records) => job.update_records(records),
                Report::Feed(lines) => {
                    job.feed.extend_from_slice(lines);
                    Value::Null
                }
                Report::Log(path) => {
                    let id = id.expect("a new log has an id");
                    job.logs.insert(id, Arc::default());
                    json!({
                        "id": id,
                        "path": path,
                        "lineCount": 0,
                        "url": format!("{url}{}/_apis/distributedtask/hubs/{hub}/plans/{plan}/logs/{id}", job.project),
                    })
                }
                Report::Append(bytes) => {
                    let id = log.ok_or(Refusal::Missing)?;
                    let text = Arc::make_mut(job.logs.get_mut(&id).ok_or(Refusal::Missing)?);
                    text.push_str(&String::from_utf8_lossy(bytes));
                    json!({ "id": id, "path": format!("logs/{id}"), "lineCount": text.lines().count() })
                }
                Report::Completed(result) => {
                    job.result = Some(result.clone());
                    Value::Null
                }
            })
        });
        match answer {
            Err(Refusal::Missing) => error(
                StatusCode::NOT_FOUND,
                "TaskOrchestrationPlanNotFoundException",
                "The plan, timeline or log doesn't exist for this job.",
            ),
            Err(Refusal::Finished) => error(
                StatusCode::CONFLICT,
                "TaskOrchestrationPlanTerminatedException",
                "The job has completed, so its timeline, logs and result don't change.",
            ),
            Ok(Value::Null) => Response::new(Bytes::new()),
            Ok(value) => json_response(StatusCode::OK, &value),
        }
    }
}
