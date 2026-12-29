//! Local Linux NTS evidence for non-real-time observers. No clock adjustments,
//! network fallback, user-supplied daemon address or time-server identifiers in logs.
use super::{VehicleOsAdapter, MIN_VALID_UTC_SECS};
use std::net::IpAddr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const MAX_ERROR_NS: u64 = 50_000_000;
const MAX_AGE_NS: u64 = 300_000_000_000;
const MAX_BRACKET_NS: u64 = 100_000_000;
const MAX_STEP_NS: u64 = 2_000_000;
const VALID_FOR_NS: u64 = 250_000_000;
const SECOND: u64 = 1_000_000_000;
const MAX_STAGE_NS: u64 = 3 * SECOND;
const MAX_SOURCES: usize = 8;

// Private continuity evidence only. Never expose server addresses or
// filesystem identifiers in a serialized measurement.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Selection {
    socket: (u64, u64),
    leader: IpAddr,
    contributors: [Option<(IpAddr, u8)>; MAX_SOURCES],
}

#[derive(serde::Serialize, Clone, Copy)]
pub struct ClockEvidence {
    sources: usize,
    nts_authenticated: bool,
    reference_age_ns: u64,
    oldest_sample_upper_ns: u64,
    last_polls_received: bool,
    max_source_error_ns: u64,
    bracket_ns: u64,
    correction_ns: u64,
    root_delay_ns: u64,
    root_dispersion_ns: u64,
    estimated_error_ns: u64,
    #[serde(skip)]
    boot_ns: u64,
    #[serde(skip)]
    utc_ns: u64,
    #[serde(skip)]
    sampled_at: Instant,
    #[serde(skip)]
    selection: Selection,
}
impl ClockEvidence {
    fn trusted_at(&self, boot: u64, utc: u64) -> bool {
        let Some(elapsed) = boot.checked_sub(self.boot_ns) else {
            return false;
        };
        let Some(wall) = utc.checked_sub(self.utc_ns) else {
            return false;
        };
        self.sources > 0
            && self.nts_authenticated
            && self.last_polls_received
            && elapsed <= VALID_FOR_NS
            && elapsed.abs_diff(wall) <= MAX_STEP_NS
            && self.bracket_ns <= MAX_BRACKET_NS
            && self.reference_age_ns.saturating_add(elapsed) <= MAX_AGE_NS
            && self.oldest_sample_upper_ns.saturating_add(elapsed) <= MAX_AGE_NS
            && self
                .estimated_error_ns
                .saturating_add(elapsed.abs_diff(wall))
                <= MAX_ERROR_NS
            && self.utc_ns / SECOND >= MIN_VALID_UTC_SECS
    }
    // Linux CLOCK_BOOTTIME includes suspend. Instant (CLOCK_MONOTONIC)
    // does not. A wall/boot comparison alone can miss a short suspend.
    fn current_pair(&self) -> Option<(u64, u64)> {
        let boot = VehicleOsAdapter::read_boottime_ns().ok()?;
        let utc = utc_ns()?;
        let active = u64::try_from(self.sampled_at.elapsed().as_nanos()).ok()?;
        (boot.checked_sub(self.boot_ns)?.abs_diff(active) <= MAX_STEP_NS).then_some((boot, utc))
    }
    pub fn trusted_now(&self) -> bool {
        self.current_pair()
            .is_some_and(|(boot, utc)| self.trusted_at(boot, utc))
    }
    /// Additional admission filter for sites requiring multiple contributors.
    /// Counts only the selected and combined peers. This check alone neither
    /// authorizes UTC nor establishes that the clocks are independent.
    pub fn has_minimum_contributors(&self, minimum: usize) -> bool {
        minimum > 0 && (minimum..=MAX_SOURCES).contains(&self.sources)
    }
    /// A new measurement may authorize the one pending HTTP execution only
    /// after a trusted preflight. Never use it to retimestamp old events.
    pub fn trusted_successor_of(&self, prior: &Self) -> bool {
        self.current_pair()
            .is_some_and(|(boot, utc)| self.successor_at(prior, boot, utc))
    }
    fn successor_at(&self, prior: &Self, boot: u64, utc: u64) -> bool {
        if self.selection != prior.selection
            || !prior.trusted_at(prior.boot_ns, prior.utc_ns)
            || !self.trusted_at(boot, utc)
            || self.boot_ns <= prior.boot_ns
            || self.utc_ns <= prior.utc_ns
            || boot - prior.boot_ns > MAX_STAGE_NS
            || self.utc_ns - self.reference_age_ns < prior.utc_ns - prior.reference_age_ns
        {
            return false;
        }
        let Some(active) = self.sampled_at.checked_duration_since(prior.sampled_at) else {
            return false;
        };
        let elapsed = self.boot_ns - prior.boot_ns;
        let delta = elapsed
            .abs_diff(self.utc_ns - prior.utc_ns)
            .saturating_add((boot - self.boot_ns).abs_diff(utc - self.utc_ns));
        u128::from(elapsed).abs_diff(active.as_nanos()) <= u128::from(MAX_STEP_NS)
            && delta <= MAX_STEP_NS
            && self
                .estimated_error_ns
                .max(prior.estimated_error_ns)
                .saturating_add(delta)
                <= MAX_ERROR_NS
    }
    /// Require a recently completed span on this host. The end must agree
    /// with its boot-relative ingestion time to within the measured budget.
    pub fn covers_span(&self, start: u64, end: u64, ingest: u64) -> bool {
        self.current_pair()
            .is_some_and(|(boot, utc)| self.covers_at(start, end, ingest, boot, utc))
    }
    fn covers_at(&self, start: u64, end: u64, ingest: u64, boot: u64, utc: u64) -> bool {
        if !self.trusted_at(boot, utc) || start > end || end > utc || ingest > boot {
            return false;
        }
        let observed = i128::from(end) - i128::from(ingest);
        let offset = i128::from(self.utc_ns) - i128::from(self.boot_ns);
        let drift = (boot - self.boot_ns).abs_diff(utc - self.utc_ns);
        let total =
            u128::from(self.estimated_error_ns) + u128::from(drift) + observed.abs_diff(offset);
        start / SECOND >= MIN_VALID_UTC_SECS
            && boot - ingest <= VALID_FOR_NS
            && utc - start <= VALID_FOR_NS
            && total <= u128::from(MAX_ERROR_NS)
    }
}

