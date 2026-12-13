use anyhow::Result;
use uplink_api::core::control::{self, Source};
use uplink_api::core::{Turn, Workspace};

use uplink_api::{Host, Plugin};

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

/// Whether control is mid-turn.
pub fn working(host: &Host, ws: &str) -> bool {
    host.core(ws).is_ok_and(|w| {
        w.unit(control::NAME)
            .is_ok_and(|u| u.turn(w.live(&u)) == Turn::Agent)
    })
}

/// Types `text` at control's prompt, starting it if it is down.
pub fn tell(host: &Host, ws: &str, text: &str) -> Result<()> {
    host.core(ws)?.tell_control(text, &Source::you())?;
    Ok(())
}
