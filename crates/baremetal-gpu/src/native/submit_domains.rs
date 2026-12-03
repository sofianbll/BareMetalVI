pub(super) struct CommitNeeds {
    pub(super) water_private: bool,
    pub(super) other_signal: bool,
    pub(super) wait: bool,
    pub(super) fill: bool,
    pub(super) work_mark: bool,
}

pub(super) enum WaterWrites {
    /// The effective copy-back target selection proved that no target needs a copy.
    NoneProven,
    /// A target may need a copy, including when the selection is not known.
    Possible,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CommitPolicy {
    Required,
    WaterOnlyNoCopy,
    NotRequired,
}

/// Classifies acknowledgement reasons for observation only; it does not change submission.
pub(super) fn classify_commit(needs: CommitNeeds, writes: WaterWrites) -> CommitPolicy {
    if needs.other_signal || needs.wait || needs.fill || needs.work_mark {
        CommitPolicy::Required
    } else if needs.water_private {
        match writes {
            WaterWrites::NoneProven => CommitPolicy::WaterOnlyNoCopy,
            WaterWrites::Possible => CommitPolicy::Required,
        }
    } else {
        CommitPolicy::NotRequired
    }
}

#[cfg(test)]
mod tests;