fn utc_ns() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos()
        .try_into()
        .ok()
}

/// Absence, bad provenance or a changed selection never supplies a trust bit.
pub fn measure() -> Option<ClockEvidence> {
    #[cfg(target_os = "linux")]
    {
        linux::measure()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        fs,
        io::Read,
        os::unix::fs::{FileTypeExt, MetadataExt},
        process::{Command, Stdio},
        time::Duration,
    };
    const CLIENT: &str = "/usr/bin/chronyc";
    const SOCKET: &str = "/run/chrony/chronyd.sock";

    fn protected(path: &str, owner: u32) -> Option<fs::Metadata> {
        let m = fs::symlink_metadata(path).ok()?;
        (m.uid() == owner && m.mode() & 0o022 == 0 && !m.is_symlink()).then_some(m)
    }
    fn local_source() -> Option<(u64, u64)> {
        for path in ["/", "/usr", "/usr/bin", "/etc", "/run"] {
            if !protected(path, 0)?.is_dir() {
                return None;
            }
        }
        if !protected(CLIENT, 0)?.is_file() || !protected("/etc/passwd", 0)?.is_file() {
            return None;
        }
        let m = fs::symlink_metadata(SOCKET).ok()?;
        let owner = m.uid();
        if !m.file_type().is_socket()
            || m.mode() & 0o022 != 0
            || !protected("/run/chrony", owner)?.is_dir()
        {
            return None;
        }
        let accounts = fs::read_to_string("/etc/passwd").ok()?;
        (owner == 0
            || accounts.lines().any(|line| {
                let mut fields = line.split(':');
                matches!(fields.next(), Some("_chrony" | "chrony"))
                    && fields.nth(1).and_then(|s| s.parse::<u32>().ok()) == Some(owner)
            }))
        .then_some((m.dev(), m.ino()))
    }

    // Short, CPU-independent timeout. Read only bounded, noninteractive local reports.
    fn report(args: &[&str], start: Instant) -> Option<String> {
        let mut cmd = Command::new(CLIENT);
        cmd.env_clear()
            .current_dir("/")
            .args(["-n", "-h", SOCKET])
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped());
        let mut child = cmd.spawn().ok()?;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(None) if start.elapsed() < Duration::from_millis(150) => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        let mut text = String::new();
        child
            .stdout
            .take()?
            .take(8193)
            .read_to_string(&mut text)
            .ok()?;
        (text.len() <= 8192 && !text.is_empty()).then_some(text)
    }

    fn ns(value: &str) -> Option<u64> {
        let (s, f) = value.split_once('.')?;
        if s.is_empty()
            || f.is_empty()
            || f.len() > 9
            || !s.bytes().chain(f.bytes()).all(|b| b.is_ascii_digit())
        {
            return None;
        }
        s.parse::<u64>()
            .ok()?
            .checked_mul(SECOND)?
            .checked_add(f.parse::<u64>().ok()? * 10u64.pow(9 - f.len() as u32))
    }
    #[derive(PartialEq, Debug)]
    struct Tracking {
        ip: IpAddr,
        stratum: u8,
        reference: u64,
        correction: u64,
        delay: u64,
        dispersion: u64,
    }
    fn tracking(text: &str) -> Option<Tracking> {
        let fields: Vec<_> = text.trim_end().split(',').collect();
        if fields.len() != 14 || fields[13] != "Normal" {
            return None;
        }
        Some(Tracking {
            ip: source_address(fields[1])?,
            stratum: fields[2].parse().ok().filter(|s| (2..=15).contains(s))?,
            reference: ns(fields[3])?,
            correction: ns(fields[4].strip_prefix('-').unwrap_or(fields[4]))?,
            delay: ns(fields[10])?,
            dispersion: ns(fields[11])?,
        })
    }
    fn source_address(text: &str) -> Option<IpAddr> {
        let ip = text.parse::<IpAddr>().ok()?.to_canonical();
        (!ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast()).then_some(ip)
    }

    #[derive(Default)]
    struct Contributors {
        peers: Vec<(IpAddr, u8)>,
        missed_poll: bool,
        oldest_ns: u64,
        max_error_ns: u64,
    }
    fn contributors(text: &str, selected: &Tracking) -> Option<Contributors> {
        let mut result = Contributors::default();
        let mut chosen = false;
        for line in text.lines() {
            let fields: Vec<_> = line.split(',').collect();
            if fields.len() != 10 {
                return None;
            }
            if !matches!(fields[1], "*" | "+") {
                if !matches!(fields[1], "-" | "?" | "x" | "~") {
                    return None;
                }
                continue;
            }
            let ip = source_address(fields[2])?;
            let stratum: u8 = fields[3].parse().ok().filter(|s| (1..=14).contains(s))?;
            if fields[0] != "^"
                || result.peers.iter().any(|(peer, _)| *peer == ip)
                || result.peers.len() >= MAX_SOURCES
            {
                return None;
            }
            if fields[1] == "*" {
                if chosen || ip != selected.ip || stratum + 1 != selected.stratum {
                    return None;
                }
                chosen = true;
            }
            // chronyc -c sources: octal reach, whole seconds since the last
            // good sample, adjusted offset, measured offset, root distance.
            let reach = fields[5];
            let age = fields[6];
            if reach.len() > 3 || !reach.bytes().chain(age.bytes()).all(|b| b.is_ascii_digit()) {
                return None;
            }
            result.missed_poll |= u8::from_str_radix(reach, 8).ok()? & 1 == 0;
            let upper = age
                .parse::<u64>()
                .ok()?
                .checked_add(1)?
                .checked_mul(SECOND)?;
            let adjusted = ns(fields[7].strip_prefix('-').unwrap_or(fields[7]))?;
            let error = adjusted.checked_add(ns(fields[9])?)?;
            result.oldest_ns = result.oldest_ns.max(upper);
            result.max_error_ns = result.max_error_ns.max(error);
            result.peers.push((ip, stratum));
        }
        result.peers.sort();
        chosen.then_some(result)
    }

    fn nts(auth: &str, ip: IpAddr, stratum: u8, packet: &str) -> bool {
        let mut modes = auth.lines().filter_map(|line| {
            let mut fields = line.split(',');
            (source_address(fields.next()?)? == ip)
                .then(|| fields.next())
                .flatten()
        });
        let field = |key: &str| {
            let mut values = packet
                .lines()
                .filter_map(|line| line.split_once(':'))
                .filter_map(|(k, v)| (k.trim() == key).then_some(v.trim()));
            let value = values.next()?;
            values.next().is_none().then_some(value)
        };
        let address = field("Remote address").and_then(|s| {
            let mut words = s.split_ascii_whitespace();
            let ip = source_address(words.next()?)?;
            // chronyc 4.8 also renders a parenthesized eight-digit reference ID.
            if let Some(word) = words.next() {
                let id = word.strip_prefix('(')?.strip_suffix(')')?;
                if id.len() != 8
                    || !id.bytes().all(|b| b.is_ascii_hexdigit())
                    || words.next().is_some()
                {
                    return None;
                }
            }
            Some(ip)
        });
        modes.next() == Some("NTS")
            && modes.next().is_none()
            && address == Some(ip)
            && field("Stratum").and_then(|s| s.parse().ok()) == Some(stratum)
            && field("Leap status") == Some("Normal")
            && field("Mode") == Some("Server")
            && field("NTP tests") == Some("111 111 1111")
            && field("Authenticated") == Some("Yes")
    }

    pub(super) fn measure() -> Option<ClockEvidence> {
        let socket = local_source()?;
        let start = Instant::now();
        let boot = VehicleOsAdapter::read_boottime_ns().ok()?;
        let utc = utc_ns()?;
        let first = tracking(&report(&["-c", "tracking"], start)?)?;
        let sources = contributors(&report(&["-c", "sources"], start)?, &first)?;
        let auth = report(&["-c", "authdata"], start)?;
        let mut authenticated = true;
        for &(ip, stratum) in &sources.peers {
            let packet = report(&["ntpdata", &ip.to_string()], start)?;
            authenticated &= nts(&auth, ip, stratum, &packet);
        }
        let after = contributors(&report(&["-c", "sources"], start)?, &first)?;
        if sources.peers != after.peers {
            return None;
        }
        let last = tracking(&report(&["-c", "tracking"], start)?)?;
        if first.ip != last.ip
            || first.reference != last.reference
            || first.stratum != last.stratum
            || socket != local_source()?
        {
            return None;
        }
        let utc_now = utc_ns()?;
        let boot_now = VehicleOsAdapter::read_boottime_ns().ok()?;
        let sampled_at = Instant::now();
        let bracket = boot_now.checked_sub(boot)?;
        let active = u64::try_from(sampled_at.checked_duration_since(start)?.as_nanos()).ok()?;
        if bracket.abs_diff(utc_now.checked_sub(utc)?) > MAX_STEP_NS
            || bracket.abs_diff(active) > MAX_STEP_NS
        {
            return None;
        }
        let correction = first.correction.max(last.correction);
        let delay = first.delay.max(last.delay);
        let dispersion = first.dispersion.max(last.dispersion);
        // Never let a good aggregate hide an out-of-budget contributor.
        let max_source_error_ns = sources.max_error_ns.max(after.max_error_ns);
        let error = correction
            .checked_add(delay.div_ceil(2))?
            .checked_add(dispersion)?
            .max(max_source_error_ns)
            .checked_add(bracket)?
            .checked_add(3)?;
        Some(ClockEvidence {
            sources: sources.peers.len(),
            nts_authenticated: authenticated,
            reference_age_ns: utc_now.checked_sub(last.reference)?,
            oldest_sample_upper_ns: sources
                .oldest_ns
                .max(after.oldest_ns)
                .checked_add(bracket)?,
            last_polls_received: !sources.missed_poll && !after.missed_poll,
            max_source_error_ns,
            bracket_ns: bracket,
            correction_ns: correction,
            root_delay_ns: delay,
            root_dispersion_ns: dispersion,
            estimated_error_ns: error,
            boot_ns: boot_now,
            utc_ns: utc_now,
            sampled_at,
            selection: Selection {
                socket,
                leader: first.ip,
                contributors: std::array::from_fn(|i| sources.peers.get(i).copied()),
            },
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn rejects_bad_selection_precision_and_unauthenticated_contributors() {
            let row="12345678,192.0.2.3,3,1798277801.275269616,-0.002000000,0,0,0,0,0,0.002000000,0.001000000,1.0,Normal";
            let reference = tracking(row).unwrap();
            let ip = reference.ip;
            assert!(tracking(&row.replace("Normal", "Not synchronised")).is_none());
            for malformed in ["NaN", "-0.1", "0.0000000001", "0.0e8", "18446744074.0"] {
                assert!(ns(malformed).is_none());
            }
            let data="Remote address : 192.0.2.3\nAuthenticated : Yes\nStratum : 2\nMode : Server\nLeap status : Normal\nNTP tests : 111 111 1111";
            let auth = "192.0.2.3,NTS,1";
            assert!(nts(auth, ip, 2, data));
            assert!(!nts(auth, ip, 3, data));
            assert!(nts(
                auth,
                ip,
                2,
                &data.replace("192.0.2.3", "192.0.2.3 (C0000203)")
            ));
            assert!(!nts(
                auth,
                ip,
                2,
                &data.replace("192.0.2.3", "192.0.2.3 BAD")
            ));
            assert!(!nts("192.0.2.3,-,1", ip, 2, data));
            assert!(!nts(auth, ip, 2, &data.replace("Yes", "No")));
            assert!(!nts(auth, ip, 2, &data.replace("192.0.2.3", "192.0.2.4")));
            assert!(!nts(auth, ip, 2, &format!("{data}\nAuthenticated : Yes")));
        }
        #[test]
        fn checks_each_combined_sample_even_when_the_selected_one_is_recent() {
            let reference = tracking("C0000203,192.0.2.3,3,1798277801.275269616,-0.002000000,0,0,0,0,0,0.002000000,0.001000000,1.0,Normal").unwrap();
            let rows = "^,*,192.0.2.3,2,6,377,0,0.0001,0.0001,0.0002\n^,+,192.0.2.4,1,6,017,299,-0.039,0.01,0.011000001";
            let samples = contributors(rows, &reference).unwrap();
            assert_eq!(samples.peers.len(), 2);
            assert_eq!(samples.oldest_ns, 300 * SECOND);
            assert_eq!(samples.max_error_ns, MAX_ERROR_NS + 1);
            assert!(!samples.missed_poll);
            for lost in ["376", "0"] {
                assert!(
                    contributors(&rows.replace("017", lost), &reference)
                        .unwrap()
                        .missed_poll
                );
            }
            for (field, bad) in [
                ("017", "078"),
                ("377", "400"),
                ("299", "-1"),
                ("299", "18446744074"),
                ("0.011000001", "nan"),
                ("0.011000001", "-1.0"),
                ("^,+", "#,+"),
                ("3,2,6", "3,3,6"),
                ("192.0.2.4", "::ffff:127.0.0.1"),
                ("192.0.2.4", "192.0.2.3"),
                ("192.0.2.3", "192.0.2.5"),
            ] {
                assert!(contributors(&rows.replace(field, bad), &reference).is_none());
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> ClockEvidence {
        let leader = "192.0.2.1".parse().unwrap();
        let mut contributors = [None; MAX_SOURCES];
        contributors[0] = Some((leader, 2));
        ClockEvidence {
            sources: 1,
            nts_authenticated: true,
            reference_age_ns: 1,
            oldest_sample_upper_ns: SECOND,
            last_polls_received: true,
            max_source_error_ns: 0,
            bracket_ns: 10,
            correction_ns: 1,
            root_delay_ns: 2,
            root_dispersion_ns: 3,
            estimated_error_ns: 15,
            boot_ns: 100,
            utc_ns: MIN_VALID_UTC_SECS * SECOND,
            sampled_at: Instant::now(),
            selection: Selection {
                socket: (1, 2),
                leader,
                contributors,
            },
        }
    }
    #[test]
    fn contributor_floor_cannot_replace_time_or_continuity_checks() {
        let mut pair = fixture();
        assert!(pair.has_minimum_contributors(1));
        assert!(!pair.has_minimum_contributors(0));
        assert!(!pair.has_minimum_contributors(2));
        pair.sources = 2;
        pair.selection.contributors[1] = Some(("192.0.2.4".parse().unwrap(), 2));
        assert!(pair.has_minimum_contributors(2));
        assert!(!pair.has_minimum_contributors(MAX_SOURCES + 1));
        let mut next = pair;
        next.boot_ns += SECOND;
        next.utc_ns += SECOND;
        next.sampled_at += std::time::Duration::from_secs(1);
        assert!(next.successor_at(&pair, next.boot_ns, next.utc_ns));
        next.sources = 1;
        next.selection.contributors[1] = None;
        assert!(next.trusted_at(next.boot_ns, next.utc_ns));
        assert!(!next.successor_at(&pair, next.boot_ns, next.utc_ns));
        pair.nts_authenticated = false;
        assert!(pair.has_minimum_contributors(2));
        assert!(!pair.trusted_at(pair.boot_ns, pair.utc_ns));
    }
    #[test]
    fn remeasurement_requires_continuity_and_two_valid_readings() {
        let good = fixture();
        let utc = good.utc_ns;
        let later = |delay| ClockEvidence {
            boot_ns: 100 + delay,
            utc_ns: utc + delay,
            sampled_at: good.sampled_at + std::time::Duration::from_nanos(delay),
            ..good
        };
        let fresh = later(SECOND);
        let allowed =
            |reading: ClockEvidence| reading.successor_at(&good, reading.boot_ns, reading.utc_ns);
        assert!(!allowed(good));
        assert!(!good.trusted_at(fresh.boot_ns, fresh.utc_ns));
        assert!(allowed(fresh));
        assert!(allowed(later(MAX_STAGE_NS)));
        assert!(!allowed(later(MAX_STAGE_NS + 1)));
        assert!(!allowed(ClockEvidence {
            utc_ns: fresh.utc_ns + MAX_STEP_NS + 1,
            ..fresh
        }));
        assert!(!allowed(ClockEvidence {
            sampled_at: good.sampled_at,
            ..fresh
        }));
        assert!(!allowed(ClockEvidence {
            reference_age_ns: SECOND + 2,
            ..fresh
        }));
        assert!(!allowed(ClockEvidence {
            last_polls_received: false,
            ..fresh
        }));
        assert!(!allowed(ClockEvidence {
            nts_authenticated: false,
            ..fresh
        }));
        let mut changed = fresh;
        changed.selection.socket.1 += 1;
        assert!(!allowed(changed));
        changed = fresh;
        changed.selection.contributors[0] = Some((changed.selection.leader, 3));
        assert!(!allowed(changed));
        changed = fresh;
        changed.selection.leader = "192.0.2.4".parse().unwrap();
        assert!(!allowed(changed));
        let over_budget = ClockEvidence {
            estimated_error_ns: MAX_ERROR_NS,
            utc_ns: fresh.utc_ns + 1,
            ..fresh
        };
        assert!(!allowed(over_budget));
        assert!(!fresh.successor_at(
            &ClockEvidence {
                nts_authenticated: false,
                ..good
            },
            fresh.boot_ns,
            fresh.utc_ns
        ));
        assert!(!fresh.successor_at(
            &good,
            fresh.boot_ns + VALID_FOR_NS + 1,
            fresh.utc_ns + VALID_FOR_NS + 1
        ));
        assert!(!serde_json::to_string(&fresh).unwrap().contains("192.0.2"));
    }
    #[test]
    fn freshness_step_and_error_limits_are_independent() {
        let good = fixture();
        let utc = good.utc_ns;
        assert!(good.trusted_at(100, utc));
        assert!(good.covers_at(utc, utc, 100, 100, utc));
        assert!(!good.covers_at(utc + 1, utc, 100, 101, utc + 1));
        // Even a consistent offset cannot make a future observation valid.
        assert!(!good.covers_at(utc, utc + 1, 101, 100, utc));
        assert!(!good.covers_at(utc, utc, 101, 100, utc));
        assert!(!good.covers_at(utc, utc + 1, 100, 100, utc));
        let remaining = MAX_ERROR_NS - good.estimated_error_ns;
        assert!(good.covers_at(
            utc,
            utc + remaining,
            100,
            100 + MAX_ERROR_NS,
            utc + MAX_ERROR_NS
        ));
        assert!(!good.covers_at(
            utc,
            utc + remaining + 1,
            100,
            100 + MAX_ERROR_NS,
            utc + MAX_ERROR_NS
        ));
        assert!(!good.covers_at(
            utc,
            utc + remaining,
            100,
            100 + MAX_ERROR_NS,
            utc + MAX_ERROR_NS + 1
        ));
        assert!(!good.trusted_at(99, utc));
        assert!(!good.trusted_at(100, utc + MAX_STEP_NS + 1));
        assert!(!good.trusted_at(101 + VALID_FOR_NS, utc + 1 + VALID_FOR_NS));
        let last = ClockEvidence {
            oldest_sample_upper_ns: MAX_AGE_NS,
            ..good
        };
        assert!(last.trusted_at(100, utc));
        assert!(!last.trusted_at(101, utc + 1));
        for bad in [
            ClockEvidence {
                last_polls_received: false,
                ..good
            },
            ClockEvidence {
                oldest_sample_upper_ns: MAX_AGE_NS + 1,
                ..good
            },
            ClockEvidence {
                nts_authenticated: false,
                ..good
            },
            ClockEvidence {
                estimated_error_ns: MAX_ERROR_NS + 1,
                ..good
            },
            ClockEvidence {
                reference_age_ns: MAX_AGE_NS + 1,
                ..good
            },
        ] {
            assert!(!bad.trusted_at(100, utc));
        }
    }
}
