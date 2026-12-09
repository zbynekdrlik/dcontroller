//! A port's rates from two reads of its counters (#215). SNMP gives
//! counters since the switch started: a rate is the growth over the time
//! between the reads. A counter that wrapped past its width grew by the
//! rest of the width; one that went back (the switch or the port started
//! again) is a new base: that step has no figure, never a spike.

/// One port's counters at a read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    /// `ifHCInOctets` / `ifHCOutOctets` (Counter64).
    pub in_octets: u64,
    pub out_octets: u64,
    /// `ifInErrors` / `ifOutDiscards` (Counter32).
    pub in_errors: u32,
    pub out_discards: u32,
    /// MIKROTIK-MIB `mtxrInterfaceStatsRxFCSError` (Counter64); `None`
    /// when the switch serves none for the port.
    pub fcs: Option<u64>,
}

/// What a port did between two reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Step {
    pub in_bps: u64,
    pub out_bps: u64,
    pub fcs: u64,
    pub drops: u64,
    pub errors: u64,
}

/// The longest time between two reads a rate is taken over: past it (the
/// reader stalled, the switch did not answer for a while) the second read
/// is a new base.
pub const MAX_GAP_S: f64 = 120.0;

/// How much a counter of `bits` width (1 to 64) grew from `old` to `new`:
/// across a wrap the rest of the width; `None` when it went back (a
/// restart). A growth by half the width or more cannot be a wrap between
/// two reads seconds apart, so it is a restart too.
pub fn grew(old: u64, new: u64, bits: u32) -> Option<u64> {
    debug_assert!((1..=64).contains(&bits), "a counter of {bits} bits");
    let bits = bits.clamp(1, 64);
    if new >= old {
        return Some(new - old);
    }
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    let d = new.wrapping_sub(old) & mask;
    (d < (1u64 << (bits - 1))).then_some(d)
}

/// The most a port of `speed_mbit` can carry in bits per second, with room
/// for the reads' timing (half again); a port with no speed read (down, or
/// none served) is taken at 100 Gbit/s.
fn most_bps(speed_mbit: u32) -> f64 {
    let speed = if speed_mbit == 0 {
        100_000.0
    } else {
        f64::from(speed_mbit)
    };
    speed * 1e6 * 1.5
}

