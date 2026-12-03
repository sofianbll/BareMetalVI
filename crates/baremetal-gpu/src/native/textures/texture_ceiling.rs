use super::{Job, PresentBackend, Title, keys_to_sync};
use baremetal_core::switches::debug_plafond::Mode;

impl<B: PresentBackend + super::super::host::DescriptorBackend> Title<B> {
    /// Omit probes and ordinary refresh uploads, not first loads or resource maintenance.
    pub(in crate::native) fn ceiling_texture_jobs(
        &mut self,
        mode: Option<Mode>,
    ) -> Option<Vec<Job>> {
        if !matches!(mode, Some(Mode::Textures)) {
            return None;
        }
        let mut dirty = self.begin_sync();
        dirty.retain(|key| {
            self.textures.get(key).is_some_and(|t| {
                t.last.is_none() || t.info.written_kind() || self.barrier_mapped.contains(key)
            })
        });
        let unloaded = std::mem::take(&mut self.unloaded);
        Some(self.jobs(keys_to_sync(&unloaded, &dirty)))
    }
}
