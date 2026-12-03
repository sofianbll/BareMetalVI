use super::{CommitNeeds, CommitPolicy, WaterWrites, classify_commit};

const NO_NEEDS: CommitNeeds = CommitNeeds {
    water_private: false,
    other_signal: false,
    wait: false,
    fill: false,
    work_mark: false,
};

const WATER_ONLY: CommitNeeds = CommitNeeds {
    water_private: true,
    ..NO_NEEDS
};

#[test]
fn private_water_signal_alone_with_no_copy_target() {
    assert_eq!(
        classify_commit(WATER_ONLY, WaterWrites::NoneProven),
        CommitPolicy::WaterOnlyNoCopy
    );
}

#[test]
fn private_water_signal_with_a_possible_late_copy_target() {
    assert_eq!(
        classify_commit(WATER_ONLY, WaterWrites::Possible),
        CommitPolicy::Required
    );
}

#[test]
fn every_other_reason_requires_a_commit_even_without_water_writes() {
    for water_private in [false, true] {
        let base = CommitNeeds {
            water_private,
            ..NO_NEEDS
        };
        for (reason, needs) in [
            (
                "epoch signal",
                CommitNeeds {
                    other_signal: true,
                    ..base
                },
            ),
            ("wait", CommitNeeds { wait: true, ..base }),
            ("fill", CommitNeeds { fill: true, ..base }),
            (
                "work mark",
                CommitNeeds {
                    work_mark: true,
                    ..base
                },
            ),
        ] {
            assert_eq!(
                classify_commit(needs, WaterWrites::NoneProven),
                CommitPolicy::Required,
                "{reason}, private water signal: {water_private}"
            );
        }
    }
}

#[test]
fn no_commit_reason_without_a_signal_or_other_work() {
    for writes in [WaterWrites::NoneProven, WaterWrites::Possible] {
        assert_eq!(classify_commit(NO_NEEDS, writes), CommitPolicy::NotRequired);
    }
}
