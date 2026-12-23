//! Which devices of one box are two apps (#337): they were listed side by
//! side. A device is never on the network beside its own new name, so one
//! of the two that goes off is off, not renamed to the other, whatever
//! their channels are named (at SNV two apps of the songs PC have the same
//! inputs). Kept in the store, because a restart of dcontroller comes
//! while one of them is off.

use std::collections::HashSet;

use dcontroller_api as api;
use rusqlite::{Connection, params};

use super::{port, same_box};

pub const SCHEMA: &str = "CREATE TABLE beside (a TEXT NOT NULL, b TEXT NOT NULL,
         passes INTEGER NOT NULL, last INTEGER NOT NULL, PRIMARY KEY (a, b)) WITHOUT ROWID;";

/// The passes in a row side by side that make two apps (5 minutes): after
/// a rename the old name may stay listed for a moment (dstack drops it
/// after about 2 to 4 minutes), and such moments never add up.
///
/// Known limit: a pair stays for good. When one of the two is retired and
/// the other is later given its name outside dcontroller, the new name
/// reads as an app of its own; forgetting the old name clears it.
const PASSES: i64 = 10;

/// The pairs that are two apps, lower case, in order.
#[derive(Debug, Default)]
pub struct Beside(HashSet<(String, String)>);

impl Beside {
    pub fn two_apps(&self, a: &str, b: &str) -> bool {
        self.0.contains(&pair(a, b))
    }
}

fn pair(a: &str, b: &str) -> (String, String) {
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    if a <= b { (a, b) } else { (b, a) }
}

/// Counts the pass at `now`: every two devices of one box in `listed`, both read,
/// on two ARC ports.
pub fn count(db: &Connection, now: i64, listed: &[api::Device]) -> rusqlite::Result<()> {
    let read: Vec<&api::Device> = listed.iter().filter(|d| d.channels.is_some()).collect();
    let gap = i64::try_from(super::EVERY.as_secs()).unwrap_or(30) * 2;
    let mut add = db.prepare_cached(
        "INSERT INTO beside (a, b, passes, last) VALUES (?1, ?2, 1, ?4)
         ON CONFLICT (a, b) DO UPDATE SET last = ?4,
             passes = CASE WHEN last >= ?5 THEN passes + 1 ELSE 1 END WHERE passes < ?3",
    )?;
    for (i, x) in read.iter().enumerate() {
        for y in &read[i + 1..] {
            if port(&x.address) != port(&y.address) && same_box(x, y) {
                let (a, b) = pair(&x.name, &y.name);
                add.execute(params![a, b, PASSES, now, now - gap])?;
            }
        }
    }
    Ok(())
}

pub fn read(db: &Connection) -> rusqlite::Result<Beside> {
    let mut q = db.prepare("SELECT a, b FROM beside WHERE passes >= ?1")?;
    let rows = q.query_map(params![PASSES], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(Beside(rows.collect::<rusqlite::Result<_>>()?))
}

/// Drops every pair of `name`: forgotten, or renamed by dcontroller.
pub fn forget(db: &Connection, name: &str) -> rusqlite::Result<usize> {
    let name = name.to_ascii_lowercase();
    db.execute("DELETE FROM beside WHERE a = ?1 OR b = ?1", params![name])
}
