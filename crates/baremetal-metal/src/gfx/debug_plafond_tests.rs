use super::render_target_tests::{green_pipeline, triangle_pass};
use super::*;
use crate::backend::Dispatch;
use crate::mem::{Region, page_size};
use crate::metal::Pipeline;
use objc2_foundation::NSString;

const BLUE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];
const GREEN_PIXEL: [u8; 4] = [0, 255, 0, 255];
const BLUE_PIXEL: [u8; 4] = [0, 0, 255, 255];

fn target(m: &Metal) -> Texture {
    let target = m
        .create_texture(&TextureDesc {
            render_target: true,
            ..TextureDesc::d2(Format::Rgba8Unorm, 8, 8)
        })
        .unwrap();
    m.upload_texture(&target, 0, 0, &[17; 8 * 8 * 4], 32, 0);
    target
}

fn pixel(m: &Metal, target: &Texture) -> [u8; 4] {
    let mut data = [0; 8 * 8 * 4];
    m.read_texture(target, 0, 0, &mut data, 32, 0);
    data[..4].try_into().unwrap()
}

#[test]
fn encodage_preserves_a_foldable_clear_but_removes_the_draw() {
    let _flight = FLIGHTS_IN_TESTS.read().unwrap_or_else(|e| e.into_inner());
    let mut m = Metal::new()
        .unwrap()
        .with_private_targets(0)
        .with_passes_per_buffer(0);
    m.fold_render_clears = true;
    let queue = m.create_queue().unwrap();
    let done = m.create_fence(0).unwrap();
    let program = green_pipeline(&m, false, None);
    for (mode, expected) in [(None, GREEN_PIXEL), (Some(Plafond::Encodage), BLUE_PIXEL)] {
        let target = target(&m);
        let clear = triangle_pass(&target, None, Some(BLUE), &[]);
        let mut draw = triangle_pass(&target, None, None, &[(&program, DrawState::default())]);
        draw.barrier_before = false;
        m.submit_passes_with_proof(
            &queue,
            &PassSubmission {
                waits: &[],
                signals: &[(&done, 1 + u64::from(mode.is_some()))],
                passes: &[Pass::Render(clear), Pass::Render(draw)],
            },
            None,
            mode.map_or_else(Plafonds::default, Plafonds::from),
        )
        .unwrap();
        assert!(m.wait(&done, 1 + u64::from(mode.is_some()), 5000));
        assert_eq!(pixel(&m, &target), expected);
    }
}

#[test]
fn dispatch_keeps_direct_draws_but_removes_compute_and_indirect_draws() {
    check_shader_work(Plafond::Dispatch.into(), 0);
}

#[test]
fn gpu_keeps_blits_waits_and_signals_but_never_commits_shader_work() {
    // Both the second-queue candidate and the split-buffer path.
    check_shader_work(Plafond::Gpu.into(), 0);
    check_shader_work(Plafond::Gpu.into(), 1);
    let combined = [Plafond::Gpu, Plafond::Dispatch, Plafond::Encodage].into_iter().collect();
    check_shader_work(combined, 1);
}

