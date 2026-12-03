use super::*;
use baremetal_core::switches::debug_plafond::{Mode, Modes};

#[test]
fn texture_ceiling_drains_dirty_and_keeps_initial_and_gpu_capable_uploads() {
    use super::offlock_probe_tests::fixture;

    for (mode, expected) in [
        (Modes::default(), &[0, 1, 2, 3][..]),
        (Modes::from(Mode::Textures), &[1, 2, 3][..]),
    ] {
        let mut title = fixture(&[], 4);
        let size = title.textures[&0].info.layout.size as usize;
        let memory = vec![0x42; size];
        let active = mode.contains(Mode::Textures);
        let old = crate::native::content_hash::hash(&vec![0x11; size]);
        for t in title.textures.values_mut() {
            t.info.memory = memory.as_ptr();
            t.info.size = size;
            t.last = Some(old);
        }
        let fresh = title.textures.get_mut(&1).unwrap();
        (fresh.last, fresh.uploads, fresh.uploaded_mips) = (None, 0, 0);
        title.unloaded.insert(1);
        title.textures.get_mut(&2).unwrap().info.flags = UNORDERED_ACCESS;
        title.barrier_mapped.insert(3);
        watch(|w| w.dirty.extend([0, 2, 3]));
        let jobs = match title.ceiling_texture_jobs(mode) {
            Some(jobs) => {
                assert!(active);
                assert_eq!(title.probe_frame.0, u64::MAX);
                jobs
            }
            None => {
                assert!(!active);
                title.sync_jobs_within_for_frame(None, 20)
            }
        };
        let mut keys: Vec<usize> = jobs.iter().map(|j| j.key).collect();
        keys.sort_unstable();
        assert_eq!(keys, expected);
        assert!(title.unloaded.is_empty());
        assert!(watch(|w| w.dirty.is_empty()));
        assert_eq!(title.sync_serial, 1, "submission still runs maintenance");
        title.sync(jobs);
        let mut uploaded: Vec<_> = title
            .host
            .backend
            .take_texture_uploads()
            .into_iter()
            .map(|(key, ..)| key)
            .collect();
        uploaded.sort_unstable();
        assert_eq!(uploaded, expected);
        assert!(
            !title.barrier_mapped.contains(&3),
            "explicit CPU writes still sync"
        );
        watch(|w| (0..4).for_each(|key| w.released(key)));
    }
}
