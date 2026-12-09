use anyhow::Result;
use std::sync::Arc;
use uplink_api::core::Workspace;
use uplink_api::core::control::{self, Source};
use uplink_api::core::{session, spawn};

use uplink_api::{Attach, Host, Locate, Plugin};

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
    let w = host.core(ws)?;
    let space = w.space();
    let locate: Locate = Arc::new(|host, ws| {
        let w = host.core(ws).ok()?;
        control::transcript(w.root(), w.space(), &**w.agent())
    });
    Ok(Attach {
        argv: control::attach_argv(space),
        env: spawn::environment(&space.env).into_iter().collect(),
        session: control::session(space),
        transcript: w.agent().streams().then_some(locate),
    })
}

/// Types `text` at control's prompt, starting it if it is down.
pub fn tell(host: &Host, ws: &str, text: &str) -> Result<()> {
    host.core(ws)?.tell_control(text, &Source::you())?;
    Ok(())
}
