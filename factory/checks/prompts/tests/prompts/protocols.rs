//! Operations in protocols other than HTTP. Scope and discovery record them by name, protocol,
//! and kind of interaction under the same schemas as HTTP operations, each cited to the
//! protocol's published contract and the released client file that sends it.
use crate::{
    external::CALLER,
    owned::{commit, git},
    stand_in,
    support::{Checked, Tree, fixture, repo},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// One data-plane operation in a protocol other than HTTP, and the released client that sends it.
struct Operation {
    protocol: &'static str,
    name: &'static str,
    interaction: &'static str,
    message: &'static str,
    contract: &'static str,
    language: &'static str,
    package: &'static str,
    version: &'static str,
    repository: &'static str,
    commit: &'static str,
    call: &'static str,
    sends: &'static str,
    speaks: &'static str,
    credential: &'static str,
    sign_in: &'static str,
    port: u16,
    tls: &'static str,
}

/// An AMQP send, a TDS batch, and an SMB create, each from a released client at its tag.
const OPERATIONS: [Operation; 3] = [
    Operation {
        protocol: "amqp",
        name: "Send messages to a queue",
        interaction: "session",
        message: "An AMQP 1.0 transfer on a sender link attached to the queue's address, carrying \
                  the message's properties and body; the service settles it with an accepted \
                  disposition.",
        contract: "https://learn.microsoft.com/azure/service-bus-messaging/service-bus-amqp-protocol-guide",
        language: "Python",
        package: "azure-servicebus",
        version: "7.12.3",
        repository: "https://github.com/Azure/azure-sdk-for-python",
        commit: "5382c10aee2eafb717518b10f85d0cd6ba33247f",
        call: "sdk/servicebus/azure-servicebus/azure/servicebus/_servicebus_sender.py#L410",
        sends: "A transfer frame per message, or one batch message, on the sender link.",
        speaks: "1.0",
        credential: "amqp-cbs",
        sign_in: "AMQP claims-based authorization: a token put to the $cbs node before the link \
                  attaches.",
        port: 5671,
        tls: "required",
    },
    Operation {
        protocol: "tds",
        name: "SQL batch",
        interaction: "request-response",
        message: "A SQLBatch packet carrying the ALL_HEADERS stream and the batch's text; the \
                  server answers with a token stream of column metadata, rows, and DONE.",
        contract: "https://learn.microsoft.com/openspecs/windows_protocols/ms-tds/b46a581a-39de-4745-b076-ec4dbb7d13ec",
        language: ".NET",
        package: "Microsoft.Data.SqlClient",
        version: "5.2.2",
        repository: "https://github.com/dotnet/SqlClient",
        commit: "a98592718693168af42ec4af3eb974d58497373e",
        call: "src/Microsoft.Data.SqlClient/netcore/src/Microsoft/Data/SqlClient/TdsParser.cs#L9006",
        sends: "A SQLBatch packet with the transaction descriptor header and the command text.",
        speaks: "7.4",
        credential: "tds-fedauth",
        sign_in: "A Microsoft Entra access token in the FEDAUTH feature extension of the LOGIN7 \
                  packet.",
        port: 1433,
        tls: "required",
    },
    Operation {
        protocol: "smb",
        name: "CREATE",
        interaction: "request-response",
        message: "An SMB2 CREATE request naming the file, its desired access, share access, and \
                  create disposition; the server answers with the file ID and its attributes.",
        contract: "https://learn.microsoft.com/openspecs/windows_protocols/ms-smb2/5606ad47-5ee0-437a-817e-70c366052962",
        language: "Python",
        package: "smbprotocol",
        version: "1.14.0",
        repository: "https://github.com/jborean93/smbprotocol",
        commit: "a951779575efe20b5f5c0385729a3e7d249d52d5",
        call: "src/smbprotocol/open.py#L1072",
        sends: "An SMB2 CREATE request on the tree connected to the share.",
        speaks: "3.1.1",
        credential: "ntlm",
        sign_in: "NTLM or Kerberos in the SMB2 SESSION_SETUP exchange, carrying the storage \
                  account name and key as the user name and password.",
        port: 445,
        tls: "none",
    },
];

/// A local command the client runs, which has no network port: the Azure CLI command that
/// prints an access token.
const COMMAND: Operation = Operation {
    protocol: "command",
    name: "az account get-access-token",
    interaction: "request-response",
    message: "The az command line with `--output json` and the resource; the command prints a \
              JSON object with the access token and its expiry.",
    contract: "https://learn.microsoft.com/cli/azure/account#az-account-get-access-token",
    language: "Python",
    package: "azure-identity",
    version: "1.19.0",
    repository: "https://github.com/Azure/azure-sdk-for-python",
    commit: "19bac3b570fbd55754b3c8e6f873663f1b5cf6e0",
    call: "sdk/identity/azure-identity/azure/identity/_credentials/azure_cli.py#L103",
    sends: "`az account get-access-token --output json --resource <resource>` in a subprocess.",
    speaks: "2",
    credential: "cli-account",
    sign_in: "The account signed in to the Azure CLI; the caller passes no credential.",
    port: 0,
    tls: "none",
};

/// A message between browser frames: the Azure DevOps extension SDK's XDM call that asks the
/// host frame for a service.
const XDM: Operation = Operation {
    protocol: "xdm",
    name: "getService",
    interaction: "request-response",
    message: "A window.postMessage carrying an XDM method invocation of `getService` on the \
              host's service manager object with the contribution ID; the host frame answers \
              with a message that resolves the call.",
    contract: "https://github.com/microsoft/azure-devops-extension-sdk/blob/c4d112c8f8d1abd81089c5e38b2968e58a592f28/src/XDM.ts",
    language: "JavaScript",
    package: "azure-devops-extension-sdk",
    version: "5.0.0",
    repository: "https://github.com/microsoft/azure-devops-extension-sdk",
    commit: "c4d112c8f8d1abd81089c5e38b2968e58a592f28",
    call: "src/SDK.ts#L423",
    sends: "An XDM `getService` invocation on the channel to the parent frame.",
    speaks: "1",
    credential: "none",
    sign_in: "None; the host frame answers the extension frame it loaded.",
    port: 0,
    tls: "none",
};

/// The scope and discovery fixtures with `operation` added to each: in scope, with its client,
/// and discovered in the contract, with a call shape from that client.
fn adding(operation: &Operation) -> (Value, Value) {
    let mut scope = fixture("select-scope");
    scope["operations"].as_array_mut().unwrap().push(json!({
        "name": operation.name,
        "protocol": operation.protocol,
        "plane": "data",
        "api_version": "none",
        "source": { "location": operation.contract, "retrieved_on": "2026-12-20" },
        "contract": operation.contract
    }));
    let client = json!({
        "language": operation.language,
        "package": operation.package,
        "version": operation.version
    });
    scope["clients"]
        .as_array_mut()
        .unwrap()
        .push(client.clone());

    let mut discovery = fixture("discover-behavior");
    discovery["contract"]["operations"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "operation_id": operation.name,
            "protocol": operation.protocol,
            "interaction": operation.interaction,
            "api_version": "none",
            "message": operation.message,
            "sources": [operation.contract]
        }));
    let mut analyzed = discovery["clients"][0].clone();
    analyzed["client"] = client;
    analyzed["repository"] = json!(operation.repository);
    analyzed["commit"] = json!(operation.commit);
    analyzed["call_shapes"] = json!([{
        "operation": operation.name,
        "protocol": operation.protocol,
        "message": operation.sends,
        "source": operation.call
    }]);
    analyzed["transports"] = json!([{
        "plane": "data",
        "protocol": operation.protocol,
        "version": operation.speaks,
        "interaction": operation.interaction,
        "credential": operation.credential,
        "sign_in": operation.sign_in,
        "ports": [operation.port],
        "tls": operation.tls,
        "sni": operation.tls != "none",
        "default": true,
        "contract": operation.contract,
        "sources": [operation.call, operation.contract]
    }]);
    discovery["clients"].as_array_mut().unwrap().push(analyzed);
    (scope, discovery)
}

/// Scope and discovery record an AMQP, a TDS, and an SMB operation under the shipped schemas,
/// and the check joins each by its name.
pub(crate) fn amqp_tds_and_smb_operations_pass() {
    let tree = Tree::new("protocols-pass");
    for operation in &OPERATIONS {
        let (scope, discovery) = adding(operation);
        tree.check("select-scope", &scope).passes("select-scope");
        tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)])
            .passes("discover-behavior");
    }
}

/// Asserts the check found evidence missing at `at` and nothing else wrong.
fn missing(checked: &Checked, step: &str, at: &str) {
    checked.names(&format!("{step}: evidence-missing: {at}"));
    let other: Vec<&str> = checked
        .stderr
        .lines()
        .filter(|line| !line.starts_with(&format!("{step}: evidence-missing: ")))
        .collect();
    assert!(other.is_empty(), "{}", checked.stderr);
}

/// A call in another protocol still cites the client file and line that sends it, at the
/// client's pinned commit, by a path in its repository or a URL that names the commit, with one
/// line anchor whose lines are positive and in order.
pub(crate) fn unsourced_protocol_call_fails() {
    let tree = Tree::new("protocols-unsourced");
    for operation in &OPERATIONS {
        let (scope, mut discovery) = adding(operation);
        let calls = &mut discovery["clients"][1]["call_shapes"][0];
        calls.as_object_mut().unwrap().remove("source");
        let checked = tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)]);
        checked.names("discover-behavior: evidence-missing: /clients/1/call_shapes/0");
        checked.names(&format!(
            "discover-behavior: call-undiscovered: {}",
            operation.name
        ));
        assert_eq!(checked.stderr.lines().count(), 2, "{}", checked.stderr);

        let (file, line) = operation.call.rsplit_once("#L").unwrap();
        let at_commit = format!(
            "{}/blob/{}/{file}#L{line}",
            operation.repository, operation.commit
        );
        let elsewhere = format!("{}/blob/main/{file}#L{line}", operation.repository);
        let other_repository = format!(
            "https://github.com/someone/fork/blob/{}/{file}#L{line}",
            operation.commit
        );
        let commit_in_path = format!(
            "{}/blob/main/{}/{file}#L{line}",
            operation.repository, operation.commit
        );
        let no_file = format!("{}/blob/{}#L{line}", operation.repository, operation.commit);
        let query_only = format!(
            "{}/blob/{}/?view=1#L{line}",
            operation.repository, operation.commit
        );
        let commit_query = format!(
            "{}/commit/{}?diff=split#L{line}",
            operation.repository, operation.commit
        );
        let climbing = format!("src/../../outside/{file}#L{line}");
        let with_query = format!(
            "{}/blob/{}/{file}?plain=1#L{line}",
            operation.repository, operation.commit
        );
        let line_zero = format!("{file}#L0");
        let second_fragment = format!("{file}#other#L{line}");
        let reversed = format!("{file}#L20-L10");
        let range_zero = format!("{file}#L0-L10");
        let range = format!("{file}#L10-L20");
        let upper_scheme = at_commit.replacen("https://", "HTTPS://", 1);
        let drive = format!("C:/{file}#L{line}");
        for (source, cited) in [
            (upper_scheme.as_str(), false),
            (drive.as_str(), false),
            ("not a citation", false),
            (file, false),
            (line_zero.as_str(), false),
            (second_fragment.as_str(), false),
            (reversed.as_str(), false),
            (range_zero.as_str(), false),
            (range.as_str(), true),
            (elsewhere.as_str(), false),
            (other_repository.as_str(), false),
            (commit_in_path.as_str(), false),
            (no_file.as_str(), false),
            (query_only.as_str(), false),
            (commit_query.as_str(), false),
            (climbing.as_str(), false),
            (at_commit.as_str(), true),
            (with_query.as_str(), true),
        ] {
            let (scope, mut discovery) = adding(operation);
            discovery["clients"][1]["call_shapes"][0]["source"] = json!(source);
            let checked =
                tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)]);
            if cited {
                checked.passes("discover-behavior");
            } else {
                checked.names("discover-behavior: call-unpinned: /clients/1/call_shapes/0");
                checked.names(&format!(
                    "discover-behavior: call-undiscovered: {}",
                    operation.name
                ));
                assert_eq!(
                    checked.stderr.lines().count(),
                    2,
                    "{source}: {}",
                    checked.stderr
                );
            }
        }
    }
}

/// Every call shape in another protocol cites its source at the client's commit, not only the
/// one that answers the selected operation: a second call shape for the same operation with a
/// placeholder source fails though the first is cited.
pub(crate) fn every_protocol_call_cites_its_source() {
    let tree = Tree::new("protocols-every-call");
    for operation in &OPERATIONS {
        let (scope, mut discovery) = adding(operation);
        let calls = discovery["clients"][1]["call_shapes"]
            .as_array_mut()
            .unwrap();
        let mut placeholder = calls[0].clone();
        placeholder["source"] = json!("see the client");
        calls.push(placeholder);
        let checked = tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)]);
        checked.names("discover-behavior: call-unpinned: /clients/1/call_shapes/1");
        assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
    }
}

/// An operation in another protocol cites its published contract by URL, even when the
/// contract's `published` list is valid.
pub(crate) fn protocol_operation_cites_urls() {
    let tree = Tree::new("protocols-operation-sources");
    for operation in &OPERATIONS {
        let (mut scope, mut discovery) = adding(operation);
        let selected = scope["operations"].as_array().unwrap().last().cloned();
        scope["operations"] = json!([selected]);
        let contract = &mut discovery["contract"];
        let discovered = contract["operations"].as_array().unwrap().last().cloned();
        contract["operations"] = json!([discovered]);
        contract["specification"] = json!({ "published": [operation.contract] });
        discovery["credential_forms"] = json!([]);
        discovery["left_out"] = json!([{
            "protocol": "http",
            "plane": "control",
            "version": "1.1",
            "ports": [443],
            "reason": "The use case speaks only the client's data-plane protocol.",
            "sources": [operation.contract]
        }]);
        let check = |discovery: &Value| {
            tree.check_with("discover-behavior", discovery, &[("select-scope", &scope)])
        };
        check(&discovery).passes("discover-behavior");

        for invalid in ["not a citation", "https://?q=placeholder", "https://"] {
            let mut cited = discovery.clone();
            cited["contract"]["operations"][0]["sources"] = json!([invalid]);
            let checked = check(&cited);
            checked.names("discover-behavior: schema-invalid: /contract/operations/0/sources/0");
            assert_eq!(
                checked.stderr.lines().count(),
                1,
                "{invalid}: {}",
                checked.stderr
            );

            let mut published = discovery.clone();
            published["contract"]["specification"]["published"] = json!([invalid]);
            let checked = check(&published);
            checked.names("discover-behavior: schema-invalid: /contract/specification");
        }
    }
}

