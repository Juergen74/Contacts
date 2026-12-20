//! `lookup --bus`: asks the running `contactsd` over the session bus.

use anyhow::{Context, Result};

/// The lookup service's bus name, object path and interface (plan A.5).
pub const BUS_NAME: &str = "io.github.juergen74.Contacts";
/// The object path of the lookup service.
pub const OBJECT_PATH: &str = "/io/github/juergen74/Contacts";
/// The interface of the lookup service.
pub const INTERFACE: &str = "io.github.juergen74.Contacts1";

/// Calls `LookupNumber(number) -> as` on the session bus.
pub fn lookup_number(number: &str) -> Result<Vec<String>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("starting the async runtime")?;
    runtime.block_on(async {
        let connection = zbus::Connection::session()
            .await
            .context("connecting to the D-Bus session bus")?;
        let reply = connection
            .call_method(
                Some(BUS_NAME),
                OBJECT_PATH,
                Some(INTERFACE),
                "LookupNumber",
                &(number,),
            )
            .await
            .with_context(|| {
                format!("calling LookupNumber on {BUS_NAME} (is contactsd running?)")
            })?;
        let names: Vec<String> = reply
            .body()
            .deserialize()
            .context("reading the LookupNumber reply")?;
        Ok(names)
    })
}
