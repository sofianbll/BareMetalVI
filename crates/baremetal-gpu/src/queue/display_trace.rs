//! Metadata from the decoded prefix of console present planes.

use super::{MAX_PRESENT_PLANES, This};
use crate::resource::{self, ResourceDesc};
use std::sync::Mutex;

#[derive(PartialEq, Eq)]
struct Planes {
    requested: u32,
    decoded: usize,
    resources: [usize; MAX_PRESENT_PLANES],
    primary_resource_descs: [Option<ResourceDesc>; MAX_PRESENT_PLANES],
    selected: u8,
    selection_override: Option<usize>,
}

pub(super) fn present(
    frame: u64,
    requested: u32,
    found: &[Vec<This>],
    selected: &[usize],
    selection_override: Option<usize>,
) {
    if !tracing::enabled!(target: "baremetal_display", tracing::Level::INFO) {
        return;
    }
    let mut resources = [0; MAX_PRESENT_PLANES];
    let mut primary_resource_descs = [None; MAX_PRESENT_PLANES];
    for (i, plane) in found.iter().enumerate() {
        resources[i] = plane.len();
        primary_resource_descs[i] = plane
            .first()
            .and_then(|&r| resource::texture_memory(r))
            .map(|(_, desc)| desc);
    }
    let plan = Planes {
        requested,
        decoded: found.len(),
        resources,
        primary_resource_descs,
        selected: selected.iter().fold(0, |mask, &i| mask | (1 << i)),
        selection_override,
    };
    static LAST: Mutex<Option<Planes>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref() == Some(&plan) {
            return;
        }
        *last = Some(plan);
    }
    tracing::info!(
        target: "baremetal_display",
        frame,
        requested_planes = requested,
        decoded_planes = found.len(),
        decoded_resource_counts = ?&resources[..found.len()],
        primary_resource_descs = ?&primary_resource_descs[..found.len()],
        selected_plane_indices = ?selected,
        ?selection_override,
        requested_rectangles = "not decoded",
        "observability: display PresentX planes"
    );
}
