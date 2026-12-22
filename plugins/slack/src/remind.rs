//! Each reminder that starts ringing, as a DM to the person.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use uplink_api::Host;

use crate::ID;

const EVERY: Duration = Duration::from_secs(10);

/// Watches every workspace's reminders, unless `[slack] reminders = false`.
/// Those already ringing at start are not sent again.
pub fn start(host: Arc<Host>) {
    let config = host.config();
    if config.plugins.get(ID) != Some(&true)
        || config.slack.as_ref().and_then(|s| s.reminders) == Some(false)
    {
        return;
    }
    std::thread::spawn(move || {
        let mut told: HashMap<(String, String), i64> = HashMap::new();
        let mut first = true;
        loop {
            for (name, ws) in host.each().filter(|(_, ws)| !ws.switched_off(ID)) {
                let states = ws.run_states();
                for s in ws.schedules().into_iter().filter(|s| s.remind) {
                    let key = s.key();
                    let Some(rang) = states.get(&key).and_then(|st| st.rang) else {
                        continue;
                    };
                    if told.insert((name.to_string(), key), rang) == Some(rang) || first {
                        continue;
                    }
                    let about = s.unit.map_or(name.to_string(), |u| format!("{u} · {name}"));
                    let text = format!(":alarm_clock: *Reminder* · {about}\n{}", s.title);
                    if let Err(e) = crate::notify(&host, &text, None) {
                        eprintln!("uplink: slack: reminder {}: {e:#}", s.title);
                    }
                }
            }
            first = false;
            std::thread::sleep(EVERY);
        }
    });
}
