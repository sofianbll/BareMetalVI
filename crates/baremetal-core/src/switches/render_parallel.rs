#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_and_invalid_modes_are_off() {
        assert_eq!(parse(None, Mode::On).0, Mode::Off);
        assert_eq!(parse(Some("enabled"), Mode::On).0, Mode::Off);
    }

    #[test]
    fn the_master_and_stage_caps_limit_effective_modes() {
        assert_eq!(parse(Some("1"), Mode::Off).0, Mode::Off);
        assert_eq!(parse(Some("1"), Mode::Check).0, Mode::Check);
        assert_eq!(parse(Some("check"), Mode::On).0, Mode::Check);
        assert_eq!(parse(Some("1"), Mode::On).0, Mode::On);
    }
}
