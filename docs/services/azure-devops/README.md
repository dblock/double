# Azure DevOps

The opt-in [Azure DevOps](https://learn.microsoft.com/en-us/azure/devops/user-guide/what-is-azure-devops) provider runs local project and Git REST workflows and hosts the unmodified [Request Review extension](https://github.com/dblock/ado-request-review). It uses fictional data and process-local state. The [operation coverage](operations.md) distinguishes local client checks from unresolved Azure DevOps service behavior.

- [Start the listener and create a project](projects.md) with the released Node client.
- [Create a repository and pull request](git.md) with the Git REST client.
- [Clone and fetch a repository](git.md#clone-and-fetch-over-https) and [push to it](git.md#push-over-https) with Git.
- [Import or export a pull request fixture](fixtures.md) to set up a review without creating Git history, or to [seed pull request evidence](fixtures.md#seed-pull-request-evidence) such as iterations, statuses, and policy evaluations.
- [Configure branch policies](operations.md#policy) with the Policy REST client.
- [Install and run Request Review](extensions.md) in the portal.
- [Queue and complete pipeline runs](pipelines.md) and tag their builds with the Pipelines and Build REST clients.
- [Run a self-hosted agent](agents.md) and take a queued job with the released Azure Pipelines agent.
- [Verify client and browser workflows](evidence.md) and see what those checks establish.
