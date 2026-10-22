use anyhow::Result;
use uplink_api::core::Workspace;
use uplink_api::core::control::{self, Source};
use uplink_api::core::{session, spawn};
use uplink_api::{Attach, Host, Plugin};

pub const ID: &str = "control";

pub struct Control;

impl Plugin for Control {
    fn id(&self) -> &'static str {
        ID
    }

    /// A pass is also what brings control back if it died.
    fn tick(&self, ws: &Workspace) -> bool {
        ws.control_up().unwrap_or(false)
    }
}

/// Starts control if it is down; `true` if it did.
pub fn up(host: &Host, ws: &str) -> Result<bool> {
    Ok(host.core(ws)?.control_up()?)
}

/// Whether control's session is up.
pub fn live(host: &Host, ws: &str) -> bool {
    host.core(ws)
        .is_ok_and(|w| session::alive_at(&control::session(w.space())))
}

pub fn attach(host: &Host, ws: &str) -> Result<Attach> {
    let space = host.core(ws)?.space();
    Ok(Attach {
        argv: control::attach_argv(space),
        env: spawn::environment(&space.env).into_iter().collect(),
    })
}

/// Types `text` at control's prompt, starting it if it is down.
pub fn tell(host: &Host, ws: &str, text: &str) -> Result<()> {
    host.core(ws)?.tell_control(text, &Source::you())?;
    Ok(())
}
