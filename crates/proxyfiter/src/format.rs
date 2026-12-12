//! Desktop units match the binary scale used by the telemetry sampler.

/// Human-readable payload byte total, with IEC units from KiB onward.
pub fn format_bytes(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024. {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.;
    }
    unreachable!("a u64 byte count is under 16 EiB")
}

/// Throughput values are measured in bytes per second.
pub fn format_bps(bytes_per_second: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_second))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_units_match_the_chart_scale() {
        assert_eq!(format_bps(0), "0 B/s");
        assert_eq!(format_bps(1536), "1.5 KiB/s");
        assert_eq!(format_bytes(1 << 20), "1.0 MiB");
        assert_eq!(format_bytes(u64::MAX), "16.0 EiB");
    }
}
