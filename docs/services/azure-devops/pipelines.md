# Register Pipelines

The Azure DevOps provider serves the [Pipelines](https://learn.microsoft.com/en-us/rest/api/azure/devops/pipelines/pipelines?view=azure-devops-rest-7.1) routes of the Pipelines REST API, so a client such as a merge tool built on the REST API can find the pipeline it queues validation runs for. Azure Double has no pipeline YAML and runs nothing: a pipeline is a name you register.

## Register a Pipeline

[Create a project](projects.md) first, then register a pipeline in it by the project's ID:

```bash
azure-double devops pipeline create --organization contoso --project-id 1738bcbe-0bb4-46d5-a2b8-c420b779897e --name Validate
```

The command returns the pipeline's `id`. IDs count up from `1` in each organization. Registering a second pipeline with the same name in a project returns `409`. The command is in the [management reference](../../management-reference.md).

## Read a Pipeline

With the released `azure-devops-node-api` 17.0.2:

```javascript
const pipelines = await connection.getPipelinesApi();
const pipeline = await pipelines.getPipeline(project, pipelineId);
const all = await pipelines.listPipelines(project);
```

The [operation coverage](operations.md#pipelines) lists the routes, the refused inputs, and the choices Azure Double makes without a published source.