/// An HTTP operation still names the method and path it sends, whether it names its protocol
/// or leaves it to the default, and nothing else about it is wrong.
pub(crate) fn http_operation_needs_method_and_path() {
    let tree = Tree::new("protocols-http");
    for named in [true, false] {
        let mut scope = fixture("select-scope");
        let operation = scope["operations"][0].as_object_mut().unwrap();
        if named {
            operation.insert("protocol".into(), json!("http"));
        }
        operation.remove("method");
        operation.remove("path");
        missing(
            &tree.check("select-scope", &scope),
            "select-scope",
            "/operations/0",
        );

        let mut discovery = fixture("discover-behavior");
        let operation = discovery["contract"]["operations"][0]
            .as_object_mut()
            .unwrap();
        if named {
            operation.insert("protocol".into(), json!("http"));
        }
        operation.remove("method");
        missing(
            &tree.check("discover-behavior", &discovery),
            "discover-behavior",
            "/contract/operations/0",
        );

        let mut discovery = fixture("discover-behavior");
        let call = discovery["clients"][0]["call_shapes"][0]
            .as_object_mut()
            .unwrap();
        if named {
            call.insert("protocol".into(), json!("http"));
        }
        call.remove("path");
        missing(
            &tree.check("discover-behavior", &discovery),
            "discover-behavior",
            "/clients/0/call_shapes/0",
        );
    }
}

/// The scope's HTTP operation that shares the SMB operation's name, and the contract entry for
/// it.
fn http_create(smb: &Operation) -> (Value, Value) {
    let mut scope = fixture("select-scope")["operations"][0].clone();
    scope["name"] = json!(smb.name);
    scope["path"] = json!("/shares/{share}/files/{file}");
    let contract = json!({
        "operation_id": smb.name,
        "method": "PUT",
        "path": "/shares/{share}/files/{file}",
        "api_version": "none",
        "long_running": false,
        "pageable": false,
        "examples": []
    });
    (scope, contract)
}

/// A scope operation joins a discovered one only in the same protocol: an SMB `CREATE` never
/// counts for an HTTP operation of that name, nor an HTTP one for the SMB operation.
pub(crate) fn same_name_in_another_protocol_is_undiscovered() {
    let tree = Tree::new("protocols-same-name");
    let smb = &OPERATIONS[2];
    let (http, contract) = http_create(smb);
    let undiscovered = format!("discover-behavior: operation-undiscovered: {}", smb.name);

    let (_, discovery) = adding(smb);
    let mut scope = fixture("select-scope");
    scope["operations"].as_array_mut().unwrap().push(http);
    tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)])
        .names(&undiscovered);

    let (scope, mut discovery) = adding(smb);
    let operations = discovery["contract"]["operations"].as_array_mut().unwrap();
    operations.pop();
    operations.push(contract);
    tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)])
        .names(&undiscovered);
}

/// Two operations this service answers can't share a name, even in different protocols, because
/// a scenario names what it covers by name alone: with an HTTP and an SMB `CREATE` in scope, a
/// scenario that covers `CREATE` would cover both. Writing the protocol before the SMB name tells
/// them apart, and a scenario that covers only the HTTP one leaves the SMB one uncovered.
pub(crate) fn same_name_in_two_answered_protocols_is_rejected() {
    let tree = Tree::new("protocols-same-name-answered");
    let smb = &OPERATIONS[2];
    let (http, _) = http_create(smb);
    let (mut scope, _) = adding(smb);
    scope["operations"].as_array_mut().unwrap().push(http);
    let checked = tree.check("select-scope", &scope);
    checked.names(&format!(
        "select-scope: operation-name-duplicate: {}: more than one operation this service answers",
        smb.name
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);

    let qualified = format!("smb {}", smb.name);
    let operations = scope["operations"].as_array_mut().unwrap();
    let at = operations.len() - 2;
    operations[at]["name"] = json!(qualified);
    tree.check("select-scope", &scope).passes("select-scope");

    // Discovery records the name scope selected, prefix included, as the operation ID and as the
    // call shape's operation; the published `CREATE` alone doesn't join.
    let (_, mut discovery) = adding(smb);
    let (_, contract) = http_create(smb);
    discovery["contract"]["operations"]
        .as_array_mut()
        .unwrap()
        .push(contract);
    let published = discovery.clone();
    let operations = discovery["contract"]["operations"].as_array_mut().unwrap();
    let at = operations.len() - 2;
    operations[at]["operation_id"] = json!(qualified);
    discovery["clients"][1]["call_shapes"][0]["operation"] = json!(qualified);
    tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)])
        .passes("discover-behavior");
    let checked = tree.check_with("discover-behavior", &published, &[("select-scope", &scope)]);
    checked.names(&format!(
        "discover-behavior: operation-undiscovered: {qualified}"
    ));

    let mut scenarios = fixture("write-and-validate-scenarios");
    let list = scenarios["scenarios"].as_array_mut().unwrap();
    let mut http_only = list[0].clone();
    http_only["case"]["id"] = json!("http-create");
    http_only["covers"] = json!([smb.name]);
    list.push(http_only);
    tree.check_with(
        "write-and-validate-scenarios",
        &scenarios,
        &[("select-scope", &scope)],
    )
    .names(&format!(
        "write-and-validate-scenarios: scope-uncovered: {qualified}: no scenario covers it"
    ));
}

/// Each selected operation in another protocol has the call a pinned released client sends for
/// it, under its name and protocol. Call shapes for other operations don't stand in for it.
pub(crate) fn selected_protocol_call_is_required() {
    let tree = Tree::new("protocols-call");
    for (at, operation) in OPERATIONS.iter().enumerate() {
        let other = &OPERATIONS[(at + 1) % OPERATIONS.len()];
        let (scope, discovery) = adding(operation);
        for (name, protocol) in [
            (other.name, operation.protocol),
            (operation.name, other.protocol),
        ] {
            let mut missing = discovery.clone();
            let call = &mut missing["clients"][1]["call_shapes"][0];
            call["operation"] = json!(name);
            call["protocol"] = json!(protocol);
            tree.check_with("discover-behavior", &missing, &[("select-scope", &scope)])
                .names(&format!(
                    "discover-behavior: call-undiscovered: {}",
                    operation.name
                ));
        }
    }
}

/// A discovery whose operations are all in protocols other than HTTP cites the protocols'
/// published specifications in place of a REST specification at a commit. A contract with an
/// HTTP operation still needs the REST specification.
pub(crate) fn protocol_only_discovery_cites_published_specifications() {
    let tree = Tree::new("protocols-published");
    for operation in &OPERATIONS {
        let (mut scope, mut discovery) = adding(operation);
        let selected = scope["operations"].as_array().unwrap().last().cloned();
        scope["operations"] = json!([selected]);
        let contract = &mut discovery["contract"];
        let discovered = contract["operations"].as_array().unwrap().last().cloned();
        contract["operations"] = json!([discovered]);
        contract["specification"] = json!({ "published": [operation.contract] });
        discovery["credential_forms"] = json!([]);
        discovery["left_out"] = json!([{
            "protocol": "http",
            "plane": "control",
            "version": "1.1",
            "ports": [443],
            "reason": "The use case speaks only the client's data-plane protocol.",
            "sources": [operation.contract]
        }]);
        tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)])
            .passes("discover-behavior");

        let (scope, mut mixed) = adding(operation);
        mixed["contract"]["specification"] = json!({ "published": [operation.contract] });
        let checked = tree.check_with("discover-behavior", &mixed, &[("select-scope", &scope)]);
        checked.names("discover-behavior: specification-unpinned: ResourceGroups_");
        assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
    }
}

/// The Learn page that says Azure Repos serves Git over SSH.
const SSH: &str = "https://learn.microsoft.com/azure/devops/repos/git/use-ssh-keys-to-authenticate";

/// A scope operation in another protocol that Azure DevOps provides, as `protocol` names it.
fn cloned(protocol: &str) -> Value {
    let mut scope = fixture("select-scope");
    scope["operations"].as_array_mut().unwrap().push(json!({
        "name": "Clone a repository over SSH",
        "protocol": protocol,
        "plane": "data",
        "api_version": "none",
        "provided_by": "azure-devops",
        "source": { "location": SSH, "retrieved_on": "2026-12-20" }
    }));
    scope
}

/// Another service's operation in a protocol other than HTTP, recorded without a method or path
/// under `external_operations`, where a released client sends it, or under `dependencies`, where
/// the service does. Either joins the scope operation in the same protocol only, and keeps its
/// own source rule. The fixture client's file stands in for the client that sends it.
pub(crate) fn protocol_operation_of_another_service() {
    let tree = Tree::new("protocols-provided");
    let recorded = |key: &str, source: &str| {
        let mut entry = json!({
            "name": "Clone a repository over SSH",
            "protocol": "ssh",
            "provided_by": "azure-devops",
            "sources": [source]
        });
        if key == "dependencies" {
            entry["purpose"] = json!("Reads the repository the deployment builds");
        }
        let mut discovery = fixture("discover-behavior");
        discovery[key] = json!([entry]);
        discovery
    };
    for (key, source, wrong, unsourced) in [
        ("external_operations", CALLER, SSH, "external-unsourced"),
        ("dependencies", SSH, CALLER, "dependency-unsourced"),
    ] {
        let scope = cloned("ssh");
        let inputs = [("select-scope", &scope)];
        tree.check_with("discover-behavior", &recorded(key, source), &inputs)
            .passes("discover-behavior");

        let elsewhere = cloned("git");
        tree.check_with(
            "discover-behavior",
            &recorded(key, source),
            &[("select-scope", &elsewhere)],
        )
        .names("discover-behavior: operation-undiscovered: Clone a repository over SSH");

        let (revision, _) = CALLER.split_once("/sdk/").unwrap();
        let specification = "https://github.com/Azure/azure-rest-api-specs/blob/\
                             0123456789abcdef0123456789abcdef01234567";
        for cited in [
            wrong,
            &format!("{revision}/?view=1#L42"),
            &format!("{specification}/?view=1"),
            "https://learn.microsoft.com/",
            "https://learn.microsoft.com/?view=1#ssh",
        ] {
            tree.check_with("discover-behavior", &recorded(key, cited), &inputs)
                .names(&format!(
                    "discover-behavior: {unsourced}: Clone a repository over SSH"
                ));
        }
    }
}

/// A scenario that covers an operation this service answers is this service's, even when
/// discovery records another service's operation in a different protocol under the same name.
pub(crate) fn same_name_in_another_protocol_keeps_its_scenario() {
    let tree = Tree::new("protocols-same-name-scenario");
    let scope = fixture("select-scope");
    let mut discovery = fixture("discover-behavior");
    discovery["external_operations"] = json!([{
        "name": "ResourceGroups_Delete",
        "protocol": "ssh",
        "provided_by": "azure-devops",
        "sources": [CALLER]
    }]);
    let mut scenarios = fixture("write-and-validate-scenarios");
    let list = scenarios["scenarios"].as_array_mut().unwrap();
    let mut only = list
        .iter()
        .find(|entry| entry["case"]["id"] == "rg-delete")
        .unwrap()
        .clone();
    only["case"]["id"] = json!("rg-delete-only");
    only["covers"] = json!(["ResourceGroups_Delete"]);
    list.push(only);
    tree.check_with(
        "write-and-validate-scenarios",
        &scenarios,
        &[("select-scope", &scope), ("discover-behavior", &discovery)],
    )
    .passes("write-and-validate-scenarios");
}

/// Discovery lists the transports of every client it analyzed; a client without them fails,
/// except in a run that started before the contract asked for them.
pub(crate) fn client_without_transports_fails() {
    let tree = Tree::new("protocols-inventory");
    let mut discovery = fixture("discover-behavior");
    discovery["clients"][0]
        .as_object_mut()
        .unwrap()
        .remove("transports");
    missing(
        &tree.check("discover-behavior", &discovery),
        "discover-behavior",
        "/clients/0",
    );
    tree.check_under(Some("5"), "discover-behavior", &discovery, &[])
        .passes("discover-behavior");

    for operation in &OPERATIONS {
        let (scope, mut discovery) = adding(operation);
        discovery["clients"][1]
            .as_object_mut()
            .unwrap()
            .remove("transports");
        let checked = tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)]);
        checked.names("discover-behavior: evidence-missing: /clients/1");
    }
}

/// A call over a protocol its client's inventory leaves out, or a scope operation over a
/// protocol and plane no analyzed client lists, fails from contract 11, and the same discovery
/// passes in a run that started under contract 10.
pub(crate) fn uninventoried_transport_fails() {
    let tree = Tree::new("protocols-uninventoried");
    for operation in &OPERATIONS {
        let (scope, mut discovery) = adding(operation);
        discovery["clients"][1]["transports"][0]["protocol"] = json!("http");
        let checked = tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)]);
        checked.names(&format!(
            "discover-behavior: transport-uninventoried: {} {}: `{}` is sent over {}",
            operation.package, operation.version, operation.name, operation.protocol
        ));
        checked.names(&format!(
            "discover-behavior: transport-uninventoried: {}: no analyzed client lists {} on the \
             data plane",
            operation.name, operation.protocol
        ));

        let (scope, mut discovery) = adding(operation);
        discovery["clients"][1]["transports"][0]["plane"] = json!("control");
        let inputs = [("select-scope", &scope)];
        let checked = tree.check_under(Some("16"), "discover-behavior", &discovery, &inputs);
        checked.names(&format!(
            "discover-behavior: transport-uninventoried: {}: no analyzed client lists {} on the \
             data plane",
            operation.name, operation.protocol
        ));
        checked.names(&format!(
            "discover-behavior: protocol-unexplained: {} on the control plane",
            operation.protocol
        ));
        assert_eq!(checked.stderr.lines().count(), 2, "{}", checked.stderr);
        // A run that started before the contract asked for transports skips the matching too.
        tree.check_under(Some("10"), "discover-behavior", &discovery, &inputs)
            .passes("discover-behavior");

        let (scope, mut discovery) = adding(operation);
        let mut listed = discovery["clients"][1]["transports"][0].clone();
        listed["default"] = json!(false);
        listed["switch"] = json!("An option that selects it");
        discovery["clients"][0]["transports"]
            .as_array_mut()
            .unwrap()
            .push(listed);
        discovery["clients"][1]["transports"][0]["protocol"] = json!("http");
        let checked = tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)]);
        checked.names(&format!(
            "discover-behavior: transport-uninventoried: {} {}: `{}` is sent over {}",
            operation.package, operation.version, operation.name, operation.protocol
        ));
        checked.names("discover-behavior: protocol-unexplained: http on the data plane");
        assert_eq!(checked.stderr.lines().count(), 2, "{}", checked.stderr);
    }
}

