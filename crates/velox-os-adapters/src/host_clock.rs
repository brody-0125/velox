//! Local Linux NTS evidence for non-real-time observers. No clock adjustments,
//! network fallback, user-supplied daemon address or time-server identifiers in logs.
use super::{VehicleOsAdapter, MIN_VALID_UTC_SECS};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_ERROR_NS: u64 = 50_000_000;
const MAX_AGE_NS: u64 = 300_000_000_000;
const MAX_BRACKET_NS: u64 = 100_000_000;
const MAX_STEP_NS: u64 = 2_000_000;
const VALID_FOR_NS: u64 = 250_000_000;
const SECOND: u64 = 1_000_000_000;

#[derive(serde::Serialize, Clone, Copy)]
pub struct ClockEvidence {
    sources: usize,
    nts_authenticated: bool,
    reference_age_ns: u64,
    bracket_ns: u64,
    correction_ns: u64,
    root_delay_ns: u64,
    root_dispersion_ns: u64,
    estimated_error_ns: u64,
    #[serde(skip)]
    boot_ns: u64,
    #[serde(skip)]
    utc_ns: u64,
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
            && elapsed <= VALID_FOR_NS
            && elapsed.abs_diff(wall) <= MAX_STEP_NS
            && self.bracket_ns <= MAX_BRACKET_NS
            && self.reference_age_ns.saturating_add(elapsed) <= MAX_AGE_NS
            && self
                .estimated_error_ns
                .saturating_add(elapsed.abs_diff(wall))
                <= MAX_ERROR_NS
            && self.utc_ns / SECOND >= MIN_VALID_UTC_SECS
    }
    pub fn trusted_now(&self) -> bool {
        match (VehicleOsAdapter::read_boottime_ns(), utc_ns()) {
            (Ok(boot), Some(utc)) => self.trusted_at(boot, utc),
            _ => false,
        }
    }
    /// Require a recently completed span on this host. The end must agree
    /// with its boot-relative ingestion time to within the measured budget.
    pub fn covers_span(&self, start: u64, end: u64, ingest: u64) -> bool {
        match (VehicleOsAdapter::read_boottime_ns(), utc_ns()) {
            (Ok(boot), Some(utc)) => self.covers_at(start, end, ingest, boot, utc),
            _ => false,
        }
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
        net::IpAddr,
        os::unix::fs::{FileTypeExt, MetadataExt},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    const CLIENT: &str = "/usr/bin/chronyc";
    const SOCKET: &str = "/run/chrony/chronyd.sock";

    fn protected(path: &str, owner: u32) -> Option<fs::Metadata> {
        let m = fs::symlink_metadata(path).ok()?;
        (m.uid() == owner && m.mode() & 0o022 == 0 && !m.is_symlink()).then_some(m)
    }
    fn local_source() -> Option<()> {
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
        .then_some(())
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
        reference: u64,
        correction: u64,
        delay: u64,
        dispersion: u64,
    }
    fn tracking(text: &str) -> Option<Tracking> {
        let fields: Vec<_> = text.trim_end().split(',').collect();
        if fields.len() != 14
            || !matches!(fields[2].parse::<u8>(), Ok(2..=15))
            || fields[13] != "Normal"
        {
            return None;
        }
        let ip: IpAddr = fields[1].parse().ok()?;
        if ip.is_unspecified() || ip.is_loopback() {
            return None;
        }
        Some(Tracking {
            ip,
            reference: ns(fields[3])?,
            correction: ns(fields[4].strip_prefix('-').unwrap_or(fields[4]))?,
            delay: ns(fields[10])?,
            dispersion: ns(fields[11])?,
        })
    }
    fn contributors(text: &str, selected: IpAddr) -> Option<Vec<IpAddr>> {
        let mut ips = Vec::new();
        let mut chosen = false;
        for line in text.lines() {
            let fields: Vec<_> = line.split(',').collect();
            if fields.len() < 4 {
                return None;
            }
            if !matches!(fields[1], "*" | "+") {
                if !matches!(fields[1], "-" | "?" | "x" | "~") {
                    return None;
                }
                continue;
            }
            let ip: IpAddr = fields[2].parse().ok()?;
            if fields[0] != "^"
                || ip.is_loopback()
                || ip.is_unspecified()
                || ips.contains(&ip)
                || ips.len() >= 8
            {
                return None;
            }
            if fields[1] == "*" {
                if chosen || ip != selected {
                    return None;
                }
                chosen = true;
            }
            ips.push(ip);
        }
        ips.sort();
        chosen.then_some(ips)
    }

    fn nts(auth: &str, ip: IpAddr, packet: &str) -> bool {
        let mut modes = auth.lines().filter_map(|line| {
            let mut fields = line.split(',');
            (fields.next()?.parse::<IpAddr>().ok()? == ip)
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
            let ip = words.next()?.parse::<IpAddr>().ok()?;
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
            && field("Leap status") == Some("Normal")
            && field("Mode") == Some("Server")
            && field("NTP tests") == Some("111 111 1111")
            && field("Authenticated") == Some("Yes")
    }

    pub(super) fn measure() -> Option<ClockEvidence> {
        local_source()?;
        let start = Instant::now();
        let boot = VehicleOsAdapter::read_boottime_ns().ok()?;
        let utc = utc_ns()?;
        let first = tracking(&report(&["-c", "tracking"], start)?)?;
        let sources = contributors(&report(&["-c", "sources"], start)?, first.ip)?;
        let auth = report(&["-c", "authdata"], start)?;
        let mut authenticated = true;
        for &ip in &sources {
            let packet = report(&["ntpdata", &ip.to_string()], start)?;
            authenticated &= nts(&auth, ip, &packet);
        }
        if sources != contributors(&report(&["-c", "sources"], start)?, first.ip)? {
            return None;
        }
        let last = tracking(&report(&["-c", "tracking"], start)?)?;
        if first.ip != last.ip || first.reference != last.reference {
            return None;
        }
        let utc_now = utc_ns()?;
        let boot_now = VehicleOsAdapter::read_boottime_ns().ok()?;
        let bracket = boot_now.checked_sub(boot)?;
        if bracket.abs_diff(utc_now.checked_sub(utc)?) > MAX_STEP_NS {
            return None;
        }
        let correction = first.correction.max(last.correction);
        let delay = first.delay.max(last.delay);
        let dispersion = first.dispersion.max(last.dispersion);
        // Chrony's root-distance estimate plus current correction, the entire
        // sampling bracket and a conservative 1 ns for each decimal conversion.
        let error = correction
            .checked_add(delay.div_ceil(2))?
            .checked_add(dispersion)?
            .checked_add(bracket)?
            .checked_add(3)?;
        Some(ClockEvidence {
            sources: sources.len(),
            nts_authenticated: authenticated,
            reference_age_ns: utc_now.checked_sub(last.reference)?,
            bracket_ns: bracket,
            correction_ns: correction,
            root_delay_ns: delay,
            root_dispersion_ns: dispersion,
            estimated_error_ns: error,
            boot_ns: boot_now,
            utc_ns: utc_now,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn rejects_bad_selection_precision_and_unauthenticated_contributors() {
            let row="12345678,192.0.2.3,3,1798277801.275269616,-0.002000000,0,0,0,0,0,0.002000000,0.001000000,1.0,Normal";
            let ip = tracking(row).unwrap().ip;
            assert!(tracking(&row.replace("Normal", "Not synchronised")).is_none());
            for malformed in ["NaN", "-0.1", "0.0000000001", "0.0e8", "18446744074.0"] {
                assert!(ns(malformed).is_none());
            }
            assert_eq!(
                contributors("^,*,192.0.2.3,2\n^,+,192.0.2.4,1", ip)
                    .unwrap()
                    .len(),
                2
            );
            assert!(contributors("^,*,192.0.2.4,2", ip).is_none());
            assert!(contributors("^,*,192.0.2.3,2\n#, +,local,1\n#,+,local,1", ip).is_none());
            let data="Remote address : 192.0.2.3\nAuthenticated : Yes\nMode : Server\nLeap status : Normal\nNTP tests : 111 111 1111";
            let auth = "192.0.2.3,NTS,1";
            assert!(nts(auth, ip, data));
            assert!(nts(
                auth,
                ip,
                &data.replace("192.0.2.3", "192.0.2.3 (C0000203)")
            ));
            assert!(!nts(auth, ip, &data.replace("192.0.2.3", "192.0.2.3 BAD")));
            assert!(!nts("192.0.2.3,-,1", ip, data));
            assert!(!nts(auth, ip, &data.replace("Yes", "No")));
            assert!(!nts(auth, ip, &data.replace("192.0.2.3", "192.0.2.4")));
            assert!(!nts(auth, ip, &format!("{data}\nAuthenticated : Yes")));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn freshness_step_and_error_limits_are_independent() {
        let utc = MIN_VALID_UTC_SECS * SECOND;
        let good = ClockEvidence {
            sources: 1,
            nts_authenticated: true,
            reference_age_ns: 1,
            bracket_ns: 10,
            correction_ns: 1,
            root_delay_ns: 2,
            root_dispersion_ns: 3,
            estimated_error_ns: 15,
            boot_ns: 100,
            utc_ns: utc,
        };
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
        for bad in [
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
