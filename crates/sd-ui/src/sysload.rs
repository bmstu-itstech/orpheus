//! System load shown in the status bar (SAFE-03). The CPU time itself comes from the OS via
//! the C++ helpers (`bridge::native::process_cpu_seconds`).

/// Process CPU share in percent of the whole machine: `cpu_secs` of CPU time used during
/// `wall_secs` on `cores` cores, clamped to 0…100. −1 when the interval is too short to say.
pub fn cpu_share(cpu_secs: f64, wall_secs: f64, cores: f64) -> f64 {
    if wall_secs < 0.05 || cores <= 0.0 || !cpu_secs.is_finite() {
        return -1.0;
    }
    (cpu_secs / (wall_secs * cores) * 100.0).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::cpu_share;

    #[test]
    fn safe_03_cpu_share_of_all_cores() {
        assert_eq!(cpu_share(1.0, 1.0, 4.0), 25.0);
        assert_eq!(cpu_share(0.0, 2.0, 8.0), 0.0);
        assert_eq!(cpu_share(10.0, 1.0, 2.0), 100.0, "clamped");
        assert_eq!(cpu_share(-1.0, 1.0, 2.0), 0.0, "clamped");
        assert_eq!(cpu_share(1.0, 0.0, 2.0), -1.0, "too short to tell");
    }
}
