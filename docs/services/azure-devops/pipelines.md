# Queue and Complete Pipeline Runs

The Azure DevOps provider serves the [Pipelines](https://learn.microsoft.com/en-us/rest/api/azure/devops/pipelines/pipelines?view=azure-devops-rest-7.1) and [Runs](https://learn.microsoft.com/en-us/rest/api/azure/devops/pipelines/runs?view=azure-devops-rest-7.1) routes of the Pipelines REST API and the build [Tags](https://learn.microsoft.com/en-us/rest/api/azure/devops/build/tags?view=azure-devops-rest-7.1) routes, so a client such as a merge tool built on the REST API can queue a validation run, wait for its result, and tag its build. Azure Double has no pipeline YAML and runs nothing: a pipeline is a name you register, and a run stays `inProgress` until you complete it with the result your test needs. Runs don't queue [agent jobs](agents.md).

## Register a Pipeline

[Create a project](projects.md) first, then register a pipeline in it by the project's ID:

```bash
azure-double devops pipeline create --organization contoso --project-id 1738bcbe-0bb4-46d5-a2b8-c420b779897e --name Validate
```

The command returns the pipeline's `id`. IDs count up from `1` in each organization. Registering a second pipeline with the same name in a project returns `409`.

## Read a Pipeline

With the released `azure-devops-node-api` 17.0.2:

```javascript
const pipelines = await connection.getPipelinesApi();
const pipeline = await pipelines.getPipeline(project, pipelineId);
const all = await pipelines.listPipelines(project);
```

## Queue a Run

A client queues a run with [Runs - Run Pipeline](https://learn.microsoft.com/en-us/rest/api/azure/devops/pipelines/runs/run-pipeline?view=azure-devops-rest-7.1):

```javascript
const run = await pipelines.runPipeline({
  resources: { repositories: { self: { refName: "refs/heads/feature", version: commit } } },
  variables: { mergeCheck: { value: "true" } },
}, project, pipelineId);
```

The run starts `inProgress` with its `createdDate` from the [service clock](../../management.md#service-time). Its `id`, which is also its build ID, counts up from `1` in each organization. Its `name` follows the default run number format `yyyyMMdd.N`, where `N` counts the pipeline's runs on that day. The run echoes the `self` repository's `refName` and `version`, its `variables` and its `templateParameters`. A run also accepts `versionType: "commit"` on the `self` repository and ignores it, without echoing it. Neither [RepositoryResourceParameters](https://learn.microsoft.com/en-us/rest/api/azure/devops/pipelines/runs/run-pipeline?view=azure-devops-rest-7.1#repositoryresourceparameters) nor the [published 7.2 schema](https://github.com/MicrosoftDocs/vsts-rest-api-specs/blob/bbb87f6967ffbf35b1621aa7360c85c30b8ec728/specification/pipelines/7.2/pipelines.json) defines `versionType`, so accepting it is a local choice, and any other value returns `501`. Its `_links.web` URL points at the local organization but isn't served. [Runs - List](https://learn.microsoft.com/en-us/rest/api/azure/devops/pipelines/runs/list?view=azure-devops-rest-7.1) returns a pipeline's runs newest first, and [Runs - Get](https://learn.microsoft.com/en-us/rest/api/azure/devops/pipelines/runs/get?view=azure-devops-rest-7.1) returns one.

## Complete a Run

Set the run's result as `succeeded`, `failed` or `canceled`:

```bash
azure-double devops pipeline run complete --organization contoso --project-id 1738bcbe-0bb4-46d5-a2b8-c420b779897e --pipeline-id 1 --run-id 1 --result succeeded
```

The run becomes `completed` with that `result`, and its `finishedDate` comes from the service clock. Completing a run twice returns `409`. Both commands are in the [management reference](../../management-reference.md).

## Tag the Build

A client tags a running or completed build with [Tags - Add Build Tag](https://learn.microsoft.com/en-us/rest/api/azure/devops/build/tags/add-build-tag?view=azure-devops-rest-7.1) and reads its tags with [Tags - Get Build Tags](https://learn.microsoft.com/en-us/rest/api/azure/devops/build/tags/get-build-tags?view=azure-devops-rest-7.1):

```javascript
const build = await connection.getBuildApi();
await build.addBuildTag(project, run.id, "merge-validated");
```

A build keeps each tag once. A tag of only white space, or one that isn't UTF-8 once percent-decoded, returns `400`.

The [operation coverage](operations.md#pipelines-and-build-tags) lists the routes and the choices Azure Double makes without a published source. Each route's entry in [operations.yaml](operations.yaml) lists its refused inputs.