/// A transport with no default network port, such as a local command, lists no ports.
pub(crate) fn local_command_lists_no_ports() {
    let tree = Tree::new("protocols-portless");
    let (scope, mut discovery) = adding(&COMMAND);
    discovery["clients"][1]["transports"][0]["ports"] = json!([]);
    tree.check("select-scope", &scope).passes("select-scope");
    tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)])
        .passes("discover-behavior");

    let step = "build-the-fake";
    let mut scenarios = fixture("write-and-validate-scenarios");
    scenarios["scenarios"][0]["covers"]
        .as_array_mut()
        .unwrap()
        .push(json!(COMMAND.name));
    let mut build = fixture(step);
    assert!(build.get("listeners").is_none());
    let crates = committed(&tree, &mut build);
    tree.check_under(
        Some("17"),
        step,
        &build,
        &[
            ("select-scope", &scope),
            ("write-and-validate-scenarios", &scenarios),
            ("discover-behavior", &discovery),
            ("build-protocol-crates", &crates),
        ],
    )
    .passes(step);

    build["listeners"] = json!([{
        "protocol": COMMAND.protocol,
        "host": "arm.azure-double.localhost",
        "port": 4433,
        "tls": true
    }]);
    tree.check_under(
        Some("17"),
        step,
        &build,
        &[
            ("select-scope", &scope),
            ("write-and-validate-scenarios", &scenarios),
            ("discover-behavior", &discovery),
            ("build-protocol-crates", &crates),
        ],
    )
    .names(&format!(
        "{step}: listener-port: {}: port 4433 isn't a default port a client lists for it",
        COMMAND.protocol
    ));
}

/// The service build asks for no listener for a protocol the emulator's server doesn't speak,
/// even when its transport lists a port, and keeps asking while the server answers any of the
/// protocol's operations.
pub(crate) fn protocol_served_outside_the_server_needs_no_listener() {
    let step = "build-the-fake";
    let tree = Tree::new("protocols-listener-served-outside");
    let (mut scope, mut discovery) = adding(&XDM);
    discovery["clients"][1]["transports"][0]["ports"] = json!([443]);
    let mut scenarios = fixture("write-and-validate-scenarios");
    scenarios["scenarios"][0]["covers"]
        .as_array_mut()
        .unwrap()
        .push(json!(XDM.name));
    let mut build = fixture(step);
    let crates = committed(&tree, &mut build);
    let check = |scope: &Value| {
        tree.check_under(
            Some("17"),
            step,
            &build,
            &[
                ("select-scope", scope),
                ("write-and-validate-scenarios", &scenarios),
                ("discover-behavior", &discovery),
                ("build-protocol-crates", &crates),
            ],
        )
    };
    let missing = format!(
        "{step}: listener-missing: {}: an implemented scenario speaks it",
        XDM.protocol
    );
    check(&scope).names(&missing);

    let operations = scope["operations"].as_array_mut().unwrap();
    operations.last_mut().unwrap()["served_in"] = json!("portal/pages/devops.js");
    check(&scope).passes(step);

    // The server answers another operation of the protocol, so it speaks the protocol.
    let operations = scope["operations"].as_array_mut().unwrap();
    let mut wire = operations.last().unwrap().clone();
    wire["name"] = json!("getConfiguration");
    wire.as_object_mut().unwrap().remove("served_in");
    operations.push(wire);
    check(&scope).names(&missing);
}

/// A run on a contract before 16 is not asked for listeners: the same build without one passes
/// under contracts 3 and 16 and fails under contract 17, as does a contract 17 check without
/// scope or discovery. A contract 3 check doesn't read the service registry, so it passes without one.
pub(crate) fn listeners_are_asked_from_contract_17() {
    let step = "build-the-fake";
    let tree = Tree::new("protocols-listener-contract");
    let operation = &OPERATIONS[0];
    let (scope, discovery) = adding(operation);
    let mut scenarios = fixture("write-and-validate-scenarios");
    scenarios["scenarios"][0]["covers"]
        .as_array_mut()
        .unwrap()
        .push(json!(operation.name));
    let mut build = fixture(step);
    let crates = committed(&tree, &mut build);
    let inputs: &[(&str, &Value)] = &[
        ("select-scope", &scope),
        ("write-and-validate-scenarios", &scenarios),
        ("discover-behavior", &discovery),
        ("build-protocol-crates", &crates),
    ];
    tree.check_under(Some("3"), step, &build, inputs)
        .passes(step);
    tree.check_under(Some("16"), step, &build, inputs)
        .passes(step);
    tree.check_under(Some("17"), step, &build, inputs)
        .names(&format!(
            "{step}: listener-missing: {}: an implemented scenario speaks it",
            operation.protocol
        ));

    // Under contract 17 the listener rules need scope and discovery, so a check without either
    // fails.
    let without: &[(&str, &Value)] = &[
        ("write-and-validate-scenarios", &scenarios),
        ("build-protocol-crates", &crates),
    ];
    for lacking in ["discover-behavior", "select-scope"] {
        tree.check_lacking(Some("17"), step, &build, without, &[lacking])
            .names(&format!("{step}: input-missing: {lacking}"));
        tree.check_lacking(Some("16"), step, &build, without, &[lacking])
            .passes(step);
    }

    fs::remove_file(tree.work().join("docs/services/services.yaml")).unwrap();
    tree.check_under(Some("3"), step, &build, inputs)
        .passes(step);
}

/// A transport's public contract is an https:// URL with a host, or `unknown`.
pub(crate) fn transport_contract_names_a_host() {
    let tree = Tree::new("protocols-transport-contract");
    let (scope, discovery) = adding(&OPERATIONS[0]);
    let inputs = [("select-scope", &scope)];
    for (contract, valid) in [
        ("unknown", true),
        ("https://", false),
        ("https://?q=placeholder", false),
    ] {
        let mut listed = discovery.clone();
        listed["clients"][1]["transports"][0]["contract"] = json!(contract);
        let checked = tree.check_with("discover-behavior", &listed, &inputs);
        if valid {
            checked.passes("discover-behavior");
        } else {
            checked.names("discover-behavior: schema-invalid: /clients/1/transports/0/contract");
        }
    }
}

/// Each source a transport cites is an https:// URL with a host, by the same syntax the schema
/// asks of a contract URL, or a file and line in the client's repository; a placeholder or a
/// malformed URL fails even though the schema accepts any text.
pub(crate) fn transport_sources_are_citations() {
    let tree = Tree::new("protocols-transport-sources");
    for operation in &OPERATIONS {
        let (scope, discovery) = adding(operation);
        let inputs = [("select-scope", &scope)];
        let (file, line) = operation.call.rsplit_once("#L").unwrap();
        let shouted = format!(
            "HTTPS://{}/blob/{}/{file}#L{line}",
            operation.repository.trim_start_matches("https://"),
            operation.commit
        );
        let drive = format!("C:/{file}#L{line}");
        for (sources, cited) in [
            (json!([operation.call, operation.contract]), true),
            (json!([shouted]), false),
            (json!([drive]), false),
            (json!(["TODO"]), false),
            (json!([operation.contract, "TODO"]), false),
            (json!(["https://localhost/guide"]), false),
            (json!(["https://not a.host/guide"]), false),
            (json!(["https://example..com/guide"]), false),
            (json!(["https://exa_mple.com/guide"]), false),
            (json!(["https://example.com/a guide"]), false),
            (json!(["https://example.com:8443/guide"]), true),
            (json!(["src/transport.py"]), false),
        ] {
            let mut listed = discovery.clone();
            listed["clients"][1]["transports"][0]["sources"] = sources.clone();
            let checked = tree.check_with("discover-behavior", &listed, &inputs);
            if cited {
                checked.passes("discover-behavior");
            } else {
                checked.names(&format!(
                    "discover-behavior: transport-unsourced: {} {}: {} on the data plane cites",
                    operation.package, operation.version, operation.protocol
                ));
                assert_eq!(
                    checked.stderr.lines().count(),
                    1,
                    "{sources}: {}",
                    checked.stderr
                );
            }
        }
    }
}

/// A transport that isn't the client's default names the switch that selects it.
pub(crate) fn non_default_transport_needs_switch() {
    let tree = Tree::new("protocols-switch");
    for operation in &OPERATIONS {
        let (scope, mut discovery) = adding(operation);
        let transports = discovery["clients"][1]["transports"]
            .as_array_mut()
            .unwrap();
        let mut other = transports[0].clone();
        other["default"] = json!(false);
        other["switch"] = json!("An option that selects this transport");
        transports.push(other);
        tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)])
            .passes("discover-behavior");

        discovery["clients"][1]["transports"][1]
            .as_object_mut()
            .unwrap()
            .remove("switch");
        missing(
            &tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)]),
            "discover-behavior",
            "/clients/1/transports/1",
        );
    }
}

/// Writes `contents` to `path` in the tree's copy.
fn write(tree: &Tree, path: &str, contents: &str) {
    let file = tree.work().join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, contents).unwrap();
}

/// The AMQP crate the crate tests build.
const AMQP_CRATE: &str = "crates/azure-double-amqp";

/// The workspace manifest the crate tests start from.
const MEMBERS: &str = "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n";

/// Writes a library package named `name` in `directory`, with `dependencies`, one
/// `[dependencies]` line each.
fn package(tree: &Tree, directory: &str, name: &str, dependencies: &[&str]) {
    let mut manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\nlicense = \
         \"MIT\"\npublish = false\n"
    );
    if !dependencies.is_empty() {
        manifest.push_str("\n[dependencies]\n");
        for dependency in dependencies {
            manifest.push_str(dependency);
            manifest.push('\n');
        }
    }
    write(tree, &format!("{directory}/Cargo.toml"), &manifest);
    write(
        tree,
        &format!("{directory}/src/lib.rs"),
        &format!("//! {name}\n"),
    );
}

/// Writes the AMQP crate, whose manifest declares the protocol it serves, with `dependencies`.
fn amqp(tree: &Tree, dependencies: &[&str]) {
    package(tree, AMQP_CRATE, "azure-double-amqp", dependencies);
    let manifest = tree.work().join(AMQP_CRATE).join("Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("\n[package.metadata.azure-double]\nprotocol = \"amqp\"\n");
    fs::write(manifest, text).unwrap();
}