/// The step from `old` to `new`, `dt_s` seconds apart on a port of
/// `speed_mbit`; `None` when it is no step: no time between them, too long
/// a gap, a byte counter that went back, or more than the port can carry
/// (two switches mixed up, a counter set anew: a new base, never a spike).
/// An error counter that went back counts nothing.
pub fn step(old: &Counters, new: &Counters, dt_s: f64, speed_mbit: u32) -> Option<Step> {
    if !(dt_s > 0.0 && dt_s <= MAX_GAP_S) {
        return None;
    }
    let bps = |d: u64| {
        // A float is enough: 10 Gbit/s for 10 s is 1.25e10 bytes, exact.
        let r = (d as f64) * 8.0 / dt_s;
        r.round() as u64
    };
    let din = grew(old.in_octets, new.in_octets, 64)?;
    let dout = grew(old.out_octets, new.out_octets, 64)?;
    let small = |a: u32, b: u32| grew(u64::from(a), u64::from(b), 32).unwrap_or(0);
    let fcs = match (old.fcs, new.fcs) {
        (Some(a), Some(b)) => grew(a, b, 64).unwrap_or(0),
        _ => 0,
    };
    let s = Step {
        in_bps: bps(din),
        out_bps: bps(dout),
        fcs,
        drops: small(old.out_discards, new.out_discards),
        errors: small(old.in_errors, new.in_errors),
    };
    // The frames a port can pass, the smallest (64 bytes) each.
    let most = most_bps(speed_mbit);
    let frames = most / (64.0 * 8.0) * dt_s;
    let fits = (s.in_bps.max(s.out_bps) as f64) <= most
        && [s.fcs, s.drops, s.errors]
            .iter()
            .all(|c| (*c as f64) <= frames);
    fits.then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(i: u64, o: u64) -> Counters {
        Counters {
            in_octets: i,
            out_octets: o,
            ..Counters::default()
        }
    }

    #[test]
    fn a_rate_is_the_growth_in_bits_over_the_time_between_reads() {
        // 125 MB in, 12.5 MB out in 10 s: 100 Mbit/s and 10 Mbit/s.
        let s = step(&c(1_000, 2_000), &c(125_001_000, 12_502_000), 10.0, 1000).unwrap();
        assert_eq!((s.in_bps, s.out_bps), (100_000_000, 10_000_000));
        // A read 10.2 s after the last.
        let s = step(&c(0, 0), &c(127_500_000, 0), 10.2, 1000).unwrap();
        assert_eq!(s.in_bps, 100_000_000);
    }

    #[test]
    fn a_counter_across_its_wrap_grew_by_the_rest_of_its_width() {
        assert_eq!(grew(u64::MAX - 4, 5, 64), Some(10));
        assert_eq!(grew(u64::from(u32::MAX) - 1, 3, 32), Some(5));
        let s = step(&c(u64::MAX - 999, 0), &c(1_000, 0), 1.0, 1000).unwrap();
        assert_eq!(s.in_bps, 2_000 * 8);
    }

    #[test]
    fn a_counter_that_went_back_is_a_new_base_and_no_spike() {
        // The switch started again: its counters are small again.
        assert_eq!(grew(9_000_000_000, 1_000, 64), None);
        assert_eq!(step(&c(9_000_000_000, 5), &c(1_000, 9), 10.0, 1000), None);
        // An error counter that went back counts nothing.
        let old = Counters {
            in_errors: 4_000_000,
            out_discards: 7,
            fcs: Some(100),
            ..c(0, 0)
        };
        let new = Counters {
            in_errors: 3,
            out_discards: 9,
            fcs: Some(2),
            ..c(10, 10)
        };
        let s = step(&old, &new, 10.0, 1000).unwrap();
        assert_eq!((s.errors, s.drops, s.fcs), (0, 2, 0));
    }

    #[test]
    fn errors_drops_and_fcs_are_counted_as_they_grew() {
        let old = Counters {
            in_errors: 10,
            out_discards: 0,
            fcs: Some(2328),
            ..c(0, 0)
        };
        let new = Counters {
            in_errors: 13,
            out_discards: 4,
            fcs: Some(2331),
            ..c(0, 0)
        };
        let s = step(&old, &new, 10.0, 1000).unwrap();
        assert_eq!((s.fcs, s.drops, s.errors), (3, 4, 3));
        // A port the switch gives no FCS for counts none.
        let s = step(&Counters { fcs: None, ..old }, &new, 10.0, 1000).unwrap();
        assert_eq!(s.fcs, 0);
    }

    #[test]
    fn more_than_the_port_can_carry_is_a_new_base_and_no_spike() {
        // 1G for 10 s is at most 1.25 GB; 50 GB is two counters mixed up.
        assert_eq!(step(&c(0, 0), &c(50_000_000_000, 0), 10.0, 1000), None);
        // A full 1G link is a step.
        assert!(step(&c(0, 0), &c(1_250_000_000, 0), 10.0, 1000).is_some());
        // A 32-bit error counter set back from high up "wraps" by 1.3e9:
        // more frames than a 1G port passes in 10 s.
        let old = Counters {
            in_errors: 3_000_000_000,
            ..c(0, 0)
        };
        let new = Counters {
            in_errors: 10,
            ..c(0, 0)
        };
        assert_eq!(step(&old, &new, 10.0, 1000), None);
        // A port with no speed read is taken at 100G.
        assert!(step(&c(0, 0), &c(20_000_000_000, 0), 10.0, 0).is_some());
    }

    #[test]
    fn no_time_or_too_long_a_gap_is_no_step() {
        assert_eq!(step(&c(0, 0), &c(10, 10), 0.0, 1000), None);
        assert_eq!(step(&c(0, 0), &c(10, 10), -1.0, 1000), None);
        assert_eq!(step(&c(0, 0), &c(10, 10), MAX_GAP_S + 1.0, 1000), None);
        assert!(step(&c(0, 0), &c(10, 10), MAX_GAP_S, 1000).is_some());
    }
}
