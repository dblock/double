use azure_double_ambient::Randomness;
use azure_double_directory::DIRECTORY;
use azure_double_provider::Host;
use azure_double_provider::registry::{Built, CLOCK, Declaration};

use crate::DevOps;

/// Declares the DevOps listener, portal context route, and management operations.
///
/// When the tenant store runs, the REST routes also accept a Microsoft Entra access token for
/// Azure DevOps from one of its tenants.
#[must_use]
pub fn declaration() -> Declaration {
    Declaration::new("devops", "The Azure DevOps emulator.", |handles| {
        let clock = handles.require(&CLOCK)?;
        let mut devops = DevOps::with_clock(Randomness::new(), clock);
        if let Some(directory) = handles.get(&DIRECTORY) {
            devops = devops.with_directory(directory);
        }
        Ok(Built::new().provider(Box::new(devops)))
    })
    .needs(&CLOCK)
    .integrates(&DIRECTORY)
    .hosts(&[Host::DevOps, Host::Portal])
    .management(&["devops"])
}
