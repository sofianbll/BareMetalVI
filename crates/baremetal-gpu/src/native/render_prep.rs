use baremetal_backend::backend::RootArgs;

pub(super) struct ConstantDraw {
    /// The serial path's argument prefix, including any padding already present.
    pub(super) initial: RootArgs,
    /// Inline constant blocks in root-parameter order.
    pub(super) parameters: Vec<Vec<u32>>,
}

/// Prepare a check-only candidate from the original segments released by Held/Wait. The caller
/// admits only inline constants and compares the result without replacing the serial arguments.
/// A worker that cannot start or panics leaves no candidate to compare.
pub(super) fn prepare_constants(lists: [Vec<ConstantDraw>; 2]) -> Option<[Vec<RootArgs>; 2]> {
    let [first, second] = lists;
    prepare_in_order(move || prepare_list(first), move || prepare_list(second))
}

fn prepare_list(draws: Vec<ConstantDraw>) -> Vec<RootArgs> {
    draws
        .into_iter()
        .map(|ConstantDraw { initial, parameters }| {
            parameters
                .into_iter()
                .fold(initial, |args, words| args.constants(&words))
        })
        .collect()
}

fn prepare_in_order(
    first: impl FnOnce() -> Vec<RootArgs> + Send,
    second: impl FnOnce() -> Vec<RootArgs>,
) -> Option<[Vec<RootArgs>; 2]> {
    std::thread::scope(|scope| {
        let first = std::thread::Builder::new().spawn_scoped(scope, first).ok()?;
        let second = second();
        Some([first.join().ok()?, second])
    })
}

#[cfg(test)]
#[path = "render_prep_tests.rs"]
mod tests;