/// Resolves the copy's `Cargo.lock` offline with the Cargo that built the tests.
fn lock(tree: &Tree) {
    let out = Command::new(env!("CARGO"))
        .args(["generate-lockfile", "--offline", "--quiet"])
        .current_dir(tree.work())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Makes the copy a Git repository holding a Cargo workspace, with the tree's `cargo` stand-in,
/// whose crates.io releases are `releases`, by name, version and the license each declares.
/// Cargo serves them from `vendor` offline and still reports crates.io as their source, as it
/// does for a real release. Returns the base commit.
fn workspace(tree: &Tree, releases: &[(&str, &str, &str)]) -> String {
    stand_in::install_cargo(tree);
    let work = tree.work();
    git(&work, &["init", "--quiet"]);
    write(tree, "Cargo.toml", MEMBERS);
    write(
        tree,
        ".cargo/config.toml",
        "[alias]\nxtask = \"run --quiet --manifest-path xtask/Cargo.toml --\"\n\n\
         [source.crates-io]\nreplace-with = \"vendored\"\n\n[source.vendored]\ndirectory = \
         \"vendor\"\n",
    );
    package(tree, "crates/azure-double", "azure-double", &[]);
    for (name, version, license) in releases {
        let directory = format!("vendor/{name}-{version}");
        write(
            tree,
            &format!("{directory}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \
                 \"2024\"\nlicense = \"{license}\"\n"
            ),
        );
        write(
            tree,
            &format!("{directory}/src/lib.rs"),
            "//! Stands in for a crates.io release.\n",
        );
        write(
            tree,
            &format!("{directory}/.cargo-checksum.json"),
            "{\"files\":{},\"package\":null}",
        );
    }
    lock(tree);
    commit(&work, "Base")
}

/// The report entry for the AMQP crate, with `dependencies`.
fn amqp_entry(origin: &str, dependencies: &Value) -> Value {
    json!({
        "protocol": "amqp",
        "crate": AMQP_CRATE,
        "origin": origin,
        "contract": OPERATIONS[0].contract,
        "dependencies": dependencies
    })
}

/// The report of the registry release `name` at `version` under `license`.
fn dependency(name: &str, version: &str, license: &str) -> Value {
    json!({
        "name": name,
        "version": version,
        "license": license,
        "maintainer": format!("minghuaw, who published {version} on 2026-10-21 and owns the repository."),
        "sources": [format!("https://crates.io/crates/{name}/{version}")]
    })
}

/// A run whose operations need a protocol crate that doesn't exist yet builds the crate in its
/// own step instead of stopping: an output that lists no crate for the protocol sends the step
/// back, and one that built the crate in its own directory passes. The service build then
/// starts from that crate's commit and returns a commit that contains it.
pub(crate) fn missing_protocol_crate_is_built() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate");
    let base = workspace(&tree, &[("fe2o3-amqp", "0.18.4", "MIT OR Apache-2.0")]);
    let work = tree.work();
    for operation in &OPERATIONS {
        let (_, discovery) = adding(operation);
        let declined = json!({ "base": base, "commit": base, "crates": [] });
        tree.check_with(step, &declined, &[("discover-behavior", &discovery)])
            .names(&format!(
                "{step}: protocol-crate-missing: {}",
                operation.protocol
            ));
    }

    amqp(&tree, &["fe2o3-amqp = \"0.18.4\""]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let reported = json!([dependency("fe2o3-amqp", "0.18.4", "MIT/Apache-2.0")]);
    let mut crates = json!({
        "base": base,
        "commit": built,
        "crates": [amqp_entry("new", &reported)]
    });
    let target = json!(base);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    tree.check_with(step, &crates, &inputs).passes(step);
    for (contract, valid) in [
        ("unknown", true),
        ("https://", false),
        ("https://?q=placeholder", false),
    ] {
        let mut cited = crates.clone();
        cited["crates"][0]["contract"] = json!(contract);
        let checked = tree.check_with(step, &cited, &inputs);
        if valid {
            checked.passes(step);
        } else {
            checked.names(&format!("{step}: schema-invalid: /crates/0/contract"));
        }
    }

    let mut existing = crates.clone();
    existing["crates"][0]["origin"] = json!("existing");
    tree.check_with(step, &existing, &inputs).names(&format!(
        "{step}: protocol-crate-origin: {AMQP_CRATE} isn't a crate"
    ));

    let fake = fixture("build-the-fake");
    let after = [("build-protocol-crates", &crates)];
    tree.check_with("build-the-fake", &fake, &after)
        .names("build-the-fake: base-mismatch: ");

    let mut kept = fake.clone();
    kept["base"] = json!(built);
    kept["commit"] = json!(built);
    // From contract 4 the build's commit is read from the repository.
    tree.check_under(Some("4"), "build-the-fake", &kept, &after)
        .passes("build-the-fake");
    git(
        &work,
        &["checkout", "--quiet", "-b", "without-the-crate", &base],
    );
    write(
        &tree,
        "crates/azure-double/src/lib.rs",
        "//! The service.\n",
    );
    let dropped = commit(&work, "Build the service without the AMQP crate");
    git(&work, &["checkout", "--quiet", "main"]);
    let mut without = kept.clone();
    without["commit"] = json!(dropped);
    tree.check_under(Some("4"), "build-the-fake", &without, &after)
        .names(&format!(
            "build-the-fake: protocol-crates-dropped: {dropped} doesn't contain the protocol \
             crates' commit {built}"
        ));

    write(
        &tree,
        "crates/azure-double/src/lib.rs",
        "//! The service.\n",
    );
    crates["commit"] = json!(commit(&work, "Also change the service"));
    tree.check_with(step, &crates, &inputs).names(&format!(
        "{step}: path-not-owned: crates/azure-double/src/lib.rs"
    ));
}

/// The step's report holds against the repository, not only against itself: a registry package
/// the lockfile adds without a report, a start other than the target base, a crate for a
/// protocol no discovered operation uses, and a listed crate that's gone at the returned commit
/// each fail.
pub(crate) fn protocol_crate_report_matches_the_commit() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-report");
    let base = workspace(
        &tree,
        &[
            ("fe2o3-amqp", "0.18.4", "MIT OR Apache-2.0"),
            ("serde_amqp", "0.13.1", "MIT OR Apache-2.0"),
        ],
    );
    let work = tree.work();
    amqp(
        &tree,
        &["fe2o3-amqp = \"0.18.4\"", "serde_amqp = \"0.13.1\""],
    );
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let from_base = json!(base);
    let inputs = [
        ("discover-behavior", &discovery),
        ("target-base", &from_base),
    ];
    let reported = json!([dependency("fe2o3-amqp", "0.18.4", "MIT/Apache-2.0")]);
    let unreported = json!({
        "base": base,
        "commit": built,
        "crates": [amqp_entry("new", &reported)]
    });
    let checked = tree.check_with(step, &unreported, &inputs);
    checked.names(&format!(
        "{step}: dependency-unreported: serde_amqp 0.13.1: Cargo.lock adds it at {built}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);

    let (_, mut http) = adding(&OPERATIONS[0]);
    http["contract"]["operations"].as_array_mut().unwrap().pop();
    let http_inputs = [("discover-behavior", &http), ("target-base", &from_base)];
    let elsewhere = json!({ "base": built, "commit": built, "crates": [] });
    let checked = tree.check_with(step, &elsewhere, &http_inputs);
    checked.names(&format!(
        "{step}: base-mismatch: the step reports {built} as its start, but the target base is \
         {base}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);

    let extra = json!({
        "base": base,
        "commit": built,
        "crates": [amqp_entry("new", &json!([]))]
    });
    let checked = tree.check_with(step, &extra, &http_inputs);
    checked.names(&format!(
        "{step}: protocol-crate-unneeded: amqp: no discovered operation uses it"
    ));
    checked.names(&format!("{step}: path-not-owned: {AMQP_CRATE}/Cargo.toml"));

    fs::remove_dir_all(work.join(AMQP_CRATE)).unwrap();
    lock(&tree);
    let deleted = commit(&work, "Delete the AMQP crate");
    let from_built = json!(built);
    let gone = json!({
        "base": built,
        "commit": deleted,
        "crates": [amqp_entry("existing", &json!([]))]
    });
    let checked = tree.check_with(
        step,
        &gone,
        &[
            ("discover-behavior", &discovery),
            ("target-base", &from_built),
        ],
    );
    checked.names(&format!(
        "{step}: protocol-crate-unbuilt: {AMQP_CRATE} has no package manifest at {deleted}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
}

/// The step lists one crate for each protocol, every crate it lists is a member of the
/// workspace, as Cargo reports it, at the returned commit, and the repository's dependency
/// policy, run by cargo-deny against the resolved lockfile, passes there: the license a
/// resolved package declares decides, not the one the report gives.
pub(crate) fn protocol_crate_meets_the_workspace_and_the_policy() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-policy");
    let base = workspace(
        &tree,
        &[
            ("fe2o3-amqp", "0.18.4", "MIT OR Apache-2.0"),
            ("copyleft-amqp", "0.1.0", "GPL-3.0-only"),
        ],
    );
    let work = tree.work();
    amqp(&tree, &["fe2o3-amqp = \"0.18.4\""]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    let allowed = json!([dependency("fe2o3-amqp", "0.18.4", "MIT/Apache-2.0")]);
    let crates = json!({ "base": base, "commit": built, "crates": [amqp_entry("new", &allowed)] });
    tree.check_with(step, &crates, &inputs).passes(step);

    let mut twice = crates.clone();
    let mut other = amqp_entry("existing", &json!([]));
    other["crate"] = json!("crates/azure-double-amqp-lite");
    twice["crates"].as_array_mut().unwrap().push(other);
    tree.check_with(step, &twice, &inputs).names(&format!(
        "{step}: protocol-crate-duplicate: amqp: 2 entries"
    ));

    amqp(&tree, &["copyleft-amqp = \"0.1.0\""]);
    lock(&tree);
    let copyleft = commit(&work, "Use a copyleft dependency");
    let claimed = json!([dependency("copyleft-amqp", "0.1.0", "MIT")]);
    let disallowed = json!({
        "base": base,
        "commit": copyleft,
        "crates": [amqp_entry("new", &claimed)]
    });
    let checked = tree.check_with(step, &disallowed, &inputs);
    checked.names(&format!(
        "{step}: dependency-policy: `cargo xtask deny` fails at {copyleft}: error[rejected]: \
         failed to satisfy license requirements"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);

    // Leaving the crate out by changing the manifest fails before Cargo runs.
    git(&work, &["checkout", "--quiet", &built]);
    write(
        &tree,
        "Cargo.toml",
        &format!("{MEMBERS}exclude = [\"{AMQP_CRATE}\"]\n"),
    );
    lock(&tree);
    let excluded = commit(&work, "Leave the AMQP crate out of the workspace");
    // Cargo doesn't resolve an excluded crate's dependencies, so the report lists none.
    let outside = json!({
        "base": base,
        "commit": excluded,
        "crates": [amqp_entry("new", &json!([]))]
    });
    let checked = tree.check_with(step, &outside, &inputs);
    checked.names(&format!(
        "{step}: workspace-manifest-changed: Cargo.toml at {excluded}: `exclude` adds {AMQP_CRATE}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);

    // A workspace that names its members leaves a crate the step doesn't enroll outside.
    git(&work, &["checkout", "--quiet", "--detach", &base]);
    let named = "[workspace]\nresolver = \"3\"\nmembers = [\"crates/azure-double\"]\n";
    write(&tree, "Cargo.toml", named);
    lock(&tree);
    let listed = commit(&work, "Name the workspace's members");
    amqp(&tree, &[]);
    let unenrolled = commit(&work, "Build the AMQP crate outside the workspace");
    let target = json!(listed);
    let outside = json!({
        "base": listed,
        "commit": unenrolled,
        "crates": [amqp_entry("new", &json!([]))]
    });
    let checked = tree.check_with(
        step,
        &outside,
        &[("discover-behavior", &discovery), ("target-base", &target)],
    );
    checked.names(&format!(
        "{step}: protocol-crate-outside-workspace: {AMQP_CRATE} isn't a workspace member at \
         {unenrolled}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
}

/// A crate Cargo enrolls in the workspace because a member depends on it by path is a member,
/// though no `members` pattern names it.
pub(crate) fn protocol_crate_enrolled_by_path_is_a_member() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-implicit");
    workspace(&tree, &[]);
    let work = tree.work();
    write(
        &tree,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/azure-double\"]\n",
    );
    amqp(&tree, &[]);
    package(
        &tree,
        "crates/azure-double",
        "azure-double",
        &["azure-double-amqp = { path = \"../azure-double-amqp\" }"],
    );
    lock(&tree);
    let start = commit(&work, "Serve AMQP from a path dependency");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(start);
    let crates = json!({
        "base": start,
        "commit": start,
        "crates": [amqp_entry("existing", &json!([]))]
    });
    tree.check_with(
        step,
        &crates,
        &[("discover-behavior", &discovery), ("target-base", &target)],
    )
    .passes(step);
}

/// A protocol crate step changes the workspace manifest only to enroll the crates it lists: it
/// may add a listed crate to `members`, but dropping an unrelated member, such as `xtask`, or
/// changing any other workspace setting fails before Cargo runs.
pub(crate) fn protocol_crate_keeps_the_workspace_manifest() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-manifest");
    workspace(&tree, &[]);
    let work = tree.work();
    package(&tree, "xtask", "xtask", &[]);
    let kept = "[workspace]\nresolver = \"3\"\nmembers = [\"crates/azure-double\", \"xtask\"]\n";
    write(&tree, "Cargo.toml", kept);
    lock(&tree);
    let base = commit(&work, "Add xtask");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    let built = |manifest: &str, message: &str| {
        git(&work, &["checkout", "--quiet", "--detach", &base]);
        amqp(&tree, &[]);
        write(&tree, "Cargo.toml", manifest);
        lock(&tree);
        json!({
            "base": base,
            "commit": commit(&work, message),
            "crates": [amqp_entry("new", &json!([]))]
        })
    };

    let enrolled = built(
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/azure-double\", \"xtask\", \
         \"crates/azure-double-amqp\"]\n",
        "Enroll the AMQP crate",
    );
    tree.check_with(step, &enrolled, &inputs).passes(step);

    for (manifest, message) in [
        (
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/azure-double\", \
             \"crates/azure-double-amqp\"]\n",
            "Drop xtask",
        ),
        (
            "[workspace]\nresolver = \"2\"\nmembers = [\"crates/azure-double\", \"xtask\", \
             \"crates/azure-double-amqp\"]\n",
            "Change the resolver",
        ),
    ] {
        let changed = built(manifest, message);
        let checked = tree.check_with(step, &changed, &inputs);
        checked.names(&format!("{step}: workspace-manifest-changed: "));
        assert!(!checked.stderr.contains("cargo"), "{}", checked.stderr);
    }
}

/// A protocol crate step keeps every package Cargo counts as a workspace member at the base,
/// not just every entry of the root manifest: dropping the only path dependency that enrolls a
/// package takes it out of the workspace, though the root manifest and the package stay.
pub(crate) fn protocol_crate_keeps_the_workspace_members() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-members");
    workspace(&tree, &[]);
    let work = tree.work();
    write(
        &tree,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/azure-double\", \
         \"crates/azure-double-amqp\"]\n",
    );
    package(&tree, "support/frames", "frames", &[]);
    amqp(&tree, &["frames = { path = \"../../support/frames\" }"]);
    lock(&tree);
    let base = commit(&work, "Serve AMQP with a path dependency");
    amqp(&tree, &[]);
    lock(&tree);
    let dropped = commit(&work, "Drop the path dependency");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let crates = json!({
        "base": base,
        "commit": dropped,
        "crates": [amqp_entry("existing", &json!([]))]
    });
    let checked = tree.check_with(
        step,
        &crates,
        &[("discover-behavior", &discovery), ("target-base", &target)],
    );
    checked.names(&format!(
        "{step}: workspace-member-dropped: support/frames is a workspace member at {base} but \
         not at {dropped}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
}

/// From contract 39, under the `both` outcome the crates start from the commit the official
/// integration returned, which holds the integration on the target base, so the double builds on
/// it: a report that starts from the target base fails `base-mismatch`, as it passed before.
pub(crate) fn protocol_crates_start_from_the_official_integration() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-integration");
    let base = workspace(&tree, &[]);
    let work = tree.work();
    write(
        &tree,
        "docs/services/emulator.md",
        "# The official emulator\n",
    );
    let integration = commit(&work, "Integrate the official emulator");
    let target = json!(base);
    let official = json!({ "base": base, "commit": integration });
    let (_, mut http) = adding(&OPERATIONS[0]);
    http["contract"]["operations"].as_array_mut().unwrap().pop();
    let inputs = [
        ("discover-behavior", &http),
        ("target-base", &target),
        ("integrate-before-double", &official),
    ];
    let from_target = json!({ "base": base, "commit": base, "crates": [] });
    tree.check_with(step, &from_target, &inputs)
        .names(&format!("{step}: base-mismatch: "));
    let from_integration = json!({ "base": integration, "commit": integration, "crates": [] });
    tree.check_with(step, &from_integration, &inputs)
        .passes(step);
    git(&work, &["checkout", "--quiet", &base]);
    tree.check_under(Some("38"), step, &from_target, &inputs)
        .passes(step);
}

/// Cargo runs only for a commit the check has already found in scope and checked out with
/// nothing uncommitted, from the verified target base: a commit that also changes a file outside
/// the listed crates, or a report that starts elsewhere, never reaches `cargo`. A changed or untracked file in the worktree fails on every path, the
/// all-HTTP one included, and a listed crate must declare the protocol it's listed for.
pub(crate) fn protocol_crate_is_checked_before_cargo_runs() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-order");
    let base = workspace(&tree, &[]);
    let work = tree.work();
    let target = json!(base);
    let (_, discovery) = adding(&OPERATIONS[0]);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    let (_, mut http) = adding(&OPERATIONS[0]);
    http["contract"]["operations"].as_array_mut().unwrap().pop();
    let http_inputs = [("discover-behavior", &http), ("target-base", &target)];
    let unchanged = json!({ "base": base, "commit": base, "crates": [] });

    write(&tree, "crates/azure-double/src/lib.rs", "//! Changed.\n");
    tree.check_with(step, &unchanged, &http_inputs)
        .names(&format!("{step}: worktree-unchecked: "));
    git(&work, &["checkout", "--quiet", "--", "."]);
    write(&tree, "notes.txt", "Left behind.\n");
    tree.check_with(step, &unchanged, &http_inputs)
        .names(&format!("{step}: worktree-unchecked: "));
    fs::remove_file(work.join("notes.txt")).unwrap();
    tree.check_with(step, &unchanged, &http_inputs).passes(step);

    amqp(&tree, &[]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let crates = json!({
        "base": base,
        "commit": built,
        "crates": [amqp_entry("new", &json!([]))]
    });
    write(&tree, &format!("{AMQP_CRATE}/notes.txt"), "Left behind.\n");
    tree.check_with(step, &crates, &inputs)
        .names(&format!("{step}: worktree-unchecked: "));
    fs::remove_file(work.join(AMQP_CRATE).join("notes.txt")).unwrap();

    write(&tree, "crates/azure-double/build.rs", "fn main() {}\n");
    let reached = commit(&work, "Also add a build script to the service");
    let calls = stand_in::cargo_calls(&tree).len();
    let mut outside = crates.clone();
    outside["commit"] = json!(reached);
    let checked = tree.check_with(step, &outside, &inputs);
    checked.names(&format!(
        "{step}: path-not-owned: crates/azure-double/build.rs"
    ));
    assert_eq!(
        stand_in::cargo_calls(&tree)[calls..],
        [] as [String; 0],
        "{}",
        checked.stderr
    );

    git(&work, &["checkout", "--quiet", &base]);
    let unrelated = json!({
        "base": base,
        "commit": base,
        "crates": [{
            "protocol": "amqp",
            "crate": "crates/azure-double",
            "origin": "existing",
            "contract": OPERATIONS[0].contract,
            "dependencies": []
        }]
    });
    tree.check_with(step, &unrelated, &inputs).names(&format!(
        "{step}: protocol-crate-unrelated: crates/azure-double doesn't declare `protocol = \
         \"amqp\"`"
    ));

    // A report that starts somewhere other than the target base never reaches Cargo, even when
    // the start it reports holds a crate for the protocol that reuse would read.
    amqp(&tree, &[]);
    lock(&tree);
    let served = commit(&work, "Build the AMQP crate");
    let second = "crates/azure-double-amqp-lite";
    package(&tree, second, "azure-double-amqp-lite", &[]);
    lock(&tree);
    let again = commit(&work, "Build a second crate");
    let mut entry = amqp_entry("new", &json!([]));
    entry["crate"] = json!(second);
    let moved = json!({ "base": served, "commit": again, "crates": [entry] });
    let calls = stand_in::cargo_calls(&tree).len();
    let checked = tree.check_with(step, &moved, &inputs);
    checked.names(&format!(
        "{step}: base-mismatch: the step reports {served} as its start, but the target base is \
         {base}"
    ));
    assert_eq!(
        stand_in::cargo_calls(&tree)[calls..],
        [] as [String; 0],
        "{}",
        checked.stderr
    );
}

/// A report that is otherwise in order never reaches Cargo with a protocol listed twice, nor
/// when the schema rejects it.
pub(crate) fn defective_protocol_crate_report_never_runs_cargo() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-defective");
    let base = workspace(&tree, &[]);
    let work = tree.work();
    let target = json!(base);
    let (_, discovery) = adding(&OPERATIONS[0]);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    amqp(&tree, &[]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let crates = json!({
        "base": base,
        "commit": built,
        "crates": [amqp_entry("new", &json!([]))]
    });
    tree.check_with(step, &crates, &inputs).passes(step);
    let mut twice = crates.clone();
    twice["crates"]
        .as_array_mut()
        .unwrap()
        .push(amqp_entry("new", &json!([])));
    let mut invalid = crates.clone();
    invalid["crates"][0]["contract"] = json!("https://");
    for (report, expected) in [
        (&twice, "protocol-crate-duplicate: amqp: 2 entries"),
        (&invalid, "schema-invalid: /crates/0/contract"),
    ] {
        let calls = stand_in::cargo_calls(&tree).len();
        let checked = tree.check_with(step, report, &inputs);
        checked.names(&format!("{step}: {expected}"));
        assert_eq!(
            stand_in::cargo_calls(&tree)[calls..],
            [] as [String; 0],
            "{}",
            checked.stderr
        );
    }
}

/// `--draft` on the protocol crates step runs the checks that read only Git and stops before
/// Cargo, listing the crate build as skipped.
pub(crate) fn draft_check_runs_the_git_checks_and_skips_cargo() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-draft");
    let base = workspace(&tree, &[]);
    let work = tree.work();
    let target = json!(base);
    let (_, discovery) = adding(&OPERATIONS[0]);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    amqp(&tree, &[]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let moved = json!({
        "base": built,
        "commit": built,
        "crates": [amqp_entry("new", &json!([]))]
    });
    let calls = stand_in::cargo_calls(&tree).len();
    let draft = tree.check_draft("20", step, &moved, &inputs);
    draft.names(&format!(
        "{step}: base-mismatch: the step reports {built} as its start"
    ));
    assert!(
        draft
            .stdout
            .lines()
            .any(|line| line.starts_with(&format!("{step}: skipped: crates-built: "))),
        "{}",
        draft.stdout
    );
    assert_eq!(
        stand_in::cargo_calls(&tree)[calls..],
        [] as [String; 0],
        "{}",
        draft.stderr
    );
}

/// `path` made absolute, with every link resolved and without the verbatim prefix Windows adds,
/// as a process sees its working directory.
fn plain(path: &Path) -> PathBuf {
    let path = fs::canonicalize(path).unwrap();
    PathBuf::from(
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_owned(),
    )
}

/// The toolchain the repository pins in `rust-toolchain.toml`.
fn pinned_toolchain() -> String {
    let pin: toml::Table = fs::read_to_string(repo().join("rust-toolchain.toml"))
        .unwrap()
        .parse()
        .unwrap();
    pin["toolchain"]["channel"].as_str().unwrap().to_owned()
}

/// Cargo inspects a copy of the returned commit, never the service worktree, and reads `.cargo`
/// configuration from every folder above the one it runs in, so it runs in no folder of the
/// service worktree or of the checkout the checker was built from, and a configuration that
/// breaks every Cargo command, ignored by Git in the worktree, changes nothing. Outside the
/// checkout, rustup would pick its default toolchain, so every Cargo command runs on the
/// toolchain the checkout pins, whatever toolchain the environment selects.
pub(crate) fn protocol_crate_is_inspected_in_isolation() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-isolated");
    let base = workspace(&tree, &[("fe2o3-amqp", "0.18.4", "MIT OR Apache-2.0")]);
    let work = tree.work();
    amqp(&tree, &["fe2o3-amqp = \"0.18.4\""]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    let reported = json!([dependency("fe2o3-amqp", "0.18.4", "MIT/Apache-2.0")]);
    let crates = json!({ "base": base, "commit": built, "crates": [amqp_entry("new", &reported)] });
    fs::write(work.join(".git/info/exclude"), ".cargo/config\n").unwrap();
    write(&tree, ".cargo/config", "this isn't TOML\n");
    let pinned = pinned_toolchain();
    tree.set_env("RUSTUP_TOOLCHAIN", format!("{pinned}-unpinned"));
    let calls = stand_in::cargo_calls(&tree).len();
    tree.check_with(step, &crates, &inputs).passes(step);
    let checkouts = [plain(&repo()), plain(&work)];
    let ran = stand_in::cargo_calls(&tree)[calls..].to_vec();
    assert_ne!(ran, [] as [String; 0]);
    for call in &ran {
        let (_, directory) = call.rsplit_once(" in ").unwrap();
        assert!(
            !checkouts
                .iter()
                .any(|checkout| Path::new(directory).starts_with(checkout)),
            "{call}"
        );
    }
    let toolchains = stand_in::cargo_toolchains(&tree)[calls..].to_vec();
    assert_eq!(toolchains, vec![pinned; ran.len()], "{ran:?}");
}

/// The copies Cargo inspects go under the system's temporary directory, so a temporary directory
/// inside the service worktree, named directly or through a link, or inside the checkout the
/// checker was built from, would have Cargo read that checkout's `.cargo` configuration. The
/// check refuses it before Cargo runs and says how to move it.
pub(crate) fn protocol_crate_scratch_stays_outside_checkouts() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-scratch");
    let base = workspace(&tree, &[]);
    let work = tree.work();
    amqp(&tree, &[]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    let crates =
        json!({ "base": base, "commit": built, "crates": [amqp_entry("new", &json!([]))] });
    fs::write(work.join(".git/info/exclude"), "tmp/\n").unwrap();
    let inside = work.join("tmp");
    fs::create_dir_all(&inside).unwrap();
    let link = linked(&tree.root.join("linked-tmp"), &inside)
        .into_iter()
        .map(|link| (link, work.clone()));
    let temporaries = [(inside.clone(), work.clone()), (repo(), repo())]
        .into_iter()
        .chain(link);
    for (temporary, checkout) in temporaries {
        for name in ["TMPDIR", "TMP", "TEMP"] {
            tree.set_env(name, &temporary);
        }
        let calls = stand_in::cargo_calls(&tree).len();
        let checked = tree.check_with(step, &crates, &inputs);
        checked.names(&format!(
            "{step}: scratch-inside-checkout: the temporary directory {} is inside the checkout \
             {}",
            plain(&temporary).display(),
            plain(&checkout).display()
        ));
        assert_eq!(
            stand_in::cargo_calls(&tree)[calls..],
            [] as [String; 0],
            "{}",
            checked.stderr
        );
    }
}

/// The check creates a new directory of its own for the copies under the temporary directory,
/// so a path already there under the name it might use, linked into the service worktree, is
/// never used: Cargo runs inside neither checkout, nothing lands in the linked folder, and the
/// check removes what it created.
pub(crate) fn protocol_crate_scratch_is_never_a_planted_path() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-planted");
    let base = workspace(&tree, &[("fe2o3-amqp", "0.18.4", "MIT OR Apache-2.0")]);
    let work = tree.work();
    amqp(&tree, &["fe2o3-amqp = \"0.18.4\""]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];
    let reported = json!([dependency("fe2o3-amqp", "0.18.4", "MIT/Apache-2.0")]);
    let crates = json!({ "base": base, "commit": built, "crates": [amqp_entry("new", &reported)] });
    fs::write(work.join(".git/info/exclude"), "planted/\n").unwrap();
    let planted = work.join("planted");
    fs::create_dir_all(&planted).unwrap();
    let temporary = tree.root.join("tmp");
    fs::create_dir_all(&temporary).unwrap();
    let links = linked(&temporary.join("factory-protocol-crates"), &planted);
    for name in ["TMPDIR", "TMP", "TEMP"] {
        tree.set_env(name, &temporary);
    }
    let calls = stand_in::cargo_calls(&tree).len();
    tree.check_with(step, &crates, &inputs).passes(step);
    let checkouts = [plain(&repo()), plain(&work)];
    let ran = stand_in::cargo_calls(&tree)[calls..].to_vec();
    assert_ne!(ran, [] as [String; 0]);
    for call in &ran {
        let (_, directory) = call.rsplit_once(" in ").unwrap();
        assert!(
            !checkouts
                .iter()
                .any(|checkout| Path::new(directory).starts_with(checkout)),
            "{call}"
        );
    }
    assert_eq!(fs::read_dir(&planted).unwrap().count(), 0);
    let mut left: Vec<PathBuf> = fs::read_dir(&temporary)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    left.sort();
    assert_eq!(left, links);
}

/// Cargo never runs for a listed crate that doesn't declare its protocol at the returned
/// commit or has no manifest there, a run that builds a second crate for a protocol the
/// workspace already serves is sent back to reuse it, and a run whose operations all use HTTP
/// returns the base unchanged.
pub(crate) fn protocol_crate_is_declared_reused_and_needed() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-declared");
    let base = workspace(&tree, &[]);
    let work = tree.work();
    let target = json!(base);
    let (_, discovery) = adding(&OPERATIONS[0]);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];

    package(&tree, AMQP_CRATE, "azure-double-amqp", &[]);
    lock(&tree);
    let undeclared = commit(&work, "Build a crate that doesn't declare its protocol");
    let calls = stand_in::cargo_calls(&tree).len();
    let crates = json!({
        "base": base,
        "commit": undeclared,
        "crates": [amqp_entry("new", &json!([]))]
    });
    let checked = tree.check_with(step, &crates, &inputs);
    checked.names(&format!(
        "{step}: protocol-crate-unrelated: {AMQP_CRATE} doesn't declare `protocol = \"amqp\"`"
    ));
    assert_eq!(
        stand_in::cargo_calls(&tree)[calls..],
        [] as [String; 0],
        "{}",
        checked.stderr
    );

    git(&work, &["checkout", "--quiet", &base]);
    write(
        &tree,
        &format!("{AMQP_CRATE}/README.md"),
        "Not built yet.\n",
    );
    let unbuilt = commit(&work, "Start the AMQP crate without a manifest");
    let calls = stand_in::cargo_calls(&tree).len();
    let mut empty = crates.clone();
    empty["commit"] = json!(unbuilt);
    let checked = tree.check_with(step, &empty, &inputs);
    checked.names(&format!(
        "{step}: protocol-crate-unbuilt: {AMQP_CRATE} has no package manifest at {unbuilt}"
    ));
    assert_eq!(
        stand_in::cargo_calls(&tree)[calls..],
        [] as [String; 0],
        "{}",
        checked.stderr
    );

    git(&work, &["checkout", "--quiet", &base]);
    amqp(&tree, &[]);
    lock(&tree);
    let served = commit(&work, "Build the AMQP crate");
    let second = "crates/azure-double-amqp-lite";
    package(&tree, second, "azure-double-amqp-lite", &[]);
    let manifest = work.join(second).join("Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("\n[package.metadata.azure-double]\nprotocol = \"amqp\"\n");
    fs::write(manifest, text).unwrap();
    lock(&tree);
    let again = commit(&work, "Build a second AMQP crate");
    let mut entry = amqp_entry("new", &json!([]));
    entry["crate"] = json!(second);
    let from_served = json!(served);
    let duplicate = json!({ "base": served, "commit": again, "crates": [entry] });
    tree.check_with(
        step,
        &duplicate,
        &[
            ("discover-behavior", &discovery),
            ("target-base", &from_served),
        ],
    )
    .names(&format!(
        "{step}: protocol-crate-reuse: amqp: {AMQP_CRATE} already serves it at {served}; list \
         it as `existing` instead of building {second}"
    ));

    git(&work, &["checkout", "--quiet", &base]);
    write(
        &tree,
        "Cargo.toml",
        &format!("{MEMBERS}# Only the manifest changes.\n"),
    );
    let touched = commit(&work, "Change only the workspace manifest");
    let (_, mut http) = adding(&OPERATIONS[0]);
    http["contract"]["operations"].as_array_mut().unwrap().pop();
    let changed = json!({ "base": base, "commit": touched, "crates": [] });
    let checked = tree.check_with(
        step,
        &changed,
        &[("discover-behavior", &http), ("target-base", &target)],
    );
    checked.names(&format!(
        "{step}: commit-changed: no protocol the discovered operations use needs a crate, so return \
         the base {base} as `commit`, not {touched}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
}

/// The returned workspace holds exactly one crate for each needed protocol: a second crate for
/// the same protocol that Cargo enrolls as a path dependency of the listed one fails, though
/// its files sit inside the listed crate's directory and the report names only one crate.
pub(crate) fn protocol_crate_is_the_only_member_for_its_protocol() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-unique");
    let base = workspace(&tree, &[]);
    let work = tree.work();
    let nested = format!("{AMQP_CRATE}/inner");
    package(&tree, &nested, "azure-double-amqp-inner", &[]);
    let manifest = work.join(&nested).join("Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("\n[package.metadata.azure-double]\nprotocol = \"amqp\"\n");
    fs::write(manifest, text).unwrap();
    amqp(&tree, &["azure-double-amqp-inner = { path = \"inner\" }"]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate with a second one inside it");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let crates = json!({
        "base": base,
        "commit": built,
        "crates": [amqp_entry("new", &json!([]))]
    });
    let checked = tree.check_with(
        step,
        &crates,
        &[("discover-behavior", &discovery), ("target-base", &target)],
    );
    checked.names(&format!(
        "{step}: protocol-crate-duplicate-member: amqp: {AMQP_CRATE}, {nested} serve it at \
         {built}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
}

/// Only a shared crate of the workspace makes a run reuse it: a standalone example outside
/// `crates/` that declares the protocol doesn't stop a new shared crate, while a workspace
/// member under `crates/` that serves it still does.
pub(crate) fn protocol_crate_reuse_counts_shared_crates_only() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-eligible");
    workspace(&tree, &[]);
    let work = tree.work();
    let example = "examples/amqp-demo";
    package(&tree, example, "amqp-demo", &[]);
    let manifest = work.join(example).join("Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("\n[package.metadata.azure-double]\nprotocol = \"amqp\"\n\n[workspace]\n");
    fs::write(manifest, text).unwrap();
    let base = commit(&work, "Add a standalone AMQP example");
    amqp(&tree, &[]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let crates = json!({
        "base": base,
        "commit": built,
        "crates": [amqp_entry("new", &json!([]))]
    });
    tree.check_with(
        step,
        &crates,
        &[("discover-behavior", &discovery), ("target-base", &target)],
    )
    .passes(step);

    let second = "crates/azure-double-amqp-lite";
    package(&tree, second, "azure-double-amqp-lite", &[]);
    let manifest = work.join(second).join("Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("\n[package.metadata.azure-double]\nprotocol = \"amqp\"\n");
    fs::write(manifest, text).unwrap();
    lock(&tree);
    let again = commit(&work, "Build a second AMQP crate");
    let mut entry = amqp_entry("new", &json!([]));
    entry["crate"] = json!(second);
    let from_built = json!(built);
    tree.check_with(
        step,
        &json!({ "base": built, "commit": again, "crates": [entry] }),
        &[
            ("discover-behavior", &discovery),
            ("target-base", &from_built),
        ],
    )
    .names(&format!(
        "{step}: protocol-crate-reuse: amqp: {AMQP_CRATE} already serves it at {built}"
    ));
}

/// The workspace's own crate for a protocol is the one to reuse: a report can't list a package
/// the base workspace excludes that declares the same protocol, and swap the workspace's
/// `exclude` so that package becomes the member, while listing the member itself passes.
pub(crate) fn protocol_crate_reuses_the_workspace_member() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-member");
    workspace(&tree, &[]);
    let work = tree.work();
    amqp(&tree, &[]);
    let outside = "crates/amqp-old";
    package(&tree, outside, "amqp-old", &[]);
    let manifest = work.join(outside).join("Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("\n[package.metadata.azure-double]\nprotocol = \"amqp\"\n");
    fs::write(manifest, text).unwrap();
    write(
        &tree,
        "Cargo.toml",
        &format!("{MEMBERS}exclude = [\"{outside}\"]\n"),
    );
    lock(&tree);
    let base = commit(&work, "Build the AMQP crate beside an excluded one");
    let (_, discovery) = adding(&OPERATIONS[0]);
    let target = json!(base);
    let inputs = [("discover-behavior", &discovery), ("target-base", &target)];

    let member = json!({
        "base": base,
        "commit": base,
        "crates": [amqp_entry("existing", &json!([]))]
    });
    tree.check_with(step, &member, &inputs).passes(step);

    write(
        &tree,
        "Cargo.toml",
        &format!("{MEMBERS}exclude = [\"{AMQP_CRATE}\"]\n"),
    );
    lock(&tree);
    let swapped = commit(&work, "Swap the workspace's AMQP crate");
    let mut entry = amqp_entry("existing", &json!([]));
    entry["crate"] = json!(outside);
    let checked = tree.check_with(
        step,
        &json!({ "base": base, "commit": swapped, "crates": [entry.clone()] }),
        &inputs,
    );
    checked.names(&format!(
        "{step}: workspace-manifest-changed: Cargo.toml at {swapped}: `exclude` adds \
         {AMQP_CRATE};"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);

    // Listing the excluded package without touching the manifest is sent back to reuse the
    // member.
    git(&work, &["checkout", "--quiet", "--detach", &base]);
    let checked = tree.check_with(
        step,
        &json!({ "base": base, "commit": base, "crates": [entry] }),
        &inputs,
    );
    checked.names(&format!(
        "{step}: protocol-crate-reuse: amqp: {AMQP_CRATE} already serves it at {base}; list it \
         as `existing` instead of listing {outside}"
    ));
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
}

/// A transport an analyzed client lists that no scope operation uses is left out with a reason,
/// and an operation over a protocol with no public contract fails.
pub(crate) fn left_out_protocol_has_a_reason() {
    let tree = Tree::new("protocols-left-out");
    for operation in &OPERATIONS {
        let (mut scope, mut discovery) = adding(operation);
        scope["operations"].as_array_mut().unwrap().pop();
        let check = |discovery: &Value| {
            tree.check_with("discover-behavior", discovery, &[("select-scope", &scope)])
        };
        check(&discovery).names(&format!(
            "discover-behavior: protocol-unexplained: {} on the data plane, version {}, port {}: \
             no scope operation uses it",
            operation.protocol, operation.speaks, operation.port
        ));
        tree.check_under(
            Some("15"),
            "discover-behavior",
            &discovery,
            &[("select-scope", &scope)],
        )
        .passes("discover-behavior");
        discovery["left_out"] = json!([{
            "protocol": operation.protocol,
            "plane": "data",
            "version": operation.speaks,
            "ports": [operation.port + 1],
            "reason": "The use case reads and writes through the control plane only.",
            "sources": [operation.contract]
        }]);
        check(&discovery).names(&format!(
            "discover-behavior: left-out-unknown: {} on the data plane, version {}, port {}: no \
             analyzed client lists this variant",
            operation.protocol,
            operation.speaks,
            operation.port + 1
        ));
        discovery["left_out"][0]["ports"] = json!([operation.port]);
        check(&discovery).passes("discover-behavior");
    }
}

/// An operation another service provides is served there, so a transport only such an operation
/// uses still needs a reason under `left_out`.
pub(crate) fn delegated_operation_serves_no_transport() {
    let tree = Tree::new("protocols-delegated");
    let operation = &OPERATIONS[0];
    let (mut scope, mut discovery) = adding(operation);
    let own = scope["operations"].as_array_mut().unwrap().pop().unwrap();
    scope["operations"].as_array_mut().unwrap().push(json!({
        "name": own["name"],
        "protocol": operation.protocol,
        "plane": "data",
        "api_version": "none",
        "provided_by": "azure-devops",
        "source": own["source"]
    }));
    discovery["external_operations"] = json!([{
        "name": own["name"],
        "protocol": operation.protocol,
        "provided_by": "azure-devops",
        "sources": [CALLER]
    }]);
    let check = |discovery: &Value| {
        tree.check_with("discover-behavior", discovery, &[("select-scope", &scope)])
    };
    check(&discovery).names(&format!(
        "discover-behavior: protocol-unexplained: {} on the data plane, version {}, port {}: no \
         scope operation uses it",
        operation.protocol, operation.speaks, operation.port
    ));
    discovery["left_out"] = json!([{
        "protocol": operation.protocol,
        "plane": "data",
        "version": operation.speaks,
        "ports": [operation.port],
        "reason": "Azure DevOps answers this operation, not this service.",
        "sources": [operation.contract]
    }]);
    check(&discovery).passes("discover-behavior");
}

/// Each transport variant is selected or left out on its own: native AMQP and AMQP over
/// web sockets on the same plane need their own reasons, and an operation can't leave out every
/// variant of its protocol.
pub(crate) fn each_transport_variant_is_left_out_on_its_own() {
    let tree = Tree::new("protocols-variants");
    let operation = &OPERATIONS[0];
    let (scope, mut discovery) = adding(operation);
    let transports = discovery["clients"][1]["transports"]
        .as_array_mut()
        .unwrap();
    let mut websockets = transports[0].clone();
    websockets["ports"] = json!([443]);
    websockets["default"] = json!(false);
    websockets["switch"] = json!("transport_type=TransportType.AmqpOverWebsocket");
    transports.push(websockets);
    let native = json!({
        "protocol": "amqp",
        "plane": "data",
        "version": "1.0",
        "ports": [5671],
        "reason": "The use case reads and writes through the control plane only.",
        "sources": [operation.contract]
    });
    let mut over_websockets = native.clone();
    over_websockets["ports"] = json!([443]);
    over_websockets["reason"] = json!("The emulator serves native AMQP, the client's default.");

    let mut unused = scope.clone();
    unused["operations"].as_array_mut().unwrap().pop();
    let check = |discovery: &Value, scope: &Value| {
        tree.check_with("discover-behavior", discovery, &[("select-scope", scope)])
    };
    let mut one = discovery.clone();
    one["left_out"] = json!([native]);
    let checked = check(&one, &unused);
    checked.names(
        "discover-behavior: protocol-unexplained: amqp on the data plane, version 1.0, port 443",
    );
    assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
    let mut both = discovery.clone();
    both["left_out"] = json!([native, over_websockets]);
    check(&both, &unused).passes("discover-behavior");

    let mut served = discovery.clone();
    served["left_out"] = json!([over_websockets]);
    check(&served, &scope).passes("discover-behavior");
    check(&both, &scope).names(&format!(
        "discover-behavior: transport-unselected: {}: `left_out` leaves out every amqp transport",
        operation.name
    ));
}

/// The crate step receives the scope and builds each crate from the public contract the scope
/// gives for its protocol: when discovery recorded the transport's contract as `unknown`, a
/// crate that follows `unknown` or another URL is sent back, and one that follows the scope's
/// contract passes. From contract 16 the step's check needs the scope; a run under contract 15
/// keeps the discovery value.
pub(crate) fn protocol_crate_follows_the_scope_contract() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-scope-contract");
    let base = workspace(&tree, &[("fe2o3-amqp", "0.18.4", "MIT OR Apache-2.0")]);
    let work = tree.work();
    amqp(&tree, &["fe2o3-amqp = \"0.18.4\""]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (scope, mut discovery) = adding(&OPERATIONS[0]);
    discovery["clients"][1]["transports"][0]["contract"] = json!("unknown");
    let target = json!(base);
    let inputs = [
        ("discover-behavior", &discovery),
        ("select-scope", &scope),
        ("target-base", &target),
    ];
    let reported = json!([dependency("fe2o3-amqp", "0.18.4", "MIT/Apache-2.0")]);
    let crates = json!({ "base": base, "commit": built, "crates": [amqp_entry("new", &reported)] });
    tree.check_with(step, &crates, &inputs).passes(step);
    for contract in ["unknown", "https://example.com/another-amqp-contract"] {
        let mut other = crates.clone();
        other["crates"][0]["contract"] = json!(contract);
        let checked = tree.check_with(step, &other, &inputs);
        checked.names(&format!(
            "{step}: protocol-crate-contract: amqp: {AMQP_CRATE} follows {contract}; build it \
             from the public contract the scope gives for amqp, {}",
            OPERATIONS[0].contract
        ));
        assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
        tree.check_under(Some("15"), step, &other, &inputs)
            .passes(step);
    }
    tree.check_lacking(Some("16"), step, &crates, &inputs, &["select-scope"])
        .names(&format!("{step}: input-missing: select-scope"));
    tree.check_lacking(Some("15"), step, &crates, &inputs, &["select-scope"])
        .passes(step);
}

/// When every scope operation in a protocol sets `served_in` to a file outside the emulator's
/// server, as a portal page answers the Azure DevOps extension SDK's XDM messages between browser
/// frames, the step needs no crate for it: an unchanged base with no crate passes, and a crate
/// listed for it is unneeded. Another service's `provided_by` operation in the protocol needs no
/// `served_in`. Without `served_in` on every answered operation the server speaks the protocol,
/// so the same report misses its crate, and a `served_in` that isn't a file at the base outside
/// `crates/` is unresolved. Scope gives `served_in` only for an operation outside HTTP.
pub(crate) fn protocol_served_outside_the_server_needs_no_crate() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-served-outside");
    workspace(&tree, &[]);
    write(&tree, "portal/pages/devops.js", "// Answers XDM.\n");
    let base = commit(&tree.work(), "Portal");
    let (mut scope, mut discovery) = adding(&XDM);
    discovery["clients"][1]["transports"][0]["ports"] = json!([]);
    let wire = scope.clone();
    let operations = scope["operations"].as_array_mut().unwrap();
    let xdm = operations.len() - 1;
    operations.last_mut().unwrap()["served_in"] = json!("portal/pages/devops.js");
    let mut provided = operations.last().unwrap().clone();
    provided["name"] = json!("getHost");
    provided["provided_by"] = json!("Azure DevOps");
    provided.as_object_mut().unwrap().remove("served_in");
    operations.push(provided);
    let mut partly = scope.clone();
    let mut second = partly["operations"][0].clone();
    second["name"] = json!("getConfiguration");
    second["protocol"] = json!("xdm");
    partly["operations"].as_array_mut().unwrap().push(second);
    tree.check("select-scope", &scope).passes("select-scope");
    let mut http = scope.clone();
    http["operations"][0]["served_in"] = json!("portal/pages/devops.js");
    tree.check("select-scope", &http)
        .names("select-scope: schema-invalid: /operations/0");
    let target = json!(base);
    let unchanged = json!({ "base": base, "commit": base, "crates": [] });
    let with = |scope: &Value| -> Vec<(&str, Value)> {
        vec![
            ("discover-behavior", discovery.clone()),
            ("select-scope", scope.clone()),
            ("target-base", target.clone()),
        ]
    };
    let inputs = with(&scope);
    let inputs: Vec<(&str, &Value)> = inputs.iter().map(|(name, value)| (*name, value)).collect();
    tree.check_with(step, &unchanged, &inputs).passes(step);

    let entry = json!({
        "protocol": "xdm",
        "crate": "crates/azure-double-xdm",
        "origin": "new",
        "contract": XDM.contract,
        "dependencies": []
    });
    let listed = json!({ "base": base, "commit": base, "crates": [entry] });
    tree.check_with(step, &listed, &inputs).names(&format!(
        "{step}: protocol-crate-unneeded: xdm: every scope operation in it sets `served_in`, so a \
         file outside the emulator's server answers it; list only the crates for the protocols \
         other than HTTP that discovery found and the server speaks"
    ));

    for missing in [&wire, &partly] {
        let inputs = with(missing);
        let inputs: Vec<(&str, &Value)> =
            inputs.iter().map(|(name, value)| (*name, value)).collect();
        tree.check_with(step, &unchanged, &inputs)
            .names(&format!("{step}: protocol-crate-missing: xdm"));
    }

    for path in [
        "portal/pages/missing.js",
        "portal/pages",
        "crates/azure-double/Cargo.toml",
        "./crates/azure-double/Cargo.toml",
        "portal/../crates/azure-double/Cargo.toml",
    ] {
        let mut unresolved = scope.clone();
        unresolved["operations"][xdm]["served_in"] = json!(path);
        let inputs = with(&unresolved);
        let inputs: Vec<(&str, &Value)> =
            inputs.iter().map(|(name, value)| (*name, value)).collect();
        tree.check_with(step, &unchanged, &inputs).names(&format!(
            "{step}: served-in-unresolved: {path} isn't a file at {base} outside `crates/`"
        ));
    }
}

/// When the scope gives two operations in one protocol their own public contracts, the crate
/// accounts for both: from contract 16 a report that names both passes, and one that leaves one
/// out or names one the scope doesn't give is sent back. Contract 15 keeps the single URL.
pub(crate) fn protocol_crate_follows_every_scope_contract() {
    let step = "build-protocol-crates";
    let tree = Tree::new("protocols-crate-scope-contracts");
    let base = workspace(&tree, &[("fe2o3-amqp", "0.18.4", "MIT OR Apache-2.0")]);
    let work = tree.work();
    amqp(&tree, &["fe2o3-amqp = \"0.18.4\""]);
    lock(&tree);
    let built = commit(&work, "Build the AMQP crate");
    let (mut scope, discovery) = adding(&OPERATIONS[0]);
    let first = OPERATIONS[0].contract;
    let second = "https://example.com/amqp-management-contract";
    let mut management = scope["operations"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    management["name"] = json!("management");
    management["contract"] = json!(second);
    scope["operations"].as_array_mut().unwrap().push(management);
    let target = json!(base);
    let inputs = [
        ("discover-behavior", &discovery),
        ("select-scope", &scope),
        ("target-base", &target),
    ];
    let reported = json!([dependency("fe2o3-amqp", "0.18.4", "MIT/Apache-2.0")]);
    let report = |contracts: Option<Value>| {
        let mut entry = amqp_entry("new", &reported);
        entry["contract"] = json!(first);
        if let Some(contracts) = contracts {
            entry["contracts"] = contracts;
        }
        json!({ "base": base, "commit": built, "crates": [entry] })
    };
    let extra = "https://example.com/another-amqp-contract";
    let mut wanted = [first, second];
    wanted.sort_unstable();
    tree.check_with(step, &report(Some(json!([first, second]))), &inputs)
        .passes(step);
    let mut over = [first, second, extra];
    over.sort_unstable();
    for (contracts, follows) in [
        (None, first.to_owned()),
        (Some(json!([first, second, extra])), over.join(" and ")),
    ] {
        let checked = tree.check_with(step, &report(contracts), &inputs);
        checked.names(&format!(
            "{step}: protocol-crate-contract: amqp: {AMQP_CRATE} follows {follows}; build it \
             from the public contract the scope gives for amqp, {}",
            wanted.join(" and ")
        ));
        assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
    }
    tree.check_under(Some("15"), step, &report(None), &inputs)
        .passes(step);
}

/// Scope gives a protocol's public contract as an https:// URL with a host.
pub(crate) fn scope_contract_names_a_host() {
    let tree = Tree::new("protocols-scope-contract");
    let (scope, _) = adding(&OPERATIONS[0]);
    for (contract, valid) in [(OPERATIONS[0].contract, true), ("https://", false)] {
        let mut named = scope.clone();
        let last = named["operations"].as_array().unwrap().len() - 1;
        named["operations"][last]["contract"] = json!(contract);
        let checked = tree.check("select-scope", &named);
        if valid {
            checked.passes("select-scope");
        } else {
            checked.names(&format!(
                "select-scope: schema-invalid: /operations/{last}/contract"
            ));
        }
    }
}

/// Scope selection, not discovery, rejects an operation the service answers over a protocol with
/// no public contract, so the run returns to scope with the diagnostic and proceeds once scope
/// selects the client's documented alternative.
pub(crate) fn protocol_without_a_contract_returns_to_scope() {
    let tree = Tree::new("protocols-contract");
    for operation in &OPERATIONS {
        let (mut scope, discovery) = adding(operation);
        let added = scope["operations"].as_array_mut().unwrap().pop().unwrap();
        let mut unknown = added.clone();
        unknown.as_object_mut().unwrap().remove("contract");
        scope["operations"].as_array_mut().unwrap().push(unknown);
        let checked = tree.check("select-scope", &scope);
        checked.names(&format!(
            "select-scope: protocol-contract-unknown: {}: {} on the data plane names no public \
             contract",
            operation.name, operation.protocol
        ));
        assert_eq!(checked.stderr.lines().count(), 1, "{}", checked.stderr);
        tree.check_under(Some("15"), "select-scope", &scope, &[])
            .passes("select-scope");

        let (mut alternative, mut discovery_of_it) = adding(operation);
        alternative["operations"].as_array_mut().unwrap().pop();
        discovery_of_it["left_out"] = json!([{
            "protocol": operation.protocol,
            "plane": "data",
            "version": operation.speaks,
            "ports": [operation.port],
            "reason": "The protocol publishes no contract, so the client's documented HTTP alternative is used.",
            "sources": [operation.contract]
        }]);
        tree.check("select-scope", &alternative)
            .passes("select-scope");
        tree.check_with(
            "discover-behavior",
            &discovery_of_it,
            &[("select-scope", &alternative)],
        )
        .passes("discover-behavior");

        let mut unpublished = discovery.clone();
        unpublished["clients"][1]["transports"][0]["contract"] = json!("unknown");
        tree.check_with(
            "discover-behavior",
            &unpublished,
            &[("select-scope", &scope)],
        )
        .passes("discover-behavior");
    }
}

/// A coverage matrix for a service that speaks a protocol other than HTTP has one table per
/// protocol, each named, and a matrix for HTTP alone stays one table.
pub(crate) fn matrix_is_organized_by_protocol() {
    let tree = Tree::new("protocols-matrix");
    let (code, http) = crate::docs::generated_under(&tree, "16", &[]);
    assert_eq!(code, Some(0), "{http}");
    assert!(!http.contains("Over `"), "{http}");
    for operation in &OPERATIONS {
        let (scope, discovery) = adding(operation);
        let mut scenarios = fixture("write-and-validate-scenarios");
        scenarios["unsupported"] = json!([{
            "item": operation.name,
            "reason": "No use case sends it in this build.",
            "sources": [operation.contract]
        }]);
        let (code, matrix) = crate::docs::generated_under(
            &tree,
            "16",
            &[
                ("select-scope", &scope),
                ("discover-behavior", &discovery),
                ("write-and-validate-scenarios", &scenarios),
            ],
        );
        assert_eq!(code, Some(0), "{matrix}");
        let named = format!("Over `{}`:", operation.protocol);
        let over = matrix
            .find(&named)
            .unwrap_or_else(|| panic!("{named}\n{matrix}"));
        let http = matrix
            .find("Over `http`:")
            .unwrap_or_else(|| panic!("{matrix}"));
        let row = format!("| {} | Unsupported |", operation.name);
        let at = matrix
            .find(&row)
            .unwrap_or_else(|| panic!("{row}\n{matrix}"));
        let delete = matrix.find("| `rg-delete` | Supported |").unwrap();
        let (first, second) = if over < http {
            (over, http)
        } else {
            (http, over)
        };
        let (protocol_rows, http_rows) = if over < http {
            (first..second, second..matrix.len())
        } else {
            (second..matrix.len(), first..second)
        };
        assert!(protocol_rows.contains(&at), "{matrix}");
        assert!(http_rows.contains(&delete), "{matrix}");
    }
}

/// A scenario that covers an HTTP operation and an operation in another protocol is a row under
/// each protocol's table, and the matrix has no table for the two protocols combined.
pub(crate) fn scenario_over_two_protocols_is_in_each_table() {
    let tree = Tree::new("protocols-matrix-both");
    for operation in &OPERATIONS {
        let (scope, discovery) = adding(operation);
        let mut scenarios = fixture("write-and-validate-scenarios");
        let delete = scenarios["scenarios"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|scenario| scenario["case"]["id"] == "rg-delete")
            .unwrap();
        delete["covers"]
            .as_array_mut()
            .unwrap()
            .push(json!(operation.name));
        let (code, matrix) = crate::docs::generated_under(
            &tree,
            "16",
            &[
                ("select-scope", &scope),
                ("discover-behavior", &discovery),
                ("write-and-validate-scenarios", &scenarios),
            ],
        );
        assert_eq!(code, Some(0), "{matrix}");
        let headers: Vec<&str> = matrix
            .lines()
            .filter(|line| line.starts_with("Over `"))
            .collect();
        let wanted = [
            format!("Over `{}`:", operation.protocol),
            "Over `http`:".to_owned(),
        ];
        for header in &headers {
            assert!(wanted.iter().any(|w| w == header), "{header}\n{matrix}");
        }
        for header in &wanted {
            let start = matrix
                .find(header.as_str())
                .unwrap_or_else(|| panic!("{header}\n{matrix}"));
            let rest = &matrix[start + header.len()..];
            let table = &rest[..rest.find("Over `").unwrap_or(rest.len())];
            assert!(table.contains("| `rg-delete` |"), "{header}\n{matrix}");
        }
    }
}

/// An operation this service answers over HTTP and another service's operation of the same name
/// over SSH each sit in their own protocol's table: the scenario under HTTP, where this service
/// answers the name, and the provider row under SSH, the protocol of the operation it delegates.
pub(crate) fn same_name_in_another_protocol_keeps_its_table() {
    let tree = Tree::new("protocols-matrix-same-name");
    let mut scope = fixture("select-scope");
    scope["operations"].as_array_mut().unwrap().push(json!({
        "name": "ResourceGroups_Delete",
        "protocol": "ssh",
        "plane": "data",
        "api_version": "none",
        "provided_by": "azure-devops",
        "source": { "location": SSH, "retrieved_on": "2026-12-20" }
    }));
    let mut discovery = fixture("discover-behavior");
    discovery["external_operations"] = json!([{
        "name": "ResourceGroups_Delete",
        "protocol": "ssh",
        "provided_by": "azure-devops",
        "sources": [CALLER]
    }]);
    let (code, matrix) = crate::docs::generated_under(
        &tree,
        "16",
        &[("select-scope", &scope), ("discover-behavior", &discovery)],
    );
    assert_eq!(code, Some(0), "{matrix}");
    let table = |protocol: &str| {
        let header = format!("Over `{protocol}`:");
        let start = matrix
            .find(&header)
            .unwrap_or_else(|| panic!("{header}\n{matrix}"));
        let rest = &matrix[start + header.len()..];
        rest[..rest.find("Over `").unwrap_or(rest.len())].to_owned()
    };
    let (http, ssh) = (table("http"), table("ssh"));
    let scenario = "| `rg-delete` |";
    let provided = "| `ResourceGroups_Delete` |";
    assert!(http.contains(scenario), "{matrix}");
    assert!(!http.contains(provided), "{matrix}");
    assert!(ssh.contains(provided), "{matrix}");
    assert!(!ssh.contains(scenario), "{matrix}");
}

/// A provider row whose label is a local scenario's ID, in a table that comes before the
/// scenario's, doesn't hide the scenario's row: the docs check accepts the exact generated matrix.
pub(crate) fn provider_row_with_a_scenario_label_comes_first() {
    let tree = Tree::new("protocols-matrix-provider-first");
    let operation = &OPERATIONS[0];
    let mut scope = fixture("select-scope");
    scope["operations"].as_array_mut().unwrap().push(json!({
        "name": "rg-create-or-update",
        "protocol": "amqp",
        "plane": "data",
        "api_version": "none",
        "provided_by": "azure-devops",
        "source": { "location": operation.contract, "retrieved_on": "2026-12-20" }
    }));
    let mut discovery = fixture("discover-behavior");
    discovery["external_operations"] = json!([{
        "name": "rg-create-or-update",
        "protocol": "amqp",
        "provided_by": "azure-devops",
        "sources": [CALLER]
    }]);
    let inputs = [("select-scope", &scope), ("discover-behavior", &discovery)];
    let (code, matrix) = crate::docs::generated_under(&tree, "16", &inputs);
    assert_eq!(code, Some(0), "{matrix}");
    let provided = matrix
        .find("| `rg-create-or-update` | Provided by ")
        .unwrap_or_else(|| panic!("{matrix}"));
    let scenario = matrix
        .find("| `rg-create-or-update` | Supported |")
        .unwrap_or_else(|| panic!("{matrix}"));
    assert!(provided < scenario, "{matrix}");
    let list = "| ResourceGroups_List | [Resource Groups - List](https://learn.microsoft.com/rest/api/resources/resource-groups/list) |\n";
    let send = format!(
        "| rg-create-or-update | [Send over AMQP]({}) |\n",
        operation.contract
    );
    tree.edit(
        "docs/services/resource-groups/README.md",
        list,
        &format!("{list}{send}"),
    );
    let mut docs = crate::docs::with_matrix(&tree, &matrix);
    let links = docs["links"].as_array_mut().unwrap();
    links.push(json!({ "target": "../azure-devops/README.md", "kind": "relative" }));
    links.push(json!({ "target": operation.contract, "kind": "external" }));
    tree.check_under(Some("16"), "write-service-docs", &docs, &inputs)
        .passes("write-service-docs");
}

/// The matrix layout follows the run's contract: a run that started under contract 15 keeps one
/// table for a service that speaks HTTP and another protocol, and from contract 16 each protocol
/// has its own table. The docs check regenerates the matrix under the same contract.
pub(crate) fn matrix_layout_follows_the_contract() {
    let tree = Tree::new("protocols-matrix-contract");
    for operation in &OPERATIONS {
        let (scope, discovery) = adding(operation);
        let mut scenarios = fixture("write-and-validate-scenarios");
        scenarios["unsupported"] = json!([{
            "item": operation.name,
            "reason": "No use case sends it in this build.",
            "sources": [operation.contract]
        }]);
        let inputs = [
            ("select-scope", &scope),
            ("discover-behavior", &discovery),
            ("write-and-validate-scenarios", &scenarios),
        ];
        let (code, single) = crate::docs::generated_under(&tree, "15", &inputs);
        assert_eq!(code, Some(0), "{single}");
        assert!(!single.contains("Over `"), "{single}");
        assert!(single.contains("| `rg-delete` | Supported |"), "{single}");
        let row = format!("| {} | Unsupported |", operation.name);
        assert!(single.contains(&row), "{single}");
        let (code, split) = crate::docs::generated_under(&tree, "16", &inputs);
        assert_eq!(code, Some(0), "{split}");
        assert!(split.contains("Over `http`:"), "{split}");
        assert!(
            split.contains(&format!("Over `{}`:", operation.protocol)),
            "{split}"
        );

        let stale = |contract: &str, matrix: &str| {
            let docs = crate::docs::with_matrix(&tree, matrix);
            let checked = tree.check_under(Some(contract), "write-service-docs", &docs, &inputs);
            checked
                .stderr
                .contains("write-service-docs: matrix-stale: ")
        };
        assert!(!stale("15", &single));
        assert!(stale("16", &single));
        assert!(!stale("16", &split));
        assert!(stale("15", &split));
    }
}

/// Each source a `left_out` entry gives is a citation someone can follow, by the rule for the
/// transports of the clients that list the variant: an https:// URL with a host, or a file and line
/// in such a client's repository.
pub(crate) fn left_out_sources_are_citations() {
    let tree = Tree::new("protocols-left-out-sources");
    for operation in &OPERATIONS {
        let (mut scope, mut discovery) = adding(operation);
        scope["operations"].as_array_mut().unwrap().pop();
        for (sources, cited) in [
            (json!([operation.contract]), true),
            (json!([operation.call]), true),
            (json!(["not a source"]), false),
            (json!([operation.contract, "src/transport.py"]), false),
            (json!(["https://localhost/guide"]), false),
        ] {
            discovery["left_out"] = json!([{
                "protocol": operation.protocol,
                "plane": "data",
                "version": operation.speaks,
                "ports": [operation.port],
                "reason": "The use case reads and writes through the control plane only.",
                "sources": sources
            }]);
            let checked =
                tree.check_with("discover-behavior", &discovery, &[("select-scope", &scope)]);
            if cited {
                checked.passes("discover-behavior");
            } else {
                checked.names(&format!(
                    "discover-behavior: left-out-unsourced: {} on the data plane, version {}, \
                     port {}: cites",
                    operation.protocol, operation.speaks, operation.port
                ));
                assert_eq!(
                    checked.stderr.lines().count(),
                    1,
                    "{sources}: {}",
                    checked.stderr
                );
            }
        }
    }
}

/// Makes the tree's copy a Git repository with a base commit and an empty build commit on it,
/// records them in `build`, and returns the protocol crates' output the build starts from, so
/// a build check from contract 4 can read the paths the build changed.
fn committed(tree: &Tree, build: &mut Value) -> Value {
    let work = tree.work();
    if !work.join(".git").exists() {
        git(&work, &["init", "--quiet"]);
    }
    let base = commit(&work, "Base");
    git(
        &work,
        &[
            "commit",
            "--quiet",
            "--no-verify",
            "--allow-empty",
            "--message",
            "Build",
        ],
    );
    build["base"] = json!(base);
    build["commit"] = json!(git(&work, &["rev-parse", "HEAD"]));
    json!({ "base": base, "commit": base, "crates": [] })
}

/// A listener's port and TLS setting match one served transport: with plain AMQP on 10001,
/// AMQP over TLS on 10002, and AMQP with optional TLS on 10003, TLS on 10001 and plain on 10002
/// are rejected, the matching settings pass, either setting passes on 10003, and a listener on a
/// variant `left_out` names isn't serving anything the scope chose.
pub(crate) fn listener_port_and_tls_match_one_transport() {
    let step = "build-the-fake";
    let tree = Tree::new("protocols-listener-tls");
    let mut build = fixture(step);
    let crates = committed(&tree, &mut build);
    let operation = &OPERATIONS[0];
    let (scope, mut discovery) = adding(operation);
    let transports = discovery["clients"][1]["transports"]
        .as_array_mut()
        .unwrap();
    transports[0]["ports"] = json!([10002]);
    let mut plain = transports[0].clone();
    plain["ports"] = json!([10001]);
    plain["tls"] = json!("none");
    plain["sni"] = json!(false);
    plain["default"] = json!(false);
    plain["switch"] = json!("use_tls=False");
    let mut optional = plain.clone();
    optional["ports"] = json!([10003]);
    optional["tls"] = json!("optional");
    optional["switch"] = json!("use_tls=None");
    transports.push(plain);
    transports.push(optional);
    let mut scenarios = fixture("write-and-validate-scenarios");
    scenarios["scenarios"][0]["covers"]
        .as_array_mut()
        .unwrap()
        .push(json!(operation.name));
    let check = |port: u16, tls: bool, discovery: &Value| {
        let mut served = build.clone();
        served["listeners"] = json!([{
            "protocol": operation.protocol,
            "port": port,
            "host": "arm.azure-double.localhost",
            "tls": tls
        }]);
        tree.check_under(
            Some("17"),
            step,
            &served,
            &[
                ("select-scope", &scope),
                ("write-and-validate-scenarios", &scenarios),
                ("discover-behavior", discovery),
                ("build-protocol-crates", &crates),
            ],
        )
    };
    check(10001, true, &discovery).names(&format!(
        "{step}: listener-tls: amqp: clients connect to port 10001 without TLS"
    ));
    check(10002, false, &discovery).names(&format!(
        "{step}: listener-tls: amqp: clients require TLS on port 10002"
    ));
    check(10002, true, &discovery).passes(step);
    check(10001, false, &discovery).passes(step);
    check(10003, true, &discovery).passes(step);
    check(10003, false, &discovery).passes(step);

    discovery["left_out"] = json!([{
        "protocol": "amqp",
        "plane": "data",
        "version": operation.speaks,
        "ports": [10001],
        "reason": "The emulator serves AMQP over TLS only.",
        "sources": [operation.contract]
    }]);
    check(10001, false, &discovery).names(&format!(
        "{step}: listener-port: amqp: port 10001 isn't a default port"
    ));
    check(10002, true, &discovery).passes(step);
}

/// The build's listener and runner records follow the scope operations a scenario covers, each
/// joined to discovery as scope joins it: an HTTP operation whose scope name differs from its
/// discovered ID still needs its runner, and an operation in another protocol that shares an
/// HTTP operation's ID needs neither a listener nor a runner for the HTTP scenario.
pub(crate) fn listener_follows_the_scope_operation() {
    let step = "build-the-fake";
    let tree = Tree::new("protocols-listener-scope");
    let mut build = fixture(step);
    let crates = committed(&tree, &mut build);
    let check = |scope: &Value, discovery: &Value, scenarios: &Value| {
        tree.check_under(
            Some("17"),
            step,
            &build,
            &[
                ("select-scope", scope),
                ("write-and-validate-scenarios", scenarios),
                ("discover-behavior", discovery),
                ("build-protocol-crates", &crates),
            ],
        )
    };

    let mut scope = fixture("select-scope");
    for operation in scope["operations"].as_array_mut().unwrap() {
        if operation["name"] == "ResourceGroups_List" {
            operation["name"] = json!("List resource groups");
        }
    }
    let mut discovery = fixture("discover-behavior");
    for operation in discovery["contract"]["operations"].as_array_mut().unwrap() {
        if operation["operation_id"] == "ResourceGroups_List" {
            operation["interaction"] = json!("mount");
        }
    }
    let mut scenarios = fixture("write-and-validate-scenarios");
    for scenario in scenarios["scenarios"].as_array_mut().unwrap() {
        for covered in scenario["covers"].as_array_mut().unwrap() {
            if *covered == "ResourceGroups_List" {
                *covered = json!("List resource groups");
            }
        }
    }
    check(&scope, &discovery, &scenarios).names(&format!(
        "{step}: privileged-runner-missing: rg-list-follows-next-link: `ResourceGroups_List` is a \
         mount"
    ));

    for operation in &OPERATIONS {
        let (scope, mut discovery) = adding(operation);
        let added = discovery["contract"]["operations"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap();
        added["operation_id"] = json!("ResourceGroups_Delete");
        added["interaction"] = json!("mount");
        check(&scope, &discovery, &fixture("write-and-validate-scenarios")).passes(step);
    }
}

/// The product serves each protocol an implemented scenario speaks on a port its clients list,
/// under the service's name, and over TLS where a client uses TLS; a scenario over a mounted
/// file system records the runner that has the privileges its tests need.
pub(crate) fn listener_serves_each_protocol() {
    let step = "build-the-fake";
    let tree = Tree::new("protocols-listener");
    let mut recorded = fixture(step);
    let crates = committed(&tree, &mut recorded);
    for operation in &OPERATIONS {
        let (scope, mut discovery) = adding(operation);
        let mut scenarios = fixture("write-and-validate-scenarios");
        scenarios["scenarios"][0]["covers"]
            .as_array_mut()
            .unwrap()
            .push(json!(operation.name));
        let mut build = recorded.clone();
        let check = |build: &Value, discovery: &Value| {
            tree.check_under(
                Some("17"),
                step,
                build,
                &[
                    ("select-scope", &scope),
                    ("write-and-validate-scenarios", &scenarios),
                    ("discover-behavior", discovery),
                    ("build-protocol-crates", &crates),
                ],
            )
        };
        check(&build, &discovery).names(&format!(
            "{step}: listener-missing: {}: an implemented scenario speaks it",
            operation.protocol
        ));

        let listener = json!({
            "protocol": operation.protocol,
            "port": operation.port,
            "host": "arm.azure-double.localhost",
            "tls": operation.tls != "none"
        });
        build["listeners"] = json!([listener]);
        check(&build, &discovery).passes(step);

        build["listeners"][0]["port"] = json!(1);
        check(&build, &discovery).names(&format!(
            "{step}: listener-port: {}: port 1 isn't a default port",
            operation.protocol
        ));
        build["listeners"][0] = listener.clone();
        build["listeners"][0]["host"] = json!("localhost");
        check(&build, &discovery).names(&format!(
            "{step}: listener-host: {}: localhost isn't arm.azure-double.localhost",
            operation.protocol
        ));
        for host in [
            "bad name.arm.azure-double.localhost",
            "-east.arm.azure-double.localhost",
            "east..arm.azure-double.localhost",
        ] {
            build["listeners"][0]["host"] = json!(host);
            check(&build, &discovery).names(&format!(
                "{step}: listener-host: {}: {host} isn't a hostname",
                operation.protocol
            ));
        }
        build["listeners"][0]["host"] = json!("east-1.arm.azure-double.localhost");
        check(&build, &discovery).passes(step);
        build["listeners"][0] = listener.clone();
        if operation.tls != "none" {
            build["listeners"][0]["tls"] = json!(false);
            check(&build, &discovery).names(&format!(
                "{step}: listener-tls: {}: clients require TLS",
                operation.protocol
            ));
            build["listeners"][0] = listener.clone();
        }

        let added = discovery["contract"]["operations"]
            .as_array()
            .unwrap()
            .len()
            - 1;
        for interaction in ["mount", "block"] {
            discovery["contract"]["operations"][added]["interaction"] = json!(interaction);
            let mut unprivileged = build.clone();
            unprivileged["scenarios"][0]
                .as_object_mut()
                .unwrap()
                .remove("runner");
            check(&unprivileged, &discovery).names(&format!(
                "{step}: privileged-runner-missing: rg-create-or-update: `{}` is a {interaction}",
                operation.name
            ));
            let mut privileged = build.clone();
            privileged["scenarios"][0]["runner"] = json!(
                "A Linux runner whose tests may mount file systems and attach block devices as root."
            );
            check(&privileged, &discovery).passes(step);
        }
    }
}

/// Links `link` to `target` where the platform has symbolic links, so a check sees `target`
/// only through the link, and returns the links it made.
#[cfg(unix)]
fn linked(link: &Path, target: &Path) -> Vec<PathBuf> {
    std::os::unix::fs::symlink(target, link).unwrap();
    vec![link.to_path_buf()]
}

/// Links `link` to `target` where the platform has symbolic links, so a check sees `target`
/// only through the link, and returns the links it made.
#[cfg(not(unix))]
fn linked(_link: &Path, _target: &Path) -> Vec<PathBuf> {
    Vec::new()
}