fn check_shader_work(limit: Plafonds, per: usize) {
    let _flight = FLIGHTS_IN_TESTS.read().unwrap_or_else(|e| e.into_inner());
    let mut m = Metal::new()
        .unwrap()
        .with_residency_sets(false)
        .with_private_targets(0)
        .with_side_queue(&["c51c51c5"])
        .with_passes_per_buffer(per);
    m.pass_timing = None; // A timed submission cannot move work to the second queue.
    let queue = m.create_queue().unwrap();
    queue.1.set(true);
    let writer = m.create_queue().unwrap();
    let program = green_pipeline(&m, false, None);
    let source = NSString::from_str(
        "struct Args { device uint* p; }; kernel void write_value(constant Args& a [[buffer(2)]]) { *a.p = 42; }",
    );
    let library = m
        .dev
        .newLibraryWithSource_options_error(&source, None)
        .unwrap();
    let function = library
        .newFunctionWithName(&NSString::from_str("write_value"))
        .unwrap();
    let compute = Pipeline(
        m.dev
            .newComputePipelineStateWithFunction_error(&function)
            .unwrap(),
        None,
    );
    m.name_pipeline(&compute, "c51c51c5");

    for mode in [Plafonds::default(), limit] {
        let gpu = mode.contains(Plafond::Gpu);
        let dispatch = mode.contains(Plafond::Dispatch);
        let region = Region::new(page_size(), None).unwrap();
        let buf = m.wrap_title_memory(region.ptr, region.len).unwrap();
        // SAFETY: offsets name disjoint, aligned ranges in this anonymous page.
        let at = |i: usize| unsafe { region.ptr.add(i) as *const u8 };
        // SAFETY: no GPU work uses this page yet. A nonzero indirect record must draw off.
        unsafe {
            region.ptr.cast::<[u32; 4]>().write([3, 1, 0, 0]);
            region.ptr.add(32).cast::<[u32; 3]>().write([1; 3]);
        }
        let direct_target = target(&m);
        let indirect_target = target(&m);
        let mut indirect = triangle_pass(
            &indirect_target,
            None,
            Some(BLUE),
            &[(&program, DrawState::default())],
        );
        indirect.draws[0].indirect = Some((&buf, at(0)));
        let mut direct = triangle_pass(
            &direct_target,
            None,
            Some(BLUE),
            &[(&program, DrawState::default())],
        );
        direct.barrier_before = false;
        let dispatches = [Dispatch {
            pipeline: &compute,
            root: RootArgs::default().address(m.gpu_address(&buf, at(16))),
            resources: vec![&buf],
            heaps: Heaps::default(),
            heap_access: Default::default(),
            groups: [1, 1, 1],
            threads_per_group: [1, 1, 1],
            indirect: Some((&buf, at(32))),
            count: None,
            barrier_before: true,
        }];
        let passes = [
            Pass::Compute(&dispatches),
            Pass::Render(direct),
            Pass::Render(indirect),
            Pass::Blit(vec![
                BlitOp::Copy {
                    src: (&buf, at(20)),
                    dst: (&buf, at(24)),
                    len: 4,
                },
                BlitOp::Fill {
                    dst: (&buf, at(20)),
                    len: 4,
                    value: 0x5a,
                },
            ]),
        ];
        let ready = m.create_fence(0).unwrap();
        let done = m.create_fence(0).unwrap();
        let before = m.command_buffers();
        let side_before = m.side_passes();
        let gates_before = m.gate_dispatches();
        m.submit_passes_with_proof(
            &queue,
            &PassSubmission {
                waits: &[(&ready, 1)],
                signals: &[(&done, 1)],
                passes: &passes,
            },
            None,
            mode,
        )
        .unwrap();
        assert_eq!(m.command_buffers() - before, if per == 0 { 1 } else { 4 });
        assert_eq!(
            m.side_passes() - side_before,
            u64::from(per == 0 && !gpu)
        );
        assert_eq!(m.completed(&done), 0);
        m.submit_passes(
            &writer,
            &PassSubmission {
                waits: &[],
                signals: &[(&ready, 1)],
                passes: &[Pass::Blit(vec![BlitOp::Fill {
                    dst: (&buf, at(20)),
                    len: 4,
                    value: 0x3c,
                }])],
            },
        )
        .unwrap();
        assert!(
            m.wait(&done, 1, 5000),
            "the fence needs every committed piece"
        );
        // SAFETY: the completion fence follows all accesses to this aligned range.
        let observed = unsafe { at(16).cast::<[u32; 3]>().read() };
        assert_eq!(
            observed,
            [if gpu || dispatch { 0 } else { 42 }, 0x5a5a5a5a, 0x3c3c3c3c]
        );
        let (direct, indirect) = if gpu {
            ([17; 4], [17; 4])
        } else if dispatch {
            (GREEN_PIXEL, BLUE_PIXEL)
        } else {
            (GREEN_PIXEL, GREEN_PIXEL)
        };
        assert_eq!(pixel(&m, &direct_target), direct);
        assert_eq!(pixel(&m, &indirect_target), indirect);
        assert_eq!(m.gate_dispatches() - gates_before, if dispatch { 0 } else { 2 });
    }
}
